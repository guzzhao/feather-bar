use cpui::{IconName, Tone, Ui};

use super::layout_helpers::item_kind_name;
use super::layout_preview::render_layout_preview_card;
use super::{section_header, SettingsState};
use crate::config::{BarIconKind, BarItemKind};

struct RateThresholdSpec<'a> {
    title: &'a str,
    enabled: &'a mut bool,
    warn_val: &'a mut f32,
    crit_val: &'a mut f32,
    warn_range: std::ops::RangeInclusive<f32>,
    crit_range: std::ops::RangeInclusive<f32>,
    warn_step: f32,
    crit_step: f32,
}

fn render_rate_threshold_card(ui: &mut Ui<'_>, spec: RateThresholdSpec<'_>) {
    let fmt_mbps = |v: f32| -> String {
        if v <= 0.0 {
            "0 MB/s".into()
        } else {
            format!("{v:.0} MB/s")
        }
    };
    let enabled = *spec.enabled;
    ui.column()
        .p(10)
        .gap(6)
        .bg_muted()
        .rounded_md()
        .children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(spec.title).font_semibold();
                ui.spacer();
                ui.switch(spec.enabled, "");
            });
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("警戒").text_sm().muted().w(32);
                ui.slider(spec.warn_val, spec.warn_range)
                    .step(spec.warn_step)
                    .disabled(!enabled)
                    .w_fill();
                if enabled {
                    ui.badge(fmt_mbps(*spec.warn_val)).warning();
                } else {
                    ui.badge("已关闭").tone(Tone::Neutral);
                }
            });
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("危险").text_sm().muted().w(32);
                ui.slider(spec.crit_val, spec.crit_range)
                    .step(spec.crit_step)
                    .disabled(!enabled)
                    .w_fill();
                if *spec.warn_val > 0.0 && *spec.crit_val > 0.0 && *spec.crit_val < *spec.warn_val {
                    *spec.crit_val = *spec.warn_val;
                }
                if enabled {
                    ui.badge(fmt_mbps(*spec.crit_val)).danger();
                } else {
                    ui.badge("已关闭").tone(Tone::Neutral);
                }
            });
        });
}

pub(super) fn render_layout_and_display_tab(ui: &mut Ui<'_>, state: &mut SettingsState) {
    state.draft.sync_layout_rows();

    // 1. 真实预览框 + 未显示组件框
    render_layout_preview_card(ui, state);

    // 2. 选中组件详细编辑
    let len = state.draft.bar_items.len();
    let idx = state.selected_item.min(len.saturating_sub(1));
    state.selected_item = idx;

    ui.card().children(|ui| {
        let current_kind = state.draft.bar_items.get(idx).map(|i| i.kind);
        let cur_enabled = state.draft.bar_items.get(idx).is_some_and(|i| i.enabled);
        let cur_row = state
            .draft
            .bar_items
            .get(idx)
            .map(|i| i.row.min(1))
            .unwrap_or(0);
        let prev_same = (0..idx).rfind(|&i| {
            let it = &state.draft.bar_items[i];
            it.enabled == cur_enabled && (!cur_enabled || it.row.min(1) == cur_row)
        });
        let next_same = ((idx + 1)..len).find(|&i| {
            let it = &state.draft.bar_items[i];
            it.enabled == cur_enabled && (!cur_enabled || it.row.min(1) == cur_row)
        });
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            section_header(
                ui,
                IconName::Edit,
                &format!(
                    "组件属性: {}",
                    current_kind.map(item_kind_name).unwrap_or("无")
                ),
            );
            ui.spacer();
            if ui
                .button("前移")
                .icon(IconName::ArrowLeft)
                .outline()
                .small()
                .disabled(prev_same.is_none())
                .clicked()
            {
                if let Some(target) = prev_same {
                    state.draft.bar_items.swap(idx, target);
                    state.selected_item = target;
                }
            }
            if ui
                .button("后移")
                .icon_end(IconName::ArrowRight)
                .outline()
                .small()
                .disabled(next_same.is_none())
                .clicked()
            {
                if let Some(target) = next_same {
                    state.draft.bar_items.swap(idx, target);
                    state.selected_item = target;
                }
            }
            if state.dragging_item.is_some()
                && ui.button("结束拖动").ghost().small().clicked()
            {
                state.dragging_item = None;
            }
        });

        let selected_idx = state.selected_item.min(state.draft.bar_items.len().saturating_sub(1));
        if selected_idx < state.draft.bar_items.len() {
            let selected_kind = state.draft.bar_items[selected_idx].kind;
            ui.form().children(|ui| {
                let item = &mut state.draft.bar_items[selected_idx];
                let placeholder_hint = match item.kind {
                    BarItemKind::Network => {
                        "可用占位符: {up}（上传）、{down}（下载）；前置/后置会自动拼接"
                    }
                    BarItemKind::Plugin => {
                        "可用占位符: {value}（API 插件输出）；插件的前置/后置统一在此组件的“前置/后置文字”中配置"
                    }
                    _ => "可用占位符: {value}；前置/后置会自动拼接",
                };
                ui.field("前置文字").children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.checkbox(&mut item.prefix_enabled, "启用前置");
                        ui.text_input(&mut item.prefix)
                            .placeholder(if selected_kind == BarItemKind::Plugin {
                                "如 天气 "
                            } else {
                                "如 CPU "
                            })
                            .w_fill();
                    });
                });
                ui.field("值模板")
                    .description(placeholder_hint)
                    .children(|ui| {
                        ui.text_input(&mut item.format)
                            .placeholder(match item.kind {
                                BarItemKind::Network => "↑{up} ↓{down}",
                                BarItemKind::NetUpload => "↑{value}",
                                BarItemKind::NetDownload => "↓{value}",
                                BarItemKind::Cpu | BarItemKind::Memory => "{value}",
                                BarItemKind::Disk => "{value}",
                                BarItemKind::Uptime | BarItemKind::IdleTime => "{value}",
                                BarItemKind::Plugin | BarItemKind::Webhook => "{value}",
                            });
                    });
                ui.field("后置文字").children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.checkbox(&mut item.suffix_enabled, "启用后置");
                        ui.text_input(&mut item.suffix)
                            .placeholder(if selected_kind == BarItemKind::Plugin {
                                "如 °C"
                            } else {
                                "如 %"
                            })
                            .w_fill();
                    });
                });

                ui.field("前置图标").children(|ui| {
                    ui.flow().gap(6).children(|ui| {
                        for &icon_kind in BarIconKind::ALL {
                            let is_curr = item.icon == icon_kind;
                            let mut btn = ui.button(icon_kind.label()).small();
                            if let Some(icon_name) = icon_kind.to_cpui_icon() {
                                btn = btn.icon(icon_name);
                            }
                            let resp = if is_curr {
                                btn.primary()
                            } else {
                                btn.outline()
                            };
                            if resp.clicked() {
                                item.icon = icon_kind;
                            }
                        }
                    });
                });

                if matches!(
                    selected_kind,
                    BarItemKind::Network
                        | BarItemKind::NetUpload
                        | BarItemKind::NetDownload
                        | BarItemKind::Disk
                ) {
                    ui.field("速率单位")
                        .description("自定义 K / M / G 档位显示文本（作用于网速与磁盘）")
                        .children(|ui| {
                            ui.column().w_fill().gap(6).children(|ui| {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.text("K").text_sm().muted();
                                    ui.text_input(&mut state.draft.rate_unit_k)
                                        .placeholder("K")
                                        .w_fill();
                                    ui.text("M").text_sm().muted();
                                    ui.text_input(&mut state.draft.rate_unit_m)
                                        .placeholder("M")
                                        .w_fill();
                                    ui.text("G").text_sm().muted();
                                    ui.text_input(&mut state.draft.rate_unit_g)
                                        .placeholder("G")
                                        .w_fill();
                                });
                                ui.row().gap(6).items_center().children(|ui| {
                                    ui.text("预设:").text_sm().muted();
                                    for (label, k, m, g) in [
                                        ("K / M / G", "K", "M", "G"),
                                        ("K/s / M/s / G/s", "K/s", "M/s", "G/s"),
                                        ("KB/s / MB/s / GB/s", "KB/s", "MB/s", "GB/s"),
                                    ] {
                                        if ui.button(label).outline().small().clicked() {
                                            state.draft.rate_unit_k = k.into();
                                            state.draft.rate_unit_m = m.into();
                                            state.draft.rate_unit_g = g.into();
                                        }
                                    }
                                });
                            });
                        });
                }

                if selected_kind == BarItemKind::Plugin && !state.draft.plugins.is_empty() {
                    ui.field("插件名称")
                        .description("控制 API 插件是否在任务栏显示名称")
                        .children(|ui| {
                            if state.draft.plugins.len() == 1 {
                                ui.switch(
                                    &mut state.draft.plugins[0].show_name,
                                    "在任务栏显示插件名称",
                                );
                            } else {
                                ui.flow().gap(10).children(|ui| {
                                    for (i, plugin) in state.draft.plugins.iter_mut().enumerate() {
                                        let label = if plugin.name.trim().is_empty() {
                                            format!("#{} 未命名", i + 1)
                                        } else {
                                            format!("显示 {}", plugin.name.trim())
                                        };
                                        ui.switch(&mut plugin.show_name, label);
                                    }
                                });
                            }
                        });
                }
            });
        }
    });

    // 3. 告警阈值与采样频率
    ui.card().children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            section_header(ui, IconName::Warning, "告警阈值与采样频率");
            ui.spacer();
            ui.text("每项可单独开启或关闭").text_sm().muted();
        });

        ui.grid_cols(2).gap(10).children(|ui| {
            ui.column()
                .p(10)
                .gap(6)
                .bg_muted()
                .rounded_md()
                .children(|ui| {
                    ui.row().w_fill().items_center().children(|ui| {
                        ui.text("CPU / 内存 (%)").font_semibold();
                        ui.spacer();
                        ui.switch(&mut state.draft.enable_usage_alert, "");
                    });
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("警戒").text_sm().muted().w(32);
                        ui.slider(&mut state.draft.warn_threshold, 30..=95)
                            .step(5)
                            .disabled(!state.draft.enable_usage_alert)
                            .w_fill();
                        if state.draft.enable_usage_alert {
                            ui.badge(format!("{}%", state.draft.warn_threshold)).warning();
                        } else {
                            ui.badge("已关闭").tone(Tone::Neutral);
                        }
                    });
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("危险").text_sm().muted().w(32);
                        ui.slider(&mut state.draft.crit_threshold, 50..=99)
                            .step(5)
                            .disabled(!state.draft.enable_usage_alert)
                            .w_fill();
                        if state.draft.crit_threshold < state.draft.warn_threshold {
                            state.draft.crit_threshold = state.draft.warn_threshold;
                        }
                        if state.draft.enable_usage_alert {
                            ui.badge(format!("{}%", state.draft.crit_threshold)).danger();
                        } else {
                            ui.badge("已关闭").tone(Tone::Neutral);
                        }
                    });
                });

            render_rate_threshold_card(
                ui,
                RateThresholdSpec {
                    title: "下载网速 (MB/s)",
                    enabled: &mut state.draft.enable_net_down_alert,
                    warn_val: &mut state.draft.net_down_warn_mbps,
                    crit_val: &mut state.draft.net_down_crit_mbps,
                    warn_range: 1.0..=200.0,
                    crit_range: 1.0..=500.0,
                    warn_step: 2.0,
                    crit_step: 5.0,
                },
            );

            render_rate_threshold_card(
                ui,
                RateThresholdSpec {
                    title: "上传网速 (MB/s)",
                    enabled: &mut state.draft.enable_net_up_alert,
                    warn_val: &mut state.draft.net_up_warn_mbps,
                    crit_val: &mut state.draft.net_up_crit_mbps,
                    warn_range: 1.0..=100.0,
                    crit_range: 1.0..=200.0,
                    warn_step: 1.0,
                    crit_step: 2.0,
                },
            );

            render_rate_threshold_card(
                ui,
                RateThresholdSpec {
                    title: "磁盘读写 (MB/s)",
                    enabled: &mut state.draft.enable_disk_alert,
                    warn_val: &mut state.draft.disk_warn_mbps,
                    crit_val: &mut state.draft.disk_crit_mbps,
                    warn_range: 1.0..=300.0,
                    crit_range: 1.0..=600.0,
                    warn_step: 5.0,
                    crit_step: 10.0,
                },
            );
        });

        ui.form().children(|ui| {
            ui.field("采样周期")
                .description("开启后按周期采集 CPU/内存/网速/磁盘/运行时长/空闲时长；关闭可暂停后台系统采样")
                .children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.switch(&mut state.draft.enable_sampling, "");
                        ui.slider(&mut state.draft.refresh_interval_ms, 500..=5000)
                            .step(250)
                            .disabled(!state.draft.enable_sampling)
                            .w_fill();
                        if state.draft.enable_sampling {
                            ui.badge(format!(
                                "{:.2} 秒 ({} ms)",
                                state.draft.refresh_interval_ms as f32 / 1000.0,
                                state.draft.refresh_interval_ms
                            ));
                        } else {
                            ui.badge("已暂停").tone(Tone::Neutral);
                        }
                    });
                });
        });
    });
}
