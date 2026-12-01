#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod collectors;
mod config;
mod effects;
mod launch;
mod limits;
mod platform_win;
mod plugins;
mod ui;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cpui::{App, Options, Ui, Window};

use crate::collectors::{duration_display_key, CollectFlags, MetricsSnapshot, SystemCollector};
use crate::config::AppConfig;
use crate::effects::EffectsSnapshot;
use crate::platform_win::{
    ContextMenuCmd, PlatformActions, TaskbarBarController, TrayController,
};
use crate::plugins::{spawn_plugin_scheduler, PluginSchedulerWake};
use crate::plugins::webhook_server::WebhookServerController;
use crate::ui::bar::BarRenderer;
use crate::ui::settings::{render_settings, SettingsState, SETTINGS_TITLE};

const SETTINGS_WIDTH: f32 = 720.0;
const SETTINGS_HEIGHT: f32 = 560.0;

struct FeatherBarApp {
    config: Arc<Mutex<AppConfig>>,
    cached_cfg: AppConfig,
    effects_snapshot: EffectsSnapshot,
    settings_state: SettingsState,
    snapshot: Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: Arc<AtomicU64>,
    cfg_version: u64,
    last_rendered_cfg_ver: u64,
    last_rendered_snap_ver: u64,
    force_plugin_refresh: Arc<AtomicBool>,
    plugin_wake: PluginSchedulerWake,
    sampler_wake: Arc<(Mutex<u64>, Condvar)>,
    webhook_server: Option<WebhookServerController>,
    platform_actions: Arc<PlatformActions>,
    taskbar_bar: Option<Arc<TaskbarBarController>>,
    tray: Option<TrayController>,
    workers_started: bool,
    host_hidden: bool,
    settings_needs_front: bool,
    last_config_error: Option<String>,
    bar_renderer: BarRenderer,
}

impl FeatherBarApp {
    fn new(config: AppConfig, open_settings_on_start: bool) -> Self {
        let settings_state = SettingsState::new(&config);
        let effects_snapshot = EffectsSnapshot::from_cfg(&config);
        let platform_actions = Arc::new(PlatformActions::default());
        platform_actions
            .auto_start
            .store(config.auto_start, Ordering::Relaxed);
        platform_actions
            .open_settings
            .store(open_settings_on_start, Ordering::Relaxed);
        Self {
            cached_cfg: config.clone(),
            effects_snapshot,
            config: Arc::new(Mutex::new(config)),
            settings_state,
            snapshot: Arc::new(Mutex::new(MetricsSnapshot::default())),
            snapshot_version: Arc::new(AtomicU64::new(1)),
            cfg_version: 1,
            last_rendered_cfg_ver: 0,
            last_rendered_snap_ver: 0,
            force_plugin_refresh: Arc::new(AtomicBool::new(false)),
            plugin_wake: PluginSchedulerWake::default(),
            sampler_wake: Arc::new((Mutex::new(0), Condvar::new())),
            webhook_server: None,
            platform_actions,
            taskbar_bar: None,
            tray: None,
            workers_started: false,
            host_hidden: false,
            settings_needs_front: false,
            last_config_error: None,
            bar_renderer: BarRenderer::default(),
        }
    }

    /// 将 `cached_cfg` 同步到共享配置并落盘；失败仅记录一次，避免逐帧重试。
    fn persist_cached_config(&mut self) {
        let result = match self.config.lock() {
            Ok(mut guard) => {
                *guard = self.cached_cfg.clone();
                guard.save()
            }
            Err(_) => Err("配置锁不可用".to_string()),
        };
        match result {
            Ok(()) => self.last_config_error = None,
            Err(e) => {
                self.last_config_error = Some(e.clone());
                self.settings_state.status_msg = format!("保存失败: {e}");
            }
        }
    }

    fn notify_sampler(&self) {
        let (lock, cvar) = &*self.sampler_wake;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cvar.notify_all();
        }
    }

    fn ensure_workers(&mut self, ui: &Ui<'_>) {
        if self.workers_started {
            return;
        }
        self.workers_started = true;
        let waker = ui.waker();
        platform_win::spawn_open_settings_listener(
            Arc::clone(&self.platform_actions),
            waker.clone(),
        );

        // 0. 纯 Win32 WS_CHILD 任务栏监控条（挂载到 Shell_TrayWnd 左侧空白区域）
        let taskbar_bar = Arc::new(TaskbarBarController::spawn(
            &self.cached_cfg,
            Arc::clone(&self.platform_actions),
            waker.clone(),
        ));
        self.taskbar_bar = Some(Arc::clone(&taskbar_bar));

        // 系统托盘（支持显隐切换、黑白图标切换与取消鼠标穿透）
        self.tray = Some(TrayController::spawn(
            self.cached_cfg.show_tray_icon,
            self.cached_cfg.app_icon_theme,
            Arc::clone(&self.platform_actions),
            waker.clone(),
        ));

        // 1. 后台系统指标采集线程
        let snapshot = Arc::clone(&self.snapshot);
        let snapshot_version = Arc::clone(&self.snapshot_version);
        let config = Arc::clone(&self.config);
        let sampler_wake = Arc::clone(&self.sampler_wake);
        let sampler_waker = waker.clone();

        std::thread::spawn(move || {
            #[derive(Clone, Copy, PartialEq, Eq)]
            struct SampleDisplayKey {
                flags: CollectFlags,
                cpu_hundredths: i32,
                mem_hundredths: i32,
                upload_bps: u64,
                download_bps: u64,
                disk_bps: u64,
                uptime_key: u64,
                idle_key: u64,
            }

            let mut collector = SystemCollector::new();
            let mut last_tick = Instant::now();
            let mut seen_seq = 0u64;
            let mut prev_display: Option<SampleDisplayKey> = None;

            loop {
                let (enable_sampling, interval_ms, flags) = config
                    .lock()
                    .map(|c| {
                        (
                            c.enable_sampling,
                            c.refresh_interval_ms.max(500),
                            c.collect_flags(),
                        )
                    })
                    .unwrap_or((
                        true,
                        1000,
                        CollectFlags {
                            cpu: true,
                            memory: true,
                            network: true,
                            ..Default::default()
                        },
                    ));

                let (lock, cvar) = &*sampler_wake;
                let mut seq = lock.lock().unwrap_or_else(|e| e.into_inner());
                if *seq == seen_seq {
                    if !enable_sampling {
                        while *seq == seen_seq {
                            seq = cvar.wait(seq).unwrap_or_else(|e| e.into_inner());
                        }
                        seen_seq = *seq;
                        last_tick = Instant::now();
                        continue;
                    }
                    let (guard, _) = cvar
                        .wait_timeout(seq, Duration::from_millis(interval_ms))
                        .unwrap_or_else(|e| e.into_inner());
                    seq = guard;
                }
                seen_seq = *seq;
                drop(seq);

                if !enable_sampling {
                    continue;
                }

                let now = Instant::now();
                let elapsed = now.duration_since(last_tick).as_secs_f64();
                last_tick = now;

                let mut display_changed = false;
                if let Ok(mut guard) = snapshot.lock() {
                    collector.sample(&mut guard, elapsed, flags);
                    let cur_display = SampleDisplayKey {
                        flags,
                        cpu_hundredths: (guard.cpu_percent * 100.0).round() as i32,
                        mem_hundredths: (guard.mem_percent * 100.0).round() as i32,
                        upload_bps: guard.upload_bps,
                        download_bps: guard.download_bps,
                        disk_bps: guard.disk_bps,
                        uptime_key: if flags.uptime {
                            duration_display_key(guard.uptime_secs, false)
                        } else {
                            0
                        },
                        idle_key: if flags.idle {
                            duration_display_key(guard.idle_secs, true)
                        } else {
                            0
                        },
                    };
                    if prev_display != Some(cur_display) {
                        prev_display = Some(cur_display);
                        display_changed = true;
                    }
                }
                if display_changed {
                    snapshot_version.fetch_add(1, Ordering::Relaxed);
                    sampler_waker.wake();
                }
            }
        });

        // 2. 后台 HTTP API 定时调用调度线程
        spawn_plugin_scheduler(
            Arc::clone(&self.config),
            Arc::clone(&self.snapshot),
            Arc::clone(&self.snapshot_version),
            Arc::clone(&self.force_plugin_refresh),
            self.plugin_wake.clone(),
            waker.clone(),
        );

        // 3. 本地 Webhook HTTP 接收服务（未启用时不创建后台线程）
        self.webhook_server = Some(WebhookServerController::spawn(
            Arc::clone(&self.config),
            Arc::clone(&self.snapshot),
            Arc::clone(&self.snapshot_version),
            waker,
        ));
    }

    fn sync_config_effects(&mut self) {
        self.platform_actions
            .auto_start
            .store(self.cached_cfg.auto_start, Ordering::Relaxed);
        let new_effects = EffectsSnapshot::from_cfg(&self.cached_cfg);
        if let Some(bar) = &self.taskbar_bar {
            bar.sync_config(&self.cached_cfg);
        }
        if new_effects.show_tray_icon != self.effects_snapshot.show_tray_icon {
            if let Some(tray) = &self.tray {
                tray.set_visible(new_effects.show_tray_icon);
            }
        }
        if new_effects.app_icon_theme != self.effects_snapshot.app_icon_theme {
            if let Some(tray) = &self.tray {
                tray.set_icon_theme(new_effects.app_icon_theme);
            }
            platform_win::refresh_app_window_icons(SETTINGS_TITLE, new_effects.app_icon_theme);
        }
        if new_effects.auto_start != self.effects_snapshot.auto_start {
            platform_win::set_auto_start(new_effects.auto_start);
        }
        if new_effects.webhook_server != self.effects_snapshot.webhook_server
            && new_effects.webhook_server.port >= 1024
            && !new_effects.webhook_server.bind_addr.trim().is_empty()
        {
            if let Some(ws) = &self.webhook_server {
                ws.reload();
            }
        }
        if new_effects.plugins != self.effects_snapshot.plugins {
            self.plugin_wake.notify();
        }
        if new_effects.enable_sampling != self.effects_snapshot.enable_sampling
            || new_effects.refresh_interval_ms != self.effects_snapshot.refresh_interval_ms
            || new_effects.collect_flags != self.effects_snapshot.collect_flags
        {
            self.notify_sampler();
        }
        self.effects_snapshot = new_effects;
    }

    fn open_settings_window(&mut self, ui: &mut Ui<'_>) {
        platform_win::cancel_deferred_memory_trim();
        // 仅在窗口已显示时直接置顶，避免在 cpui 首帧 set_visible(true) 前提前 ShowWindow
        let already_open = platform_win::is_window_open_and_visible(SETTINGS_TITLE);
        if already_open {
            platform_win::bring_window_to_front(SETTINGS_TITLE);
        } else {
            platform_win::reset_saved_window_rect();
            self.settings_state = SettingsState::new(&self.cached_cfg);
            if let Some(err) = self.last_config_error.clone() {
                self.settings_state.status_msg = format!("上次保存失败: {err}");
            }
        }
        self.settings_needs_front = true;
        let mut opts = Options::new(SETTINGS_TITLE)
            .size(SETTINGS_WIDTH, SETTINGS_HEIGHT)
            .min_size(620, 480)
            .resizable(true);
        if let Some(icon) = platform_win::app_icon_bitmap(self.cached_cfg.app_icon_theme) {
            opts = opts.icon(icon);
        }
        ui.open_window(Window::named("settings"), opts);
    }

    fn apply_context_menu_cmd(&mut self, cmd: ContextMenuCmd, ui: &mut Ui<'_>) {
        match cmd {
            ContextMenuCmd::OpenSettings => {
                self.open_settings_window(ui);
            }
            ContextMenuCmd::ToggleLock => {
                self.cached_cfg.lock_position = !self.cached_cfg.lock_position;
                self.settings_state.draft.lock_position = self.cached_cfg.lock_position;
                self.persist_cached_config();
                self.cfg_version += 1;
                if let Some(bar) = &self.taskbar_bar {
                    bar.sync_config(&self.cached_cfg);
                }
            }
            ContextMenuCmd::EnableMouseThrough => {
                self.cached_cfg.mouse_through = true;
                self.settings_state.draft.mouse_through = true;
                self.persist_cached_config();
                self.cfg_version += 1;
                if let Some(bar) = &self.taskbar_bar {
                    bar.sync_config(&self.cached_cfg);
                }
            }
            ContextMenuCmd::Quit => {
                ui.quit();
            }
        }
    }

    fn process_platform_actions(&mut self, ui: &mut Ui<'_>) {
        if self
            .platform_actions
            .disable_mouse_through
            .swap(false, Ordering::Relaxed)
        {
            self.cached_cfg.mouse_through = false;
            self.settings_state.draft.mouse_through = false;
            self.persist_cached_config();
            self.cfg_version += 1;
            if let Some(bar) = &self.taskbar_bar {
                bar.sync_config(&self.cached_cfg);
            }
        }

        if self
            .platform_actions
            .toggle_auto_start
            .swap(false, Ordering::Relaxed)
        {
            self.cached_cfg.auto_start = !self.cached_cfg.auto_start;
            self.settings_state.draft.auto_start = self.cached_cfg.auto_start;
            self.persist_cached_config();
            self.sync_config_effects();
        }

        if let Some(new_offset_x) = self
            .platform_actions
            .new_taskbar_offset_x
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            self.cached_cfg.taskbar_offset_x = new_offset_x;
            self.settings_state.draft.taskbar_offset_x = new_offset_x;
            self.persist_cached_config();
            self.cfg_version += 1;
        }

        if self
            .platform_actions
            .open_settings
            .swap(false, Ordering::Relaxed)
        {
            self.open_settings_window(ui);
        }

        if let Some(cmd) = self
            .platform_actions
            .pending_menu_cmd
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            self.apply_context_menu_cmd(cmd, ui);
        }

        if self.platform_actions.quit_app.swap(false, Ordering::Relaxed) {
            ui.quit();
        }
    }

    fn render_taskbar_bar(&mut self) {
        if let Ok(snap) = self.snapshot.lock() {
            self.bar_renderer.render(
                self.taskbar_bar.as_deref(),
                &self.cached_cfg,
                &snap,
                self.cfg_version,
            );
        }
        self.last_rendered_cfg_ver = self.cfg_version;
        self.last_rendered_snap_ver = self.snapshot_version.load(Ordering::Relaxed);
    }
}

impl App for FeatherBarApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.ensure_workers(ui);
        self.process_platform_actions(ui);

        if ui.window() == Window::named("settings") {
            let style_ready = platform_win::apply_settings_window_style(
                SETTINGS_TITLE,
                self.cached_cfg.app_icon_theme,
            );
            if !style_ready {
                ui.request_repaint();
            } else if self.settings_needs_front {
                if platform_win::bring_window_to_front(SETTINGS_TITLE) {
                    self.settings_needs_front = false;
                } else {
                    ui.request_repaint();
                }
            }

            let webhook_status = self
                .webhook_server
                .as_ref()
                .map(|ws| ws.snapshot_status())
                .unwrap_or_default();

            let changed = render_settings(
                ui,
                &mut self.settings_state,
                &mut self.cached_cfg,
                &self.force_plugin_refresh,
                &webhook_status,
            );

            if self.force_plugin_refresh.load(Ordering::Relaxed) {
                self.plugin_wake.notify();
            }

            if changed {
                if let Ok(mut guard) = self.config.lock() {
                    *guard = self.cached_cfg.clone();
                }
                self.cfg_version += 1;
                self.sync_config_effects();
                self.render_taskbar_bar();
                ui.waker().wake();
            }

            if self.settings_state.webhook_clear_requested {
                self.settings_state.webhook_clear_requested = false;
                if let Some(ws) = &self.webhook_server {
                    ws.clear();
                }
                self.render_taskbar_bar();
            }

            if self.settings_state.pending_disk_save
                && (!ui.input().down || self.settings_state.close_requested)
            {
                match self.cached_cfg.save() {
                    Ok(()) => {
                        self.settings_state.pending_disk_save = false;
                        self.last_config_error = None;
                        self.settings_state.status_msg = "已自动保存".into();
                    }
                    Err(e) => {
                        // 不再逐帧重试；保留错误，下一次修改或关闭窗口时再尝试。
                        self.settings_state.pending_disk_save = false;
                        self.last_config_error = Some(e.clone());
                        self.settings_state.status_msg = format!("保存失败: {e}");
                    }
                }
            }
            if self.settings_state.close_requested {
                self.settings_state.release_transient_buffers();
                platform_win::schedule_memory_trim(SETTINGS_TITLE);
            }
            return;
        }

        // 隐藏的 cpui 主宿主窗口：仅用于驱动事件循环与渲染任务栏子窗口
        if !self.host_hidden {
            if platform_win::hide_host_main_window("FeatherBar", self.cached_cfg.app_icon_theme) {
                self.host_hidden = true;
            } else {
                ui.request_repaint();
            }
        }

        let cur_snap_ver = self.snapshot_version.load(Ordering::Relaxed);
        if self.cfg_version != self.last_rendered_cfg_ver
            || cur_snap_ver != self.last_rendered_snap_ver
        {
            self.render_taskbar_bar();
        }
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window == Window::named("settings") {
            // 关闭前强制应用仍在防抖窗口内的草稿，避免输入丢失。
            if self.settings_state.draft != self.cached_cfg {
                self.cached_cfg = self.settings_state.draft.clone();
                // 关闭时强制应用草稿，必须同步共享配置，后台线程/Webhook 才能读到新值。
                if let Ok(mut guard) = self.config.lock() {
                    *guard = self.cached_cfg.clone();
                }
                self.cfg_version += 1;
                self.sync_config_effects();
                self.render_taskbar_bar();
                self.settings_state.pending_disk_save = true;
            }
            self.settings_needs_front = false;
            platform_win::reset_saved_window_rect();
            if self.settings_state.pending_disk_save || self.last_config_error.is_some() {
                match self.cached_cfg.save() {
                    Ok(()) => self.last_config_error = None,
                    Err(e) => self.last_config_error = Some(e),
                }
                self.settings_state.pending_disk_save = false;
            }
            self.settings_state.release_transient_buffers();
            platform_win::schedule_memory_trim(SETTINGS_TITLE);
        }
        true
    }
}

fn main() {
    let Some(launch) = launch::prepare() else {
        return;
    };
    let mut options = Options::new("FeatherBar")
        .size(16, 16)
        .position(0.0, 0.0)
        .resizable(false);
    if let Some(icon) = platform_win::app_icon_bitmap(launch.config.app_icon_theme) {
        options = options.icon(icon);
    }
    let _ = cpui::run(
        options,
        FeatherBarApp::new(launch.config, launch.open_settings),
    );
}

#[cfg(test)]
mod tests {
    use crate::config::AppIconTheme;

    #[test]
    fn app_icon_decodes_valid_bitmap() {
        for theme in [AppIconTheme::Auto, AppIconTheme::Black, AppIconTheme::White] {
            assert!(crate::platform_win::app_icon_bitmap(theme).is_some());
        }
    }
}
