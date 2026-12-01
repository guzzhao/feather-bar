mod api_tab;
mod general_tab;
mod layout_helpers;
mod layout_preview;
mod layout_tab;
#[cfg(test)]
mod tests;
mod webhook_tab;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::{CursorIcon, IconName, Place, Style, Ui};

use crate::config::AppConfig;
use crate::platform_win::{
    is_window_maximized, minimize_window, reset_saved_window_rect, start_window_drag,
    start_window_resize, toggle_maximize_window, ResizeEdge,
};
use crate::plugins::webhook_server::WebhookServerStatus;

pub const SETTINGS_TITLE: &str = "FeatherBar 设置";

/// 输入/调整停止多久后才把草稿应用到任务栏并保存。
const CONFIG_DEBOUNCE: Duration = Duration::from_millis(400);

#[derive(Default)]
struct ConfigDebouncer {
    pending_draft: Option<AppConfig>,
    deadline: Option<Instant>,
    /// 已安排的后台唤醒时间，避免每次输入都重复创建线程。
    scheduled_for: Option<Instant>,
}

impl ConfigDebouncer {
    fn reset(&mut self) {
        self.pending_draft = None;
        self.deadline = None;
        self.scheduled_for = None;
    }

    /// 返回（是否立即应用，需在多少毫秒后唤醒一次 UI）。
    fn update(
        &mut self,
        draft: &AppConfig,
        live: &AppConfig,
        now: Instant,
        force: bool,
    ) -> (bool, Option<Duration>) {
        if draft == live {
            self.reset();
            return (false, None);
        }

        // 草稿有新的变化时，重新开始计时。
        if self.pending_draft.as_ref() != Some(draft) {
            self.pending_draft = Some(draft.clone());
            self.deadline = Some(now + CONFIG_DEBOUNCE);
        }

        let deadline = self.deadline.unwrap_or(now);
        if force || now >= deadline {
            self.reset();
            return (true, None);
        }

        if self.scheduled_for.is_none_or(|scheduled| now >= scheduled) {
            self.scheduled_for = Some(deadline);
            return (false, Some(deadline.saturating_duration_since(now)));
        }

        (false, None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    LayoutAndDisplay,
    ApiCaller,
    WebhookServer,
}

impl SettingsTab {
    fn title(self) -> &'static str {
        match self {
            SettingsTab::General => "常规与外观",
            SettingsTab::LayoutAndDisplay => "布局与显示",
            SettingsTab::ApiCaller => "API 调用",
            SettingsTab::WebhookServer => "Webhook 服务",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::General => "任务栏停靠方式、文字外观与系统集成",
            SettingsTab::LayoutAndDisplay => {
                "拖拽调整监控组件顺序、开关网速拆分、配置告警阈值与刷新频率"
            }
            SettingsTab::ApiCaller => "定时主动调用外部 HTTP API，提取 JSON 数据显示到任务栏",
            SettingsTab::WebhookServer => {
                "在本地运行轻量 HTTP 接收服务，供外部脚本或工具实时推送消息"
            }
        }
    }
}

pub struct SettingsState {
    pub active_tab: SettingsTab,
    pub draft: AppConfig,
    pub selected_item: usize,
    pub dragging_item: Option<usize>,
    pub drag_origin: Option<(f32, f32)>,
    pub drag_grab_offset: (f32, f32),
    pub drag_active: bool,
    pub selected_plugin: usize,
    pub plugin_test_result: Arc<Mutex<String>>,
    pub webhook_test_result: Arc<Mutex<String>>,
    pub status_msg: String,
    pub preview_dark_bg: bool,
    pub pending_disk_save: bool,
    pub webhook_clear_requested: bool,
    pub close_requested: bool,
    debouncer: ConfigDebouncer,
}

impl SettingsState {
    pub fn new(config: &AppConfig) -> Self {
        let mut draft = config.clone();
        draft.normalize();
        Self {
            active_tab: SettingsTab::General,
            draft,
            selected_item: 0,
            dragging_item: None,
            drag_origin: None,
            drag_grab_offset: (0.0, 0.0),
            drag_active: false,
            selected_plugin: 0,
            plugin_test_result: Arc::new(Mutex::new(String::new())),
            webhook_test_result: Arc::new(Mutex::new(String::new())),
            status_msg: "修改停止后自动应用并保存".into(),
            preview_dark_bg: is_light_hex(config.parsed_text_color()),
            pending_disk_save: false,
            webhook_clear_requested: false,
            close_requested: false,
            debouncer: ConfigDebouncer::default(),
        }
    }

    pub fn release_transient_buffers(&mut self) {
        self.close_requested = false;
        self.debouncer.reset();
        self.dragging_item = None;
        self.drag_origin = None;
        self.drag_active = false;
        if let Ok(mut guard) = self.plugin_test_result.lock() {
            *guard = String::new();
        }
        if let Ok(mut guard) = self.webhook_test_result.lock() {
            *guard = String::new();
        }
        general_tab::clear_system_fonts_cache();
    }
}

fn is_light_hex(hex: u32) -> bool {
    let r = ((hex >> 16) & 0xFF) as f32;
    let g = ((hex >> 8) & 0xFF) as f32;
    let b = (hex & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) > 150.0
}

pub(super) fn section_header(ui: &mut Ui<'_>, icon: IconName, title: &str) {
    let t = ui.theme();
    ui.row().w_fill().items_center().gap(6).children(|ui| {
        ui.icon(icon).size(15).text_color(t.accent);
        ui.text(title).font_semibold();
    });
}

pub fn render_settings(
    ui: &mut Ui<'_>,
    state: &mut SettingsState,
    live_config: &mut AppConfig,
    force_plugin_refresh: &Arc<AtomicBool>,
    webhook_status: &WebhookServerStatus,
) -> bool {
    let mut changed = false;
    let t = ui.theme();

    ui.column()
        .fill()
        .bg(t.background)
        .border(1, t.border)
        .children(|ui| {
            render_title_bar(ui, state);
            ui.separator();
            render_body(ui, state, force_plugin_refresh, webhook_status);
        });

    render_resize_handles(ui);

    let (apply, wake_after) =
        state
            .debouncer
            .update(&state.draft, live_config, Instant::now(), state.close_requested);
    if let Some(delay) = wake_after {
        let waker = ui.waker();
        std::thread::spawn(move || {
            std::thread::sleep(delay + Duration::from_millis(5));
            waker.wake();
        });
    }
    if apply {
        *live_config = state.draft.clone();
        state.pending_disk_save = true;
        changed = true;
    }

    changed
}

fn render_title_bar(ui: &mut Ui<'_>, state: &mut SettingsState) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .h(40)
        .bg(t.surface)
        .items_center()
        .pr(8)
        .gap(4)
        .children(|ui| {
            let (_, drag_resp) = ui
                .row()
                .fill()
                .pl(14)
                .pr(8)
                .items_center()
                .gap(8)
                .children_with_response(|ui| {
                    ui.row()
                        .size(22, 22)
                        .center()
                        .rounded_sm()
                        .bg(t.accent)
                        .children(|ui| {
                            ui.icon(IconName::Settings)
                                .size(13)
                                .text_color(t.accent_foreground);
                        });
                    ui.text(SETTINGS_TITLE).font_bold();
                    ui.text("•").muted();
                    ui.text(state.active_tab.title()).text_sm().muted();
                    ui.spacer();
                });

            if drag_resp.double_clicked() {
                toggle_maximize_window(SETTINGS_TITLE);
            } else if drag_resp.pressed() && ui.input().down && !is_window_maximized() {
                start_window_drag(SETTINGS_TITLE);
            }

            let maximized = is_window_maximized();
            if ui
                .button("最小化")
                .icon(IconName::Minus)
                .ghost()
                .small()
                .icon_only()
                .tooltip("最小化窗口")
                .clicked()
            {
                minimize_window(SETTINGS_TITLE);
            }
            if ui
                .button(if maximized { "还原" } else { "最大化" })
                .icon(if maximized {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                })
                .ghost()
                .small()
                .icon_only()
                .tooltip(if maximized { "还原窗口" } else { "最大化窗口" })
                .clicked()
            {
                toggle_maximize_window(SETTINGS_TITLE);
            }
            if ui
                .button("关闭")
                .icon(IconName::Close)
                .ghost()
                .small()
                .icon_only()
                .tooltip("关闭设置")
                .clicked()
            {
                reset_saved_window_rect();
                state.close_requested = true;
                ui.close_window();
            }
        });
}

fn render_body(
    ui: &mut Ui<'_>,
    state: &mut SettingsState,
    force_plugin_refresh: &Arc<AtomicBool>,
    webhook_status: &WebhookServerStatus,
) {
    let t = ui.theme();
    ui.row().fill().children(|ui| {
        ui.column()
            .w(168)
            .h_fill()
            .bg(t.muted)
            .p(10)
            .gap(4)
            .children(|ui| {
                ui.sidebar_label("基础设置");
                ui.sidebar_item(&mut state.active_tab, SettingsTab::General, "常规与外观")
                    .icon(IconName::Palette);
                ui.sidebar_item(
                    &mut state.active_tab,
                    SettingsTab::LayoutAndDisplay,
                    "布局与显示",
                )
                .icon(IconName::Layers);

                ui.sidebar_label("扩展与服务");
                ui.sidebar_item(&mut state.active_tab, SettingsTab::ApiCaller, "API 调用")
                    .icon(IconName::Globe)
                    .badge(state.draft.plugins.len());
                ui.sidebar_item(
                    &mut state.active_tab,
                    SettingsTab::WebhookServer,
                    "Webhook 服务",
                )
                .icon(IconName::Server)
                .badge(if webhook_status.listening { "开" } else { "关" });

                ui.spacer();

                ui.column()
                    .w_fill()
                    .p(8)
                    .gap(2)
                    .bg(t.surface)
                    .bordered()
                    .rounded_md()
                    .children(|ui| {
                        ui.text("FeatherBar v0.1").text_sm().font_semibold();
                        ui.text("纯 CPU 渲染 · 低开销").text_sm().muted();
                    });
            });

        ui.container(Style::default().w(1).h_fill().bg(t.border));

        ui.column().fill().children(|ui| {
            ui.column()
                .w_fill()
                .px(18)
                .py(12)
                .gap(2)
                .bg(t.surface)
                .children(|ui| {
                    ui.heading(state.active_tab.title());
                    ui.text(state.active_tab.subtitle()).text_sm().muted();
                });

            ui.separator();

            ui.scroll().fill().p(16).gap(12).children(|ui| {
                match state.active_tab {
                    SettingsTab::General => general_tab::render_general_tab(ui, &mut state.draft),
                    SettingsTab::LayoutAndDisplay => {
                        layout_tab::render_layout_and_display_tab(ui, state)
                    }
                    SettingsTab::ApiCaller => {
                        api_tab::render_api_caller_tab(ui, state, force_plugin_refresh)
                    }
                    SettingsTab::WebhookServer => {
                        webhook_tab::render_webhook_server_tab(ui, state, webhook_status)
                    }
                }
            });

            ui.separator();

            ui.row()
                .w_fill()
                .px(16)
                .py(10)
                .gap(8)
                .bg(t.surface)
                .items_center()
                .children(|ui| {
                    let is_err = state.status_msg.contains("失败");
                    if is_err {
                        ui.badge(&state.status_msg).danger();
                    } else {
                        ui.row().gap(6).items_center().children(|ui| {
                            ui.icon(IconName::Success).size(14).text_color(t.success);
                            ui.text(&state.status_msg).text_sm().muted();
                        });
                    }

                    ui.spacer();

                    if ui.button("重置默认").outline().small().clicked() {
                        state.draft = AppConfig::default();
                        state.selected_item = 0;
                        state.selected_plugin = 0;
                        state.status_msg = "已恢复默认并自动保存".into();
                    }
                });
        });
    });
}

fn render_resize_handles(ui: &mut Ui<'_>) {
    if is_window_maximized() {
        return;
    }
    let (win_w, win_h) = ui.window_size();
    let (_, right_edge) = ui
        .overlay(Place::At((win_w - 6.0).max(0.0), 40.0))
        .w(6.0)
        .h((win_h - 54.0).max(20.0))
        .children_with_response(|_| {});
    if right_edge.hovered() {
        ui.set_cursor(CursorIcon::ResizeHorizontal);
    }
    if right_edge.pressed() && ui.input().down {
        start_window_resize(SETTINGS_TITLE, ResizeEdge::Right);
    }

    let (_, bottom_edge) = ui
        .overlay(Place::At(0.0, (win_h - 6.0).max(0.0)))
        .w((win_w - 14.0).max(20.0))
        .h(6.0)
        .children_with_response(|_| {});
    if bottom_edge.hovered() {
        ui.set_cursor(CursorIcon::ResizeVertical);
    }
    if bottom_edge.pressed() && ui.input().down {
        start_window_resize(SETTINGS_TITLE, ResizeEdge::Bottom);
    }

    let (_, corner_edge) = ui
        .overlay(Place::At((win_w - 14.0).max(0.0), (win_h - 14.0).max(0.0)))
        .size(14, 14)
        .center()
        .children_with_response(|ui| {
            ui.text("◢").text_sm().muted();
        });
    if corner_edge.hovered() {
        ui.set_cursor(CursorIcon::ResizeHorizontal);
    }
    if corner_edge.pressed() && ui.input().down {
        start_window_resize(SETTINGS_TITLE, ResizeEdge::BottomRight);
    }
}
