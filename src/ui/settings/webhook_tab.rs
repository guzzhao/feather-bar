use std::sync::Arc;
use std::time::Duration;

use cpui::{Color, IconName, Tone, Ui};

use super::{section_header, SettingsState};
use crate::plugins::shared_http_client;
use crate::plugins::webhook_server::{normalize_path, WebhookServerStatus};

pub(super) fn render_webhook_server_tab(
    ui: &mut Ui<'_>,
    state: &mut SettingsState,
    status: &WebhookServerStatus,
) {
    ui.alert("在本地启动嵌入式 HTTP 服务接收外部 Webhook 推送（POST JSON/文本 或 GET ?text=...），收到后立即更新任务栏。")
        .success();

    // 1. 当前监听状态卡片
    ui.card().children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            section_header(ui, IconName::Server, "服务运行状态");
            ui.spacer();
            if status.listening {
                let path = if state.draft.webhook_server.path.starts_with('/') {
                    state.draft.webhook_server.path.as_str()
                } else {
                    "/webhook"
                };
                ui.badge(format!("监听中 http://{}{}", status.bound_addr, path))
                    .success();
            } else if !status.last_error.is_empty() {
                ui.badge(&status.last_error).danger();
            } else {
                ui.badge("未启动").tone(Tone::Neutral);
            }
        });

        ui.row().w_fill().gap(12).items_center().children(|ui| {
            ui.text(format!("累计接收请求: {} 次", status.request_count))
                .text_sm()
                .muted();
            ui.badge(format!("活跃组: {}", status.groups.len()))
                .tone(Tone::Neutral);
            ui.spacer();
            if !status.groups.is_empty()
                && ui
                    .button("清空显示")
                    .icon(IconName::Trash)
                    .outline()
                    .small()
                    .clicked()
            {
                state.webhook_clear_requested = true;
            }
        });

        if !status.groups.is_empty() {
            let chip_bg = ui.theme().muted;
            ui.flow().gap(6).children(|ui| {
                for grp in &status.groups {
                    ui.row()
                        .px(8)
                        .py(4)
                        .gap(6)
                        .items_center()
                        .rounded_sm()
                        .bg(chip_bg)
                        .children(|ui| {
                            if !grp.text.is_empty() {
                                ui.text(&grp.text).text_sm().font_medium();
                            } else if !grp.id.is_empty() {
                                ui.text(&grp.id).text_sm().muted();
                            }
                            for dot_hex in &grp.dots {
                                ui.row()
                                    .size(9, 9)
                                    .rounded_full()
                                    .bg(Color::hex(*dot_hex));
                            }
                        });
                }
            });
        }
    });

    // 2. 监听参数配置
    let wh = &mut state.draft.webhook_server;
    ui.card().children(|ui| {
        section_header(ui, IconName::Settings, "监听与解析配置");

        ui.form().children(|ui| {
            ui.field("服务开关").children(|ui| {
                ui.switch(&mut wh.enabled, "启用本地 Webhook HTTP 服务");
            });

            ui.field("显示方式")
                .description("支持单独显示文字、彩色状态小圆点，或图文组合")
                .children(|ui| {
                    ui.grid_cols(2).gap(8).children(|ui| {
                        ui.switch(&mut wh.show_text, "显示推送文字");
                        ui.switch(&mut wh.show_dots, "显示状态小圆点");
                    });
                });

            ui.field("绑定地址与端口")
                .description("仅本机调用推荐 127.0.0.1；局域网推送可设为 0.0.0.0")
                .children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text_input(&mut wh.bind_addr)
                            .placeholder("127.0.0.1")
                            .w_fill();
                        ui.number_input(&mut wh.port, 1024..=65535).w(120);
                    });
                });

            ui.field("接收路径").children(|ui| {
                ui.text_input(&mut wh.path).placeholder("/webhook");
            });

            ui.field("访问 Token")
                .description("可选；设置后需在 Header (Authorization: Bearer / X-Webhook-Token) 或 ?token= 校验")
                .children(|ui| {
                    ui.text_input(&mut wh.secret_token)
                        .password()
                        .revealable()
                        .placeholder("留空表示不校验 Token");
                });

            ui.field("文字 JSON 路径")
                .description("留空则自动读取 text / message / msg / value 或纯文本 Body")
                .children(|ui| {
                    ui.text_input(&mut wh.json_path).placeholder("例如: data.msg");
                });

            ui.field("圆点 JSON 路径")
                .description("留空则自动读取 dots / colors / statuses；支持颜色名 (green/red/yellow/blue) 或 #RRGGBB")
                .children(|ui| {
                    ui.text_input(&mut wh.dots_json_path)
                        .placeholder("例如: data.dots");
                });

            ui.field("圆点样式")
                .description("设置圆点像素直径与最多显示的圆点数量")
                .children(|ui| {
                    ui.row().w_fill().gap(10).items_center().children(|ui| {
                        ui.text("大小").text_sm().muted();
                        ui.slider(&mut wh.dot_size, 6..=12).step(1).w_fill();
                        ui.badge(format!("{} px", wh.dot_size));
                        ui.text("上限").text_sm().muted();
                        ui.slider(&mut wh.max_dots, 1..=10).step(1).w_fill();
                        ui.badge(format!("{} 个", wh.max_dots));
                    });
                });

            ui.field("文字显示模板").children(|ui| {
                ui.text_input(&mut wh.format).placeholder("{value}");
            });

            ui.field("默认显示时长")
                .description("0 秒为常驻显示；请求参数传 duration 或 ttl（如 ?duration=10）可单独覆盖")
                .children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.slider(&mut wh.default_duration_secs, 0..=120)
                            .step(5)
                            .w_fill();
                        if wh.default_duration_secs == 0 {
                            ui.badge("常驻显示").tone(Tone::Neutral);
                        } else {
                            ui.badge(format!("{} 秒", wh.default_duration_secs));
                        }
                    });
                });
        });

        ui.separator();

        let norm_path = normalize_path(&wh.path);
        let test_url = format!(
            "http://{}:{}{}",
            if wh.bind_addr.trim() == "0.0.0.0" || wh.bind_addr.trim().is_empty() {
                "127.0.0.1"
            } else {
                wh.bind_addr.trim()
            },
            wh.port,
            norm_path
        );
        let token_snapshot = wh.secret_token.trim().to_string();

        let spawn_test_push = |ui: &Ui<'_>,
                               content_type: &'static str,
                               body: &'static str| {
            let result_box = Arc::clone(&state.webhook_test_result);
            let waker = ui.waker();
            let url_clone = test_url.clone();
            let token_clone = token_snapshot.clone();
            if let Ok(mut guard) = result_box.lock() {
                *guard = "发送中...".into();
            }
            std::thread::spawn(move || {
                let res = shared_http_client().and_then(|c| {
                    let mut req = c
                        .post(&url_clone)
                        .timeout(Duration::from_secs(3))
                        .header("Content-Type", content_type)
                        .body(body);
                    if !token_clone.is_empty() {
                        req = req.header("X-Webhook-Token", token_clone);
                    }
                    req.send()
                        .map_err(|e| e.to_string())
                        .and_then(|r| {
                            if r.status().is_success() {
                                Ok("推送成功，请查看任务栏".to_string())
                            } else {
                                Err(format!("HTTP {}", r.status()))
                            }
                        })
                });
                if let Ok(mut guard) = result_box.lock() {
                    *guard = match res {
                        Ok(m) => format!("成功 -> {m}"),
                        Err(e) => format!("失败 -> {e}"),
                    };
                }
                waker.wake();
            });
        };

        ui.row().w_fill().items_center().gap(8).children(|ui| {
            if ui
                .button("测试多组 (JSON)")
                .icon(IconName::Send)
                .outline()
                .small()
                .disabled(!status.listening)
                .clicked()
            {
                spawn_test_push(
                    ui,
                    "application/json",
                    r##"[{"name":"CI","text":"CI OK","dots":["green","#F59E0B"]},{"name":"DB","text":"DB","dots":["blue"]}]"##,
                );
            }

            if ui
                .button("测试多组 (Hash)")
                .icon(IconName::Send)
                .outline()
                .small()
                .disabled(!status.listening)
                .clicked()
            {
                spawn_test_push(
                    ui,
                    "application/x-www-form-urlencoded",
                    "groups[ci][text]=CI+%E9%80%9A%E8%BF%87&groups[ci][dots]=green,yellow&groups[gpu][text]=GPU&groups[gpu][dots]=red,blue",
                );
            }

            if !status.listening {
                ui.text("请先启用上方的本地 Webhook HTTP 服务开关").text_sm().muted();
            } else if let Ok(res_text) = state.webhook_test_result.lock() {
                if res_text.starts_with("成功") {
                    ui.badge(&*res_text).success();
                } else if res_text.starts_with("失败") {
                    ui.badge(&*res_text).danger();
                } else if !res_text.is_empty() {
                    ui.text(&*res_text).text_sm().muted();
                }
            }
        });

        let token_hdr = if wh.secret_token.trim().is_empty() {
            String::new()
        } else {
            format!("-H \"X-Webhook-Token: {}\" ", wh.secret_token.trim())
        };
        let curl_examples = format!(
            "# 1) JSON 多组数组（可传全局或单组 duration 秒数）:\ncurl -X POST {test_url} {token_hdr}-H \"Content-Type: application/json\" -d '[{{\"name\":\"CI\",\"text\":\"CI OK\",\"dots\":[\"green\",\"yellow\"],\"duration\":30}},{{\"name\":\"DB\",\"dots\":[\"red\"]}}]'\n\n# 2) Hash 表单/查询多组（支持 groups[id][text]、groups[id][duration]、Ruby Hash {{:ci=>...}}、或 ?CI=green,yellow&DB=延迟|red&duration=15）:\ncurl -X POST {test_url} {token_hdr}-d 'groups[ci][text]=CI&groups[ci][dots]=green,yellow&groups[ci][duration]=10&groups[db][text]=DB&groups[db][dots]=red'\n\n# 3) 按组增量更新（?merge=1 或 ?group=ci） / 限时显示（?duration=10 / ?ttl=1m） / 清空（?clear=1）"
        );

        ui.collapsible("查看多组调用示例（支持 JSON 与 Hash 参数）").children(|ui| {
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text(&curl_examples).mono().text_sm().selectable().w_fill();
                ui.row().w_fill().children(|ui| {
                    ui.spacer();
                    if ui
                        .button("复制示例")
                        .icon(IconName::Copy)
                        .outline()
                        .small()
                        .clicked()
                    {
                        ui.copy_text(&curl_examples);
                    }
                });
            });
        });
    });
}
