use cpui_render::{
    Color as RenderColor, Font, FontSet, FontSpec, FontWeight, Rect, Renderer, Stroke,
};

use super::entries::{build_bar_entries, layout_window_size, BarEntry, BAR_SLOT_GAP};
use crate::collectors::{duration_display_key, MetricsSnapshot, WebhookGroup};
use crate::config::{AppConfig, LayoutMode};
use crate::limits::MAX_BAR_PHYSICAL_WIDTH;
use crate::platform_win::TaskbarBarController;

#[derive(PartialEq, Eq)]
struct RenderStyleKey {
    layout_mode: LayoutMode,
    text_opacity: u8,
    mouse_through: bool,
    taskbar_offset_x: i32,
    font_family: String,
    font_size_bits: u32,
    dot_size: u8,
    scale_bits: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScalarMetricsKey {
    cfg_version: u64,
    scale_bits: u32,
    cpu_hundredths: i32,
    mem_hundredths: i32,
    upload_bps: u64,
    download_bps: u64,
    disk_bps: u64,
    uptime_key: u64,
    idle_key: u64,
    plugin_settled: bool,
}

impl ScalarMetricsKey {
    fn from_inputs(cfg: &AppConfig, snap: &MetricsSnapshot, cfg_version: u64, scale: f32) -> Self {
        let flags = cfg.collect_flags();
        Self {
            cfg_version,
            scale_bits: scale.to_bits(),
            cpu_hundredths: if flags.cpu {
                (snap.cpu_percent * 100.0).round() as i32
            } else {
                0
            },
            mem_hundredths: if flags.memory {
                (snap.mem_percent * 100.0).round() as i32
            } else {
                0
            },
            upload_bps: if flags.network { snap.upload_bps } else { 0 },
            download_bps: if flags.network { snap.download_bps } else { 0 },
            disk_bps: if flags.disk { snap.disk_bps } else { 0 },
            uptime_key: if flags.uptime {
                duration_display_key(snap.uptime_secs, false)
            } else {
                0
            },
            idle_key: if flags.idle {
                duration_display_key(snap.idle_secs, true)
            } else {
                0
            },
            plugin_settled: snap.plugin_settled,
        }
    }
}

#[derive(PartialEq, Eq)]
struct RenderInputKey {
    scalar: ScalarMetricsKey,
    plugin_text: String,
    webhook_groups: Vec<WebhookGroup>,
}

impl RenderInputKey {
    fn from_inputs(cfg: &AppConfig, snap: &MetricsSnapshot, cfg_version: u64, scale: f32) -> Self {
        Self {
            scalar: ScalarMetricsKey::from_inputs(cfg, snap, cfg_version, scale),
            plugin_text: snap.plugin_text.clone(),
            webhook_groups: snap.webhook_groups.clone(),
        }
    }

    fn matches(&self, cfg: &AppConfig, snap: &MetricsSnapshot, cfg_version: u64, scale: f32) -> bool {
        self.scalar == ScalarMetricsKey::from_inputs(cfg, snap, cfg_version, scale)
            && self.plugin_text == snap.plugin_text
            && self.webhook_groups == snap.webhook_groups
    }
}

#[derive(Default)]
pub struct BarRenderer {
    offscreen_renderer: Option<(f32, f32, f32, Renderer)>,
    last_input_key: Option<RenderInputKey>,
    last_style_key: Option<RenderStyleKey>,
    last_entries: Vec<BarEntry>,
    last_font_family: Option<String>,
}

impl BarRenderer {
    pub fn render(
        &mut self,
        bar: Option<&TaskbarBarController>,
        cfg: &AppConfig,
        snap: &MetricsSnapshot,
        cfg_version: u64,
    ) {
        let Some(bar) = bar else {
            return;
        };
        let scale = bar.taskbar_scale().max(1.0);
        if self
            .last_input_key
            .as_ref()
            .is_some_and(|k| k.matches(cfg, snap, cfg_version, scale))
        {
            return;
        }
        let (logical_w, logical_h) = layout_window_size(cfg, snap);
        // 同时限制物理像素宽度，避免高 DPI 下异常输入生成超大离屏位图。
        let logical_w = logical_w.min((MAX_BAR_PHYSICAL_WIDTH / scale).max(320.0));
        let entries = build_bar_entries(cfg, snap);
        let style_key = RenderStyleKey {
            layout_mode: cfg.layout_mode,
            text_opacity: cfg.text_opacity,
            mouse_through: cfg.mouse_through,
            taskbar_offset_x: cfg.taskbar_offset_x,
            font_family: cfg.font_family.clone(),
            font_size_bits: cfg.font_size.to_bits(),
            dot_size: cfg.webhook_server.dot_size,
            scale_bits: scale.to_bits(),
        };
        if self.last_style_key.as_ref() == Some(&style_key) && self.last_entries == entries {
            self.last_input_key = Some(RenderInputKey::from_inputs(cfg, snap, cfg_version, scale));
            return;
        }

        let need_new = self.offscreen_renderer.as_ref().is_none_or(|(s, w, h, _)| {
            (*s - scale).abs() > 0.01
                || (*w - logical_w).abs() > 0.5
                || (*h - logical_h).abs() > 0.5
        });
        if need_new {
            if let Ok(r) =
                Renderer::offscreen(logical_w, logical_h, scale, RenderColor::hex(0x000000))
            {
                self.offscreen_renderer = Some((scale, logical_w, logical_h, r));
                self.last_font_family = None;
            }
        }

        let Some((_, _, _, renderer)) = &mut self.offscreen_renderer else {
            return;
        };

        let font_key = cfg.font_family.trim().to_string();
        if self.last_font_family.as_deref() != Some(font_key.as_str()) {
            let mut set = FontSet::default();
            if !font_key.is_empty() {
                set.mono = vec![FontSpec::Name(font_key.clone())];
                set.ui = vec![FontSpec::Name(font_key.clone())];
            }
            let _ = renderer.set_fonts(&set);
            self.last_font_family = Some(font_key);
        }

        let is_two_row = entries.iter().any(|e| e.row == 0) && entries.iter().any(|e| e.row > 0);
        let base_fs = cfg.font_size.clamp(9.0, 18.0);
        let font_size = if is_two_row {
            (base_fs - 0.5).max(8.5)
        } else {
            base_fs
        };
        let font = Font::mono(font_size).weight(FontWeight::MEDIUM);
        let dot_d = (cfg.webhook_server.dot_size as f32).clamp(5.0, 14.0);
        let dot_gap = 3.5_f32;
        let rendered = renderer.draw_transparent(logical_w, logical_h, |frame| {
            let clip = frame.bounds();
            let metrics = frame.metrics(font);
            let icon_size = if is_two_row {
                (font_size + 1.0).max(11.0)
            } else {
                (font_size + 1.5).max(12.0)
            };
            let icon_gap = 2.0_f32;
            let group_gap = 8.0_f32;
            // 系统采集项共用一条图标列：单项取消图标时槽宽不塌缩，文字起点也不跳动。
            let has_system_icon = entries
                .iter()
                .any(|entry| entry.is_system && entry.icon.is_some());
            let entry_icon_gutter = |entry: &BarEntry| -> f32 {
                let reserve = if entry.is_system {
                    has_system_icon
                } else {
                    entry.icon.is_some()
                };
                if reserve {
                    icon_size + icon_gap
                } else {
                    0.0
                }
            };
            let entry_dots_and_gaps_width = |entry: &BarEntry| -> f32 {
                let mut extra = if entry.groups.len() > 1 {
                    (entry.groups.len() - 1) as f32 * group_gap
                } else {
                    0.0
                };
                for g in &entry.groups {
                    if !g.dots.is_empty() {
                        let n = g.dots.len() as f32;
                        let sep = if g.segments.is_empty() { 0.0 } else { 4.0 };
                        extra += sep + n * dot_d + (n - 1.0).max(0.0) * dot_gap;
                    }
                }
                extra
            };
            // 每条项按自身最坏情况占位，数字变化不会推动相邻项。
            let slot_width = |frame: &mut cpui_render::Frame<'_>, entry: &BarEntry| -> f32 {
                let cur_text_w: f32 = entry
                    .groups
                    .iter()
                    .flat_map(|g| g.segments.iter())
                    .map(|(s, _)| frame.measure(font, s))
                    .sum();
                let text_w = frame.measure(font, &entry.worst).max(cur_text_w);
                entry_icon_gutter(entry) + text_w + entry_dots_and_gaps_width(entry)
            };
            let draw_entry = |frame: &mut cpui_render::Frame<'_>,
                              entry: &BarEntry,
                              x: f32,
                              icon_y: f32,
                              baseline: f32,
                              center_y: f32| {
                let layout = compute_entry_slot_layout(x, entry_icon_gutter(entry));
                if let Some(icon_name) = entry.icon {
                    draw_icon_strokes(
                        frame,
                        icon_name,
                        layout.x,
                        icon_y,
                        icon_size,
                        RenderColor::hex(entry.icon_color),
                        clip,
                    );
                }
                let mut ix = layout.content_x;
                for (g_idx, grp) in entry.groups.iter().enumerate() {
                    if g_idx > 0 {
                        ix += group_gap;
                    }
                    for (seg_text, seg_hex) in &grp.segments {
                        frame.text(font, (ix, baseline), seg_text, RenderColor::hex(*seg_hex), clip);
                        ix += frame.measure(font, seg_text);
                    }
                    if !grp.dots.is_empty() {
                        if !grp.segments.is_empty() {
                            ix += 4.0;
                        }
                        let dot_y = center_y - dot_d * 0.5;
                        for dot_hex in &grp.dots {
                            frame.rounded(
                                Rect::new(ix, dot_y, dot_d, dot_d),
                                dot_d * 0.5,
                                RenderColor::hex(*dot_hex),
                            );
                            ix += dot_d + dot_gap;
                        }
                    }
                }
            };

            let mut row0: Vec<&BarEntry> = entries.iter().filter(|e| e.row == 0).collect();
            let mut row1: Vec<&BarEntry> = entries.iter().filter(|e| e.row > 0).collect();
            if row0.is_empty() && !row1.is_empty() {
                std::mem::swap(&mut row0, &mut row1);
            }

            let draw_row = |frame: &mut cpui_render::Frame<'_>, row: &[&BarEntry], center_y: f32| {
                // 使用 cap_height 做光学垂直居中，确保大写字母/数字与图标、圆点在同一中心线上
                let baseline = if metrics.cap_height > 0.0 {
                    center_y + metrics.cap_height * 0.5
                } else {
                    center_y + (metrics.ascent - metrics.descent) * 0.5
                };
                let icon_y = center_y - icon_size * 0.5;
                let mut x = 6.0_f32;
                for entry in row {
                    let w = slot_width(frame, entry);
                    draw_entry(frame, entry, x, icon_y, baseline, center_y);
                    x += w + BAR_SLOT_GAP;
                }
            };

            if row1.is_empty() {
                draw_row(frame, &row0, logical_h * 0.5);
            } else {
                let row_gap = 4.0_f32;
                let v_pad = 3.0_f32;
                let row_h = ((logical_h - v_pad * 2.0 - row_gap) * 0.5).max(14.0);
                let top_pad = (logical_h - (row_h * 2.0 + row_gap)) * 0.5;
                draw_row(frame, &row0, top_pad + row_h * 0.5);
                draw_row(frame, &row1, top_pad + row_h + row_gap + row_h * 0.5);
            }
        });

        bar.update_pixels(&rendered.pixels, rendered.width, rendered.height, cfg);
        self.last_input_key = Some(RenderInputKey::from_inputs(cfg, snap, cfg_version, scale));
        self.last_style_key = Some(style_key);
        self.last_entries = entries;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct EntrySlotLayout {
    pub x: f32,
    pub content_x: f32,
}

/// 图标靠左，文字紧贴图标列开始；空余宽度留在槽位右侧，避免图标与数值之间出现大空隙。
pub(super) fn compute_entry_slot_layout(x: f32, icon_gutter: f32) -> EntrySlotLayout {
    EntrySlotLayout {
        x,
        content_x: x + icon_gutter,
    }
}

fn draw_icon_strokes(
    frame: &mut cpui_render::Frame<'_>,
    name: cpui_icons::IconName,
    x: f32,
    y: f32,
    size: f32,
    color: RenderColor,
    clip: Rect,
) {
    let unit = size / cpui_icons::GRID;
    let at = |(ix, iy): (f32, f32)| (x + ix * unit, y + iy * unit);
    let mut strokes = [Stroke::Line(0.0, 0.0, 0.0, 0.0); 40];
    let mut len = 0usize;
    for (slot, shape) in strokes.iter_mut().zip(&name.shapes()) {
        *slot = match *shape {
            cpui_icons::Shape::Line { from, to } => {
                let ((x0, y0), (x1, y1)) = (at(from), at(to));
                Stroke::Line(x0, y0, x1, y1)
            }
            cpui_icons::Shape::Circle { center, radius } => {
                let (cx, cy) = at(center);
                Stroke::Circle(cx, cy, radius * unit)
            }
            cpui_icons::Shape::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let (cx, cy) = at(center);
                Stroke::Arc(cx, cy, radius * unit, start.to_radians(), end.to_radians())
            }
        };
        len += 1;
    }
    frame.stroke(&strokes[..len], cpui_icons::STROKE_WIDTH * unit, color, clip);
}
