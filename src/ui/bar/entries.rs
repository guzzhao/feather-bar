use std::borrow::Cow;

use crate::collectors::{
    format_adaptive_number, format_duration_compact, format_rate_with_units, MetricsSnapshot,
};
use crate::config::{AppConfig, BarItemKind};
use crate::limits::{truncate_display_text, MAX_BAR_WIDTH, MAX_DISPLAY_TEXT_CHARS};
use crate::plugins::format_plugin_placeholder;

pub(super) const BAR_SLOT_GAP: f32 = 8.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BarGroup {
    pub segments: Vec<(String, u32)>,
    pub dots: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BarEntry {
    pub is_system: bool,
    pub icon: Option<cpui_icons::IconName>,
    pub icon_color: u32,
    pub groups: Vec<BarGroup>,
    pub worst: String,
    pub row: u8,
}

impl BarEntry {
    fn single(
        is_system: bool,
        icon: Option<cpui_icons::IconName>,
        icon_color: u32,
        segments: Vec<(String, u32)>,
        dots: Vec<u32>,
        worst: String,
        row: u8,
    ) -> Self {
        Self {
            is_system,
            icon,
            icon_color,
            groups: vec![BarGroup { segments, dots }],
            worst,
            row,
        }
    }
}

fn text_display_units(s: &str) -> f32 {
    s.chars()
        .map(|c| if c.is_ascii() { 1.0 } else { 1.9 })
        .sum()
}

fn estimate_template_units(template: &str, replacements: &[(&str, f32)]) -> f32 {
    let mut units = text_display_units(template);
    for &(needle, replacement_units) in replacements {
        if !needle.is_empty() {
            let count = template.matches(needle).count() as f32;
            if count > 0.0 {
                units += count * (replacement_units - text_display_units(needle));
            }
        }
    }
    units.max(0.0)
}

fn max_rate_unit(cfg: &AppConfig) -> &str {
    [
        cfg.rate_unit_k.as_str(),
        cfg.rate_unit_g.as_str(),
        cfg.rate_unit_m.as_str(),
    ]
    .into_iter()
    .max_by(|a, b| text_display_units(a).total_cmp(&text_display_units(b)))
    .unwrap_or("M")
}

fn resolve_plugin_text<'a>(cfg: &'a AppConfig, snap: &'a MetricsSnapshot) -> Cow<'a, str> {
    if !snap.plugin_text.is_empty() {
        return Cow::Borrowed(snap.plugin_text.as_str());
    }
    if snap.plugin_settled {
        return Cow::Borrowed("");
    }
    if cfg.plugins.is_empty() {
        return Cow::Borrowed("--");
    }
    let parts: Vec<String> = cfg
        .plugins
        .iter()
        .filter(|p| p.enabled)
        .filter_map(format_plugin_placeholder)
        .collect();
    if parts.is_empty() {
        Cow::Borrowed("")
    } else {
        Cow::Owned(truncate_display_text(&parts.join(" | "), MAX_DISPLAY_TEXT_CHARS))
    }
}

pub(super) fn layout_window_size(cfg: &AppConfig, snap: &MetricsSnapshot) -> (f32, f32) {
    let fs = cfg.font_size.clamp(9.0, 18.0);
    let font_ratio = (fs / 12.0).max(0.85);
    let char_w = fs * 0.68;
    let flags = cfg.collect_flags();
    let plugin_text = resolve_plugin_text(cfg, snap);

    let webhook_has_content = cfg.webhook_server.enabled && !snap.webhook_groups.is_empty();

    let extra_webhook = if webhook_has_content {
        let mut w = 0.0_f32;
        for (idx, grp) in snap.webhook_groups.iter().enumerate() {
            if idx > 0 {
                w += 8.0;
            }
            let has_text = cfg.webhook_server.show_text && !grp.text.trim().is_empty();
            if has_text {
                w += text_display_units(grp.text.trim()) * char_w;
            }
            if cfg.webhook_server.show_dots && !grp.dots.is_empty() {
                if has_text {
                    w += 4.0;
                }
                let n = grp.dots.len() as f32;
                w += n * (cfg.webhook_server.dot_size as f32 + 3.5);
            }
        }
        w + 16.0
    } else {
        0.0
    };

    let row1_count = cfg
        .bar_items
        .iter()
        .filter(|i| i.enabled && i.row > 0)
        .count();
    let is_two_row = row1_count > 0;
    let icon_w = if is_two_row {
        (fs + 0.5).max(11.0) + 2.0
    } else {
        (fs + 1.5).max(12.0) + 2.0
    };
    // 与渲染层一致：只要系统采集项里还有图标，就给每个系统槽保留同一条图标列。
    let system_icon_w = if cfg
        .bar_items
        .iter()
        .any(|i| i.enabled && i.kind.is_system_collector() && i.icon.to_icon_name().is_some())
    {
        icon_w
    } else {
        0.0
    };

    let rate_slot_units = 4.0 + text_display_units(max_rate_unit(cfg));
    let mut items_w: Vec<(u8, f32)> = Vec::with_capacity(cfg.bar_items.len());
    for item in &cfg.bar_items {
        if !item.enabled {
            continue;
        }
        let is_sys = item.kind.is_system_collector();
        // 组合 前置 + 值 + 后置；系统采集项去掉模板前导空格，避免无意义留白
        let effective = item.effective_format();
        let fmt = if is_sys {
            effective.trim_start()
        } else {
            effective.as_str()
        };
        let item_icon_w = if is_sys {
            system_icon_w
        } else if item.icon.to_icon_name().is_some() {
            icon_w
        } else {
            0.0
        };
        let item_w = match item.kind {
            BarItemKind::Cpu | BarItemKind::Memory
                if (item.kind == BarItemKind::Cpu && flags.cpu)
                    || (item.kind == BarItemKind::Memory && flags.memory) =>
            {
                let units = estimate_template_units(fmt, &[("{value}", 4.0)]);
                item_icon_w + units * char_w
            }
            BarItemKind::Network if flags.network => {
                let units = estimate_template_units(
                    fmt,
                    &[("{up}", rate_slot_units), ("{down}", rate_slot_units)],
                );
                item_icon_w + units * char_w
            }
            BarItemKind::NetUpload | BarItemKind::NetDownload if flags.network => {
                let units = estimate_template_units(fmt, &[("{value}", rate_slot_units)]);
                item_icon_w + units * char_w
            }
            BarItemKind::Disk if flags.disk => {
                let units = estimate_template_units(fmt, &[("{value}", rate_slot_units)]);
                item_icon_w + units * char_w
            }
            BarItemKind::Uptime | BarItemKind::IdleTime
                if (item.kind == BarItemKind::Uptime && flags.uptime)
                    || (item.kind == BarItemKind::IdleTime && flags.idle) =>
            {
                let units = estimate_template_units(fmt, &[("{value}", 6.0)]);
                item_icon_w + units * char_w
            }
            BarItemKind::Plugin if !plugin_text.is_empty() => {
                let plugin_units = text_display_units(plugin_text.as_ref());
                let units = estimate_template_units(fmt, &[("{value}", plugin_units)]);
                item_icon_w + units * char_w
            }
            BarItemKind::Webhook if webhook_has_content => item_icon_w + extra_webhook,
            _ => continue,
        };
        items_w.push((item.row, item_w));
    }

    let mut row0_w = 12.0_f32;
    let mut row1_w = 12.0_f32;
    let mut row0_n = 0usize;
    let mut row1_n = 0usize;
    for &(row, slot_w) in &items_w {
        if row > 0 {
            if row1_n > 0 {
                row1_w += BAR_SLOT_GAP;
            }
            row1_w += slot_w;
            row1_n += 1;
        } else {
            if row0_n > 0 {
                row0_w += BAR_SLOT_GAP;
            }
            row0_w += slot_w;
            row0_n += 1;
        }
    }

    let two_row_w = row0_w.max(row1_w).max(120.0 * font_ratio).min(MAX_BAR_WIDTH).ceil();
    let single_row_w = row0_w.max(120.0 * font_ratio).min(MAX_BAR_WIDTH).ceil();
    if is_two_row {
        (
            two_row_w,
            ((fs * 1.15 + 4.0) * 2.0 + 4.0).max(40.0).ceil(),
        )
    } else {
        (single_row_w, (fs + 22.0).max(34.0).ceil())
    }
}

fn threshold_color_hex(default_hex: u32, val: f32, warn: f32, crit: f32) -> u32 {
    if crit > 0.0 && val >= crit {
        0xEF4444 // 红色危险
    } else if warn > 0.0 && val >= warn {
        0xF59E0B // 橙色警告
    } else {
        default_hex
    }
}

fn push_literal_segments(out: &mut Vec<(String, u32)>, lit: &str, label_hex: u32, text_hex: u32) {
    let mut rest = lit;
    while let Some(pct_idx) = rest.find('%') {
        if pct_idx > 0 {
            out.push((rest[..pct_idx].to_string(), label_hex));
        }
        out.push(("%".to_string(), text_hex));
        rest = &rest[pct_idx + 1..];
    }
    if !rest.is_empty() {
        out.push((rest.to_string(), label_hex));
    }
}

pub(super) fn split_template_segments(
    template: &str,
    replacements: &[(&str, &str, u32)],
    label_hex: u32,
    text_hex: u32,
) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor < template.len() {
        let rest = &template[cursor..];
        let mut matched: Option<(&str, &str, u32)> = None;
        for &(needle, val, color) in replacements {
            if !needle.is_empty() && rest.starts_with(needle) {
                matched = Some((needle, val, color));
                break;
            }
        }
        if let Some((needle, val, color)) = matched {
            cursor += needle.len();
            let mut seg = val.to_string();
            if template[cursor..].starts_with('%') {
                seg.push('%');
                cursor += 1;
            }
            if !seg.is_empty() {
                out.push((seg, color));
            }
        } else {
            let next_idx = replacements
                .iter()
                .filter(|(needle, _, _)| !needle.is_empty())
                .filter_map(|(needle, _, _)| rest.find(needle))
                .min()
                .unwrap_or(rest.len());
            let lit = &rest[..next_idx.max(1)];
            push_literal_segments(&mut out, lit, label_hex, text_hex);
            cursor += lit.len();
        }
    }
    out
}

pub(super) fn build_bar_entries(cfg: &AppConfig, snap: &MetricsSnapshot) -> Vec<BarEntry> {
    let text_hex = cfg.parsed_text_color();
    let label_hex = cfg.parsed_label_color();
    const MB: f32 = 1024.0 * 1024.0;
    let flags = cfg.collect_flags();
    let plugin_text = resolve_plugin_text(cfg, snap);

    let up_color = if cfg.enable_net_up_alert {
        threshold_color_hex(
            text_hex,
            snap.upload_bps as f32 / MB,
            cfg.net_up_warn_mbps,
            cfg.net_up_crit_mbps,
        )
    } else {
        text_hex
    };
    let down_color = if cfg.enable_net_down_alert {
        threshold_color_hex(
            text_hex,
            snap.download_bps as f32 / MB,
            cfg.net_down_warn_mbps,
            cfg.net_down_crit_mbps,
        )
    } else {
        text_hex
    };
    let disk_color = if cfg.enable_disk_alert {
        threshold_color_hex(
            text_hex,
            snap.disk_bps as f32 / MB,
            cfg.disk_warn_mbps,
            cfg.disk_crit_mbps,
        )
    } else {
        text_hex
    };

    let rate_worst = format!("99.9{}", max_rate_unit(cfg));
    let fmt_rate = |bps: u64| {
        format_rate_with_units(bps, &cfg.rate_unit_k, &cfg.rate_unit_m, &cfg.rate_unit_g)
    };
    let mut entries = Vec::with_capacity(cfg.bar_items.len());
    for item in &cfg.bar_items {
        if !item.enabled {
            continue;
        }
        let icon = item.icon.to_icon_name();
        let row = item.row.min(1);
        let is_sys = item.kind.is_system_collector();
        let effective = item.effective_format();
        let fmt = if is_sys {
            effective.trim_start()
        } else {
            effective.as_str()
        };
        match item.kind {
            BarItemKind::Cpu if flags.cpu => {
                let c = if cfg.enable_usage_alert {
                    threshold_color_hex(
                        text_hex,
                        snap.cpu_percent,
                        cfg.warn_threshold as f32,
                        cfg.crit_threshold as f32,
                    )
                } else {
                    text_hex
                };
                let val = format_adaptive_number(snap.cpu_percent as f64);
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", val.as_str(), c)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", "99.9");
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::Memory if flags.memory => {
                let c = if cfg.enable_usage_alert {
                    threshold_color_hex(
                        text_hex,
                        snap.mem_percent,
                        cfg.warn_threshold as f32,
                        cfg.crit_threshold as f32,
                    )
                } else {
                    text_hex
                };
                let val = format_adaptive_number(snap.mem_percent as f64);
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", val.as_str(), c)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", "99.9");
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::Network if flags.network => {
                let up = fmt_rate(snap.upload_bps);
                let down = fmt_rate(snap.download_bps);
                let segments = split_template_segments(
                    fmt,
                    &[
                        ("{up}", up.as_str(), up_color),
                        ("{down}", down.as_str(), down_color),
                    ],
                    label_hex,
                    text_hex,
                );
                let worst = fmt
                    .replace("{up}", &rate_worst)
                    .replace("{down}", &rate_worst);
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::NetUpload if flags.network => {
                let up = fmt_rate(snap.upload_bps);
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", up.as_str(), up_color)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", &rate_worst);
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::NetDownload if flags.network => {
                let down = fmt_rate(snap.download_bps);
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", down.as_str(), down_color)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", &rate_worst);
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::Disk if flags.disk => {
                let disk = fmt_rate(snap.disk_bps);
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", disk.as_str(), disk_color)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", &rate_worst);
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::Uptime | BarItemKind::IdleTime
                if (item.kind == BarItemKind::Uptime && flags.uptime)
                    || (item.kind == BarItemKind::IdleTime && flags.idle) =>
            {
                let (secs, show_secs, worst_val) = if item.kind == BarItemKind::Uptime {
                    (snap.uptime_secs, false, "99d23h")
                } else {
                    (snap.idle_secs, true, "59m59s")
                };
                let dur = format_duration_compact(secs, show_secs);
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", dur.as_str(), text_hex)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", worst_val);
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::Plugin if !plugin_text.is_empty() => {
                let segments = split_template_segments(
                    fmt,
                    &[("{value}", plugin_text.as_ref(), text_hex)],
                    label_hex,
                    text_hex,
                );
                let worst = fmt.replace("{value}", plugin_text.as_ref());
                entries.push(BarEntry::single(
                    is_sys,
                    icon,
                    label_hex,
                    segments,
                    Vec::new(),
                    worst,
                    row,
                ));
            }
            BarItemKind::Webhook if cfg.webhook_server.enabled => {
                let mut bar_groups = Vec::new();
                for grp in &snap.webhook_groups {
                    let show_text =
                        cfg.webhook_server.show_text && !grp.text.trim().is_empty();
                    let dots = if cfg.webhook_server.show_dots {
                        grp.dots.clone()
                    } else {
                        Vec::new()
                    };
                    if show_text || !dots.is_empty() {
                        let segments = if show_text {
                            split_template_segments(
                                fmt,
                                &[("{value}", grp.text.as_str(), text_hex)],
                                label_hex,
                                text_hex,
                            )
                        } else {
                            Vec::new()
                        };
                        bar_groups.push(BarGroup { segments, dots });
                    }
                }
                if !bar_groups.is_empty() {
                    entries.push(BarEntry {
                        is_system: is_sys,
                        icon,
                        icon_color: label_hex,
                        groups: bar_groups,
                        worst: String::new(),
                        row,
                    });
                }
            }
            _ => {}
        }
    }
    entries
}
