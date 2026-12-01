use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cpui::{IconName, Ui};

use super::{section_header, SettingsState};
use crate::config::{BarIconKind, ValueFilter, ValueReplacement, WebhookPluginConfig};
use crate::plugins::{fetch_plugin_once, shared_http_client};

fn format_interval(secs: u64) -> String {
    if secs >= 60 && secs.is_multiple_of(60) {
        format!("{} 分钟 ({} 秒)", secs / 60, secs)
    } else {
        format!("{} 秒", secs)
    }
}

pub(super) fn render_api_caller_tab(
    ui: &mut Ui<'_>,
    state: &mut SettingsState,
    force_plugin_refresh: &Arc<AtomicBool>,
) {
    ui.alert("定时主动调用外部 HTTP API（GET/POST）并提取 JSON 字段，显示在任务栏“API 插件”组件上。")
        .primary();

    // 1. API 数据源列表
    ui.card().children(|ui| {
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            section_header(ui, IconName::Globe, "API 数据源列表");
            ui.spacer();
            if ui
                .button("新增 API")
                .icon(IconName::Plus)
                .outline()
                .small()
                .clicked()
            {
                state.draft.plugins.push(WebhookPluginConfig {
                    enabled: true,
                    name: format!("API{}", state.draft.plugins.len() + 1),
                    show_name: true,
                    method: "GET".into(),
                    url: String::new(),
                    headers: String::new(),
                    body: String::new(),
                    timeout_secs: 10,
                    interval_secs: 900,
                    json_path: String::new(),
                    format: "{value}".into(),
                    placeholder: "--".into(),
                    icon: BarIconKind::Globe,
                    ..WebhookPluginConfig::default()
                });
                state.selected_plugin = state.draft.plugins.len() - 1;
            }
            if state.draft.plugins.len() > 1
                && ui
                    .button("删除当前")
                    .icon(IconName::Trash)
                    .danger()
                    .small()
                    .clicked()
            {
                let idx = state.selected_plugin.min(state.draft.plugins.len() - 1);
                state.draft.plugins.remove(idx);
                state.selected_plugin = state.selected_plugin.saturating_sub(1);
            }
        });

        ui.flow().gap(6).children(|ui| {
            let count = state.draft.plugins.len();
            for idx in 0..count {
                let p = &state.draft.plugins[idx];
                let title = if p.name.trim().is_empty() {
                    format!("#{} 未命名", idx + 1)
                } else {
                    format!("#{} {}", idx + 1, p.name)
                };
                let label = if p.enabled {
                    title
                } else {
                    format!("{title} (停用)")
                };
                let btn = ui.button(label).small();
                let resp = if state.selected_plugin == idx {
                    btn.primary()
                } else {
                    btn.outline()
                };
                if resp.clicked() {
                    state.selected_plugin = idx;
                }
            }
        });
    });

    let idx = state
        .selected_plugin
        .min(state.draft.plugins.len().saturating_sub(1));
    if let Some(plugin) = state.draft.plugins.get_mut(idx) {
        ui.card().children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.switch(&mut plugin.enabled, "启用此 API 拉取任务");
                ui.spacer();
                ui.text("快速预设:").text_sm().muted();
                if ui.button("北京天气").outline().small().clicked() {
                    plugin.name = "天气".into();
                    plugin.method = "GET".into();
                    plugin.url = "https://wttr.in/Beijing?format=%c+%C+%t&lang=zh-cn".into();
                    plugin.json_path.clear();
                    plugin.format = "{value}".into();
                    plugin.value_filters = vec![
                        ValueFilter::Trim,
                        ValueFilter::CollapseSpaces,
                    ];
                    plugin.value_replacements = vec![ValueReplacement {
                        pattern: r"\+(\d)".into(),
                        replacement: "$1".into(),
                    }];
                    plugin.icon = BarIconKind::Sun;
                }
                if ui.button("公网 IP").outline().small().clicked() {
                    plugin.name = "IP".into();
                    plugin.method = "GET".into();
                    plugin.url = "https://api.ipify.org?format=json".into();
                    plugin.json_path = "ip".into();
                    plugin.format = "{value}".into();
                    plugin.value_filters.clear();
                    plugin.value_replacements.clear();
                    plugin.icon = BarIconKind::Globe;
                }
            });

            ui.separator();

            ui.form().children(|ui| {
                ui.field("名称与方法").children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text_input(&mut plugin.name)
                            .placeholder("天气")
                            .w_fill();
                        let method_options = [
                            ("GET", "GET"),
                            ("POST", "POST"),
                            ("PUT", "PUT"),
                            ("PATCH", "PATCH"),
                            ("DELETE", "DELETE"),
                        ];
                        let mut cur_method = plugin.method.to_ascii_uppercase();
                        if !method_options.iter().any(|(m, _)| *m == cur_method) {
                            cur_method = "GET".into();
                        }
                        let mut selected = cur_method.as_str();
                        if ui.select(&mut selected, &method_options).w(108).changed() {
                            plugin.method = selected.to_string();
                        }
                    });
                });

                ui.field("API URL").children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        ui.text_input(&mut plugin.url).placeholder("https://...");
                        let url_trim = plugin.url.trim();
                        if !url_trim.is_empty()
                            && !url_trim.starts_with("http://")
                            && !url_trim.starts_with("https://")
                        {
                            ui.badge("URL 须以 http:// 或 https:// 开头").danger();
                        }
                    });
                });

                ui.field("JSON 路径")
                    .description("支持多个路径（用逗号、分号或换行分隔），按顺序对应 {1}、{2}...；留空则直接取纯文本响应")
                    .children(|ui| {
                        ui.textarea(&mut plugin.json_path)
                            .multiline(2)
                            .placeholder("current_condition.0.temp_C, current_condition.0.windspeedKmph");
                    });

                ui.field("值模板")
                    .description("支持 {1} {2}... 对应各路径结果，或使用 {value} 与 {name}；前置/后置请到布局中的 API 插件组件配置")
                    .children(|ui| {
                        ui.text_input(&mut plugin.format).placeholder("{1}°C 风{2}");
                    });

                ui.field("值处理")
                    .description("内置规则按固定顺序执行；复杂替换可在下方添加多条自定义正则，按顺序执行")
                    .children(|ui| {
                        ui.column().w_fill().gap(8).children(|ui| {
                            ui.flow().gap(12).children(|ui| {
                                for &filter in ValueFilter::ALL {
                                    let mut enabled = plugin.value_filters.contains(&filter);
                                    if ui.checkbox(&mut enabled, filter.label()).changed() {
                                        if enabled {
                                            plugin.value_filters.push(filter);
                                            plugin.value_filters.sort_by_key(|f| {
                                                ValueFilter::ALL
                                                    .iter()
                                                    .position(|item| item == f)
                                                    .unwrap_or(usize::MAX)
                                            });
                                        } else {
                                            plugin.value_filters.retain(|f| *f != filter);
                                        }
                                    }
                                }
                            });

                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text("自定义替换").text_sm().muted();
                                ui.spacer();
                                if ui
                                    .button("添加规则")
                                    .icon(IconName::Plus)
                                    .outline()
                                    .small()
                                    .clicked()
                                {
                                    plugin.value_replacements.push(ValueReplacement::default());
                                }
                            });

                            let mut remove_idx = None;
                            for (idx, rule) in plugin.value_replacements.iter_mut().enumerate() {
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    ui.text_input(&mut rule.pattern)
                                        .placeholder(r"正则，如 \+(\d)")
                                        .w_fill();
                                    ui.text_input(&mut rule.replacement)
                                        .placeholder("替换为，如 $1")
                                        .w_fill();
                                    if ui
                                        .button("删除")
                                        .icon(IconName::Trash)
                                        .danger()
                                        .small()
                                        .clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                plugin.value_replacements.remove(idx);
                            }
                        });
                    });

                ui.field("无数据占位符")
                    .description("初始打开尚未拉取到数据或未填写 URL 时显示；留空则暂不显示")
                    .children(|ui| {
                        ui.text_input(&mut plugin.placeholder).placeholder("--");
                    });

                ui.field("拉取周期").children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.slider(&mut plugin.interval_secs, 60..=3600)
                            .step(60)
                            .w_fill();
                        ui.badge(format_interval(plugin.interval_secs));
                    });
                });

                ui.field("请求超时").children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.slider(&mut plugin.timeout_secs, 2..=30)
                            .step(1)
                            .w_fill();
                        ui.badge(format!("{} 秒", plugin.timeout_secs));
                    });
                });
            });

            ui.collapsible("请求体 Body 与自定义 Headers").children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        ui.text("请求体 Body（适用于 POST / PUT / PATCH / DELETE；JSON 自动附加 Content-Type）")
                            .text_sm()
                            .muted();
                        ui.textarea(&mut plugin.body)
                            .multiline(3)
                            .placeholder(r#"{"query": "status"}"#);
                    });
                    ui.column().w_fill().gap(4).children(|ui| {
                        ui.text("自定义 Headers：每行一个 Key: Value，例如 Authorization: Bearer xxx")
                            .text_sm()
                            .muted();
                        ui.textarea(&mut plugin.headers)
                            .multiline(2)
                            .placeholder("Authorization: Bearer xxx");
                    });
                });
            });

            ui.separator();

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui
                    .button("立即测试请求")
                    .icon(IconName::Play)
                    .outline()
                    .small()
                    .clicked()
                {
                    force_plugin_refresh.store(true, Ordering::Relaxed);
                    let test_cfg = plugin.clone();
                    let result_box = Arc::clone(&state.plugin_test_result);
                    let waker = ui.waker();
                    if let Ok(mut guard) = result_box.lock() {
                        *guard = "请求中...".into();
                    }
                    std::thread::spawn(move || {
                        let res = shared_http_client().and_then(|c| fetch_plugin_once(c, &test_cfg));
                        if let Ok(mut guard) = result_box.lock() {
                            *guard = match res {
                                Ok(v) => format!("测试成功 -> {v}"),
                                Err(e) => format!("测试失败 -> {e}"),
                            };
                        }
                        waker.wake();
                    });
                }

                if let Ok(res_text) = state.plugin_test_result.lock() {
                    if res_text.as_str() == "请求中..." {
                        ui.row().gap(6).items_center().children(|ui| {
                            ui.spinner();
                            ui.text("正在请求接口...").text_sm().muted();
                        });
                    } else if res_text.starts_with("测试成功") {
                        ui.badge(&*res_text).success();
                    } else if res_text.starts_with("测试失败") {
                        ui.badge(&*res_text).danger();
                    }
                }
            });
        });
    }
}
