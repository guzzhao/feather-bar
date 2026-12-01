use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use cpui::{App, Context, Offscreen, Theme, Ui};

use super::layout_helpers::compute_row_insertion;
use super::{render_settings, SettingsState, SettingsTab};
use crate::config::AppConfig;
use crate::plugins::webhook_server::WebhookServerStatus;

struct SettingsTestApp {
    state: SettingsState,
    live_config: AppConfig,
    force_refresh: Arc<AtomicBool>,
    webhook_status: WebhookServerStatus,
}

impl App for SettingsTestApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let _ = render_settings(
            ui,
            &mut self.state,
            &mut self.live_config,
            &self.force_refresh,
            &self.webhook_status,
        );
    }
}

#[test]
fn settings_renders_all_tabs_without_panicking() {
    let mut target = Offscreen::new(720.0, 560.0, 1.0).expect("offscreen init");
    let cfg = AppConfig::default();

    for tab in [
        SettingsTab::General,
        SettingsTab::LayoutAndDisplay,
        SettingsTab::ApiCaller,
        SettingsTab::WebhookServer,
    ] {
        for theme in [Theme::light(), Theme::dark()] {
            let mut ctx = Context::new(theme);
            let mut state = SettingsState::new(&cfg);
            state.active_tab = tab;
            state.selected_item = if theme == Theme::light() { 2 } else { 6 };
            state.draft.taskbar_offset_x += 12;
            let mut app = SettingsTestApp {
                state,
                live_config: cfg.clone(),
                force_refresh: Arc::new(AtomicBool::new(false)),
                webhook_status: WebhookServerStatus {
                    listening: true,
                    bound_addr: "127.0.0.1:17890".into(),
                    last_message: "测试消息".into(),
                    last_dots: vec![0x22C55E, 0xF59E0B, 0x3B82F6],
                    groups: vec![crate::collectors::WebhookGroup {
                        id: "ci".into(),
                        text: "测试消息".into(),
                        dots: vec![0x22C55E, 0xF59E0B, 0x3B82F6],
                    }],
                    last_error: String::new(),
                    request_count: 3,
                },
            };
            ctx.frame(&mut target, &mut app);
        }
    }
}

#[test]
fn settings_sidebar_item_is_clickable() {
    let mut target = Offscreen::new(720.0, 560.0, 1.0).expect("offscreen init");
    let cfg = AppConfig::default();
    let mut ctx = Context::new(Theme::light());
    let mut app = SettingsTestApp {
        state: SettingsState::new(&cfg),
        live_config: cfg.clone(),
        force_refresh: Arc::new(AtomicBool::new(false)),
        webhook_status: WebhookServerStatus::default(),
    };

    // 第一帧完成布局与 hits 构建
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.active_tab, SettingsTab::General);

    // 测试不同 y 坐标点击左侧边栏第2项（“布局与显示”）
    for y in [70.0_f32, 85.0, 100.0, 115.0, 130.0, 145.0] {
        ctx.input.pointer = Some((80.0, y));
        ctx.frame(&mut target, &mut app);

        ctx.input.pointer = Some((80.0, y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, &mut app);

        ctx.input.pointer = Some((80.0, y));
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(&mut target, &mut app);
        if app.state.active_tab == SettingsTab::LayoutAndDisplay {
            break;
        }
    }

    assert_eq!(
        app.state.active_tab,
        SettingsTab::LayoutAndDisplay,
        "sidebar item click should switch tab"
    );

    // 验证防抖：单帧内修改草稿不会立即更新 live_config
    let prev_lock = app.live_config.lock_position;
    app.state.draft.lock_position = !prev_lock;
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.live_config.lock_position, prev_lock);
    assert!(!app.state.pending_disk_save);

    // 关闭窗口时强制应用未到防抖截止时间的草稿
    app.state.close_requested = true;
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.live_config.lock_position, !prev_lock);
    assert!(app.state.pending_disk_save);
}

#[test]
fn config_debouncer_waits_for_quiet_period() {
    use std::time::{Duration, Instant};

    use super::ConfigDebouncer;

    let live = AppConfig::default();
    let mut draft = live.clone();
    let mut debouncer = ConfigDebouncer::default();
    let start = Instant::now();
    draft.lock_position = true;

    let (apply, wake) = debouncer.update(&draft, &live, start, false);
    assert!(!apply);
    assert!(wake.is_some());

    // 截止前不应用，也不会重复安排唤醒
    let (apply, wake) = debouncer.update(
        &draft,
        &live,
        start + Duration::from_millis(200),
        false,
    );
    assert!(!apply);
    assert!(wake.is_none());

    // 继续输入会重新计时
    draft.mouse_through = true;
    let (apply, _) = debouncer.update(
        &draft,
        &live,
        start + Duration::from_millis(300),
        false,
    );
    assert!(!apply);

    // 旧定时器到点后，按新截止时间再安排一次唤醒
    let (apply, wake) = debouncer.update(
        &draft,
        &live,
        start + Duration::from_millis(450),
        false,
    );
    assert!(!apply);
    assert!(wake.is_some());

    // 新截止时间之后应用
    let (apply, _) = debouncer.update(
        &draft,
        &live,
        start + Duration::from_millis(750),
        false,
    );
    assert!(apply);
}

#[test]
fn compute_row_insertion_positions() {
    use cpui_render::Rect;
    let row_rect = Rect::new(10.0, 100.0, 300.0, 28.0);
    // [A(0): 10..70, B(1): 78..158, C(3): 166..226]
    let chips = vec![
        (0usize, Rect::new(10.0, 100.0, 60.0, 28.0)),
        (1usize, Rect::new(78.0, 100.0, 80.0, 28.0)),
        (3usize, Rect::new(166.0, 100.0, 60.0, 28.0)),
    ];

    // 拖动 A(0) 到 B(1) 右侧、C(3) 左侧（x = 140 >= B中点118，且 < C中点196）
    let (ins, bx, _, _) = compute_row_insertion(&chips, 0, 140.0, row_rect, 5);
    assert_eq!(ins, 2); // remove(0) 后原 idx=3 变成 idx=2，插入到 C 之前
    assert!((bx - 162.0).abs() < 0.1);

    // 拖动 C(3) 到最左（x = 20 < A中点40）
    let (ins, bx, _, _) = compute_row_insertion(&chips, 3, 20.0, row_rect, 5);
    assert_eq!(ins, 0);
    assert!((bx - 12.0).abs() < 0.1);

    // 拖动 A(0) 到 C(3) 最右（x = 210 >= C中点196）
    let (ins, _, _, _) = compute_row_insertion(&chips, 0, 210.0, row_rect, 5);
    assert_eq!(ins, 3); // remove(0) 后插到 C 之后
}
