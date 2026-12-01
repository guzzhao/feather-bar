use cpui::{Color, CursorIcon, IconName, Place, Tone, Ui};

use super::layout_helpers::{
    compute_row_insertion, item_kind_name, pointer_in_rect, sample_preview_text, DropTarget,
};
use super::{section_header, SettingsState};
use crate::config::{AppConfig, BarItemConfig, BarItemKind, LayoutMode};

struct PreviewPalette {
    active_text_color: Color,
    active_label_color: Color,
    hidden_text_color: Color,
    hover_bg: Color,
    alpha: f32,
    wh_show_text: bool,
    wh_show_dots: bool,
    wh_dot_size: f32,
    preview_icon_size: f32,
    reserve_sys_icon: bool,
}

const PREVIEW_CHIP_PAD_X: f32 = 8.0;
const PREVIEW_ICON_GAP: f32 = 2.0;
const PREVIEW_CHAR_W: f32 = 7.2;

fn preview_text_units(s: &str) -> f32 {
    s.trim_start()
        .chars()
        .map(|c| if c.is_ascii() { 1.0 } else { 1.9 })
        .sum()
}

fn preview_worst_rate(cfg: &AppConfig) -> String {
    let unit = [
        cfg.rate_unit_k.as_str(),
        cfg.rate_unit_g.as_str(),
        cfg.rate_unit_m.as_str(),
    ]
    .into_iter()
    .max_by(|a, b| preview_text_units(a).total_cmp(&preview_text_units(b)))
    .unwrap_or("M");
    format!("99.9{unit}")
}

fn preview_worst_text(item: &BarItemConfig, cfg: &AppConfig) -> String {
    let rate = preview_worst_rate(cfg);
    let fmt = item.effective_format();
    match item.kind {
        BarItemKind::Cpu | BarItemKind::Memory => fmt.replace("{value}", "99.9"),
        BarItemKind::Network => fmt.replace("{up}", &rate).replace("{down}", &rate),
        BarItemKind::NetUpload | BarItemKind::NetDownload | BarItemKind::Disk => {
            fmt.replace("{value}", &rate)
        }
        BarItemKind::Uptime => fmt.replace("{value}", "99d23h"),
        BarItemKind::IdleTime => fmt.replace("{value}", "59m59s"),
        BarItemKind::Plugin | BarItemKind::Webhook => sample_preview_text(item, cfg),
    }
}

/// 预览槽宽取该组件自身的最坏情况，数值变化或取消图标都不会让整行重新排版。
fn preview_system_chip_width(
    item: &BarItemConfig,
    cfg: &AppConfig,
    icon_size: f32,
    reserve_icon: bool,
) -> f32 {
    let text_units = preview_text_units(&preview_worst_text(item, cfg));
    let icon_col = if reserve_icon {
        icon_size + PREVIEW_ICON_GAP
    } else {
        0.0
    };
    PREVIEW_CHIP_PAD_X * 2.0 + icon_col + text_units * PREVIEW_CHAR_W
}

fn draw_preview_chip(
    ui: &mut Ui<'_>,
    state: &mut SettingsState,
    idx: usize,
    in_preview: bool,
    pal: &PreviewPalette,
    toggle_idx: &mut Option<usize>,
    collected_chips: &mut Vec<(usize, cpui_render::Rect)>,
) {
    let t = ui.theme();
    let item = &state.draft.bar_items[idx];
    let selected = state.selected_item == idx;
    let is_being_dragged = state.drag_active && state.dragging_item == Some(idx);
    let chip_alpha = if is_being_dragged { 0.32 } else { 1.0 };
    let kind_key = (item.kind as u8) + if in_preview { 0 } else { 100 };

    let is_sys_preview = in_preview && item.kind.is_system_collector();
    let sys_chip_w = if is_sys_preview {
        preview_system_chip_width(
            item,
            &state.draft,
            pal.preview_icon_size,
            pal.reserve_sys_icon,
        )
    } else {
        0.0
    };
    let (_, row_resp) = ui.key(kind_key, |ui| {
        ui.row()
            .px(PREVIEW_CHIP_PAD_X)
            .py(4)
            .gap(if is_sys_preview {
                PREVIEW_ICON_GAP
            } else {
                4.0
            })
            .items_center()
            .when(is_sys_preview, |c| c.w(sys_chip_w))
            .rounded_sm()
            .border(
                1,
                if is_being_dragged {
                    t.accent.alpha(0.5)
                } else if selected {
                    t.accent
                } else if !in_preview {
                    t.border
                } else {
                    Color::hex(0x000000).alpha(0.0)
                },
            )
            .when(selected && !is_being_dragged, |c| c.bg(t.accent.alpha(0.18)))
            .when(!selected && !in_preview && !is_being_dragged, |c| c.bg(t.surface))
            .hover(|s| s.bg(if in_preview { pal.hover_bg } else { t.muted }))
            .children_with_response(|ui| {
                let icon_col = (if in_preview {
                    pal.active_label_color
                } else {
                    pal.hidden_text_color
                })
                .alpha(chip_alpha);
                if is_sys_preview {
                    // 系统项始终保留图标列；取消图标只隐藏图形，不改变槽宽或文字起点。
                    if pal.reserve_sys_icon {
                        ui.row()
                            .size(pal.preview_icon_size, pal.preview_icon_size)
                            .children(|ui| {
                                if let Some(icon_name) = item.icon.to_cpui_icon() {
                                    ui.icon(icon_name)
                                        .size(pal.preview_icon_size)
                                        .text_color(icon_col);
                                }
                            });
                    }
                } else if let Some(icon_name) = item.icon.to_cpui_icon() {
                    ui.icon(icon_name).size(13.0).text_color(icon_col);
                }
                if !in_preview {
                    ui.text(item_kind_name(item.kind))
                        .text_sm()
                        .font_medium()
                        .text_color(t.foreground.alpha(chip_alpha));
                } else if item.kind == BarItemKind::Webhook {
                    if pal.wh_show_text {
                        ui.text(sample_preview_text(item, &state.draft))
                            .mono()
                            .text_sm()
                            .font_medium()
                            .text_color(pal.active_text_color.alpha(chip_alpha));
                    }
                    if pal.wh_show_dots {
                        for dot_hex in [0x22C55E_u32, 0xF59E0B, 0x3B82F6] {
                            ui.row()
                                .size(pal.wh_dot_size, pal.wh_dot_size)
                                .rounded_full()
                                .bg(Color::hex(dot_hex).alpha(pal.alpha * chip_alpha));
                        }
                    }
                } else {
                    let raw_preview = sample_preview_text(item, &state.draft);
                    let preview = if is_sys_preview {
                        raw_preview.trim_start().to_string()
                    } else {
                        raw_preview
                    };
                    let (prefix, rest) = match item.kind {
                        BarItemKind::Cpu
                        | BarItemKind::Memory
                        | BarItemKind::Uptime
                        | BarItemKind::IdleTime => preview
                            .split_once(' ')
                            .map(|(a, b)| (format!("{a} "), b.to_string()))
                            .unwrap_or_else(|| (String::new(), preview)),
                        _ => (String::new(), preview),
                    };
                    ui.row().gap(0).items_center().children(|ui| {
                        if !prefix.is_empty() {
                            ui.text(prefix)
                                .mono()
                                .text_sm()
                                .font_medium()
                                .text_color(pal.active_label_color.alpha(chip_alpha));
                        }
                        ui.text(rest)
                            .mono()
                            .text_sm()
                            .font_medium()
                            .text_color(pal.active_text_color.alpha(chip_alpha));
                    });
                }
            })
    });

    let rect = row_resp.rect();
    if rect.w > 1.0 && rect.h > 1.0 {
        collected_chips.push((idx, rect));
    }
    if row_resp.hovered() && !state.drag_active {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if row_resp.double_clicked() {
        state.selected_item = idx;
        state.dragging_item = None;
        state.drag_origin = None;
        state.drag_active = false;
        *toggle_idx = Some(idx);
    } else if row_resp.pressed() {
        state.selected_item = idx;
        if state.dragging_item.is_none() {
            state.dragging_item = Some(idx);
            state.drag_origin = ui.input().pointer;
            state.drag_active = false;
            if let Some((px, py)) = ui.input().pointer {
                let gx = (px - rect.x).clamp(4.0, (rect.w - 4.0).max(4.0));
                let gy = (py - rect.y).clamp(4.0, (rect.h - 4.0).max(4.0));
                state.drag_grab_offset = (gx, gy);
            }
        }
    } else if row_resp.clicked() && !state.drag_active {
        state.selected_item = idx;
    }
}

pub(super) fn render_layout_preview_card(ui: &mut Ui<'_>, state: &mut SettingsState) {
    let t = ui.theme();
    ui.card().children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            section_header(ui, IconName::Monitor, "任务栏模拟预览");
            let cur_rows = if state.draft.layout_mode == LayoutMode::TwoRow {
                2
            } else {
                1
            };
            ui.badge(format!("任务栏 {cur_rows} 行（最多 2 行）"));
            ui.spacer();
            ui.tabs(
                &mut state.preview_dark_bg,
                &[(true, "深色"), (false, "浅色")],
            );
        });

        ui.text("单击选中，双击隐藏/恢复；按住拖拽可丝滑调序、拖入第 2 行或移至下方隐藏")
            .text_sm()
            .muted();

        let (preview_bg, preview_border, hidden_text_color, hover_bg) = if state.preview_dark_bg {
            (
                Color::hex(0x18181B),
                Color::hex(0x2E2E35),
                Color::hex(0x71717A),
                Color::hex(0xFFFFFF).alpha(0.08),
            )
        } else {
            (
                Color::hex(0xEFF2F6),
                Color::hex(0xD4D8E0),
                Color::hex(0x64748B),
                Color::hex(0x000000).alpha(0.06),
            )
        };
        let alpha = (state.draft.text_opacity.clamp(30, 100) as f32) / 100.0;
        let preview_fs = state.draft.font_size.clamp(9.0, 18.0);
        let preview_icon_size = (preview_fs + 1.5).max(12.0);
        let reserve_sys_icon =
            state.draft.bar_items.iter().any(|i| {
                i.enabled && i.kind.is_system_collector() && i.icon.to_cpui_icon().is_some()
            });
        let pal = PreviewPalette {
            active_text_color: Color::hex(state.draft.parsed_text_color()).alpha(alpha),
            active_label_color: Color::hex(state.draft.parsed_label_color()).alpha(alpha),
            hidden_text_color,
            hover_bg,
            alpha,
            wh_show_text: state.draft.webhook_server.show_text,
            wh_show_dots: state.draft.webhook_server.show_dots,
            wh_dot_size: (state.draft.webhook_server.dot_size as f32).clamp(5.0, 14.0),
            preview_icon_size,
            reserve_sys_icon,
        };

        if ui.input().down && state.dragging_item.is_some() && !state.drag_active {
            if let (Some((ox, oy)), Some((px, py))) = (state.drag_origin, ui.input().pointer) {
                if (px - ox).hypot(py - oy) > 4.0 {
                    state.drag_active = true;
                }
            }
        }
        if state.drag_active {
            ui.set_cursor(CursorIcon::Grabbing);
        }

        let dragging_idx = state
            .dragging_item
            .filter(|&d| d < state.draft.bar_items.len());
        let drag_active = state.drag_active && dragging_idx.is_some();
        let dragging_is_hidden = drag_active
            && dragging_idx
                .map(|d| !state.draft.bar_items[d].enabled)
                .unwrap_or(false);
        let dragging_is_visible = drag_active
            && dragging_idx
                .map(|d| state.draft.bar_items[d].enabled)
                .unwrap_or(false);

        let row0_indices: Vec<usize> = state
            .draft
            .bar_items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.enabled && item.row == 0)
            .map(|(i, _)| i)
            .collect();
        let row1_indices: Vec<usize> = state
            .draft
            .bar_items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.enabled && item.row > 0)
            .map(|(i, _)| i)
            .collect();
        let disabled_indices: Vec<usize> = state
            .draft
            .bar_items
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.enabled)
            .map(|(i, _)| i)
            .collect();
        let enabled_total = row0_indices.len() + row1_indices.len();

        let mut toggle_idx: Option<usize> = None;
        let mut row0_chips: Vec<(usize, cpui_render::Rect)> = Vec::new();
        let mut row1_chips: Vec<(usize, cpui_render::Rect)> = Vec::new();
        let mut hidden_chips: Vec<(usize, cpui_render::Rect)> = Vec::new();

        let mut row0_rect = cpui_render::Rect::new(0.0, 0.0, 0.0, 0.0);
        let mut row1_rect: Option<cpui_render::Rect> = None;
        let (_, preview_box_resp) = ui
            .column()
            .w_fill()
            .p(12)
            .gap(6)
            .bg(preview_bg)
            .border(1, if dragging_is_hidden { t.accent } else { preview_border })
            .rounded_md()
            .children_with_response(|ui| {
                if enabled_total == 0 {
                    ui.text("暂无显示组件，可双击或从下方“未显示组件”拖入此处")
                        .text_sm()
                        .text_color(pal.hidden_text_color);
                } else {
                    let (_, r0) = ui
                        .row()
                        .w_fill()
                        .overflow_hidden()
                        .gap(8)
                        .items_center()
                        .rounded_sm()
                        .children_with_response(|ui| {
                            for &idx in &row0_indices {
                                draw_preview_chip(
                                    ui,
                                    state,
                                    idx,
                                    true,
                                    &pal,
                                    &mut toggle_idx,
                                    &mut row0_chips,
                                );
                            }
                        });
                    row0_rect = r0.rect();

                    if !row1_indices.is_empty() {
                        let (_, r1) = ui
                            .row()
                            .w_fill()
                            .overflow_hidden()
                            .gap(8)
                            .items_center()
                            .pt(2)
                            .rounded_sm()
                            .children_with_response(|ui| {
                                for &idx in &row1_indices {
                                    draw_preview_chip(
                                        ui,
                                        state,
                                        idx,
                                        true,
                                        &pal,
                                        &mut toggle_idx,
                                        &mut row1_chips,
                                    );
                                }
                            });
                        row1_rect = Some(r1.rect());
                    } else if dragging_is_visible && row0_indices.len() > 1 {
                        let (_, r1_slot) = ui
                            .row()
                            .w_fill()
                            .px(8)
                            .py(5)
                            .center()
                            .rounded_sm()
                            .border(1, t.accent)
                            .children_with_response(|ui| {
                                ui.text("+ 拖到此处增加第 2 行")
                                    .text_sm()
                                    .text_color(pal.hidden_text_color);
                            });
                        row1_rect = Some(r1_slot.rect());
                    }
                }
            });

        ui.column().w_fill().gap(4).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("未显示组件").text_sm().font_medium().muted();
                ui.badge(format!("{}", disabled_indices.len())).tone(Tone::Neutral);
            });

            let (_, hidden_box_resp) = ui
                .column()
                .w_fill()
                .p(10)
                .bg_muted()
                .border(1, if dragging_is_visible { t.accent } else { t.border })
                .rounded_md()
                .children_with_response(|ui| {
                    if disabled_indices.is_empty() {
                        ui.text("全部组件均已显示；双击上方组件或拖入此处可隐藏")
                            .text_sm()
                            .muted();
                    } else {
                        ui.flow().gap(6).children(|ui| {
                            for &idx in &disabled_indices {
                                draw_preview_chip(
                                    ui,
                                    state,
                                    idx,
                                    false,
                                    &pal,
                                    &mut toggle_idx,
                                    &mut hidden_chips,
                                );
                            }
                        });
                    }
                });

            let total_len = state.draft.bar_items.len();
            let resolved_drop = if drag_active {
                if let (Some(d_idx), Some((px, py))) = (dragging_idx, ui.input().pointer) {
                    let can_move_to_row1 = !row1_indices.is_empty() || row0_indices.len() > 1;
                    if pointer_in_rect(hidden_box_resp.rect(), Some((px, py))) {
                        let (ins, _, _, _) = compute_row_insertion(
                            &hidden_chips,
                            d_idx,
                            px,
                            hidden_box_resp.rect(),
                            total_len,
                        );
                        Some(DropTarget::HiddenBox { insert_bar_idx: ins })
                    } else if pointer_in_rect(preview_box_resp.rect(), Some((px, py)))
                        || ui.input().down
                    {
                        let target_row1 = row1_rect.is_some_and(|r1| {
                            let mid_y = if row0_rect.h > 1.0 {
                                (row0_rect.y + row0_rect.h + r1.y) * 0.5
                            } else {
                                r1.y
                            };
                            py >= mid_y
                                && (state.draft.bar_items[d_idx].row > 0
                                    || !state.draft.bar_items[d_idx].enabled
                                    || can_move_to_row1)
                        });
                        if target_row1 {
                            let r1 = row1_rect.unwrap_or(preview_box_resp.rect());
                            let (ins, bx, by, bh) =
                                compute_row_insertion(&row1_chips, d_idx, px, r1, total_len);
                            Some(DropTarget::Row {
                                row: 1,
                                insert_bar_idx: ins,
                                bar_x: bx,
                                bar_y: by,
                                bar_h: bh,
                            })
                        } else {
                            let r0 = if row0_rect.h > 1.0 {
                                row0_rect
                            } else {
                                preview_box_resp.rect()
                            };
                            let (ins, bx, by, bh) =
                                compute_row_insertion(&row0_chips, d_idx, px, r0, total_len);
                            Some(DropTarget::Row {
                                row: 0,
                                insert_bar_idx: ins,
                                bar_x: bx,
                                bar_y: by,
                                bar_h: bh,
                            })
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            if drag_active {
                if let Some(DropTarget::Row {
                    bar_x,
                    bar_y,
                    bar_h,
                    ..
                }) = resolved_drop
                {
                    ui.overlay(Place::At((bar_x - 1.5).max(0.0), bar_y.max(0.0)))
                        .w(3)
                        .h(bar_h.max(20.0))
                        .bg(t.accent)
                        .rounded_sm();
                }

                if let (Some(d_idx), Some((px, py))) = (dragging_idx, ui.input().pointer) {
                    let ghost_item = &state.draft.bar_items[d_idx];
                    let gx = (px - state.drag_grab_offset.0).max(0.0);
                    let gy = (py - state.drag_grab_offset.1).max(0.0);
                    let ghost_text = if ghost_item.enabled {
                        sample_preview_text(ghost_item, &state.draft)
                    } else {
                        item_kind_name(ghost_item.kind).to_string()
                    };
                    let ghost_icon = ghost_item.icon.to_cpui_icon();
                    ui.overlay(Place::At(gx, gy)).children(|ui| {
                        ui.row()
                            .px(8)
                            .py(4)
                            .gap(4)
                            .items_center()
                            .bg(t.surface)
                            .border(1, t.accent)
                            .rounded_sm()
                            .children(|ui| {
                                if let Some(ic) = ghost_icon {
                                    ui.icon(ic).size(13).text_color(t.accent);
                                }
                                ui.text(&ghost_text)
                                    .mono()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(t.foreground);
                            });
                    });
                }
            }

            if let Some(t_idx) = toggle_idx {
                if let Some(item) = state.draft.bar_items.get_mut(t_idx) {
                    item.enabled = !item.enabled;
                    if !item.enabled {
                        item.row = 0;
                    }
                    state.draft.sync_layout_rows();
                }
            }

            if !ui.input().down {
                if drag_active {
                    if let (Some(d_idx), Some(target)) = (dragging_idx, resolved_drop) {
                        let mut moved = state.draft.bar_items.remove(d_idx);
                        let insert_at = match target {
                            DropTarget::Row {
                                row,
                                insert_bar_idx,
                                ..
                            } => {
                                moved.enabled = true;
                                moved.row = row;
                                insert_bar_idx.min(state.draft.bar_items.len())
                            }
                            DropTarget::HiddenBox { insert_bar_idx } => {
                                moved.enabled = false;
                                moved.row = 0;
                                insert_bar_idx.min(state.draft.bar_items.len())
                            }
                        };
                        state.draft.bar_items.insert(insert_at, moved);
                        state.selected_item = insert_at;
                        state.draft.sync_layout_rows();
                    }
                }
                state.dragging_item = None;
                state.drag_origin = None;
                state.drag_active = false;
            }
        });
    });
}
