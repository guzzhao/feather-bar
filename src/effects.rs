use crate::collectors::CollectFlags;
use crate::config::{AppConfig, AppIconTheme, WebhookPluginConfig, WebhookServerConfig};

/// 只在设置变化时重新应用的一次性副作用快照。
#[derive(Clone, PartialEq, Eq)]
pub struct EffectsSnapshot {
    pub show_tray_icon: bool,
    pub app_icon_theme: AppIconTheme,
    pub auto_start: bool,
    pub webhook_server: WebhookServerConfig,
    pub plugins: Vec<WebhookPluginConfig>,
    pub enable_sampling: bool,
    pub refresh_interval_ms: u64,
    pub collect_flags: CollectFlags,
}

impl EffectsSnapshot {
    pub fn from_cfg(cfg: &AppConfig) -> Self {
        Self {
            show_tray_icon: cfg.show_tray_icon,
            app_icon_theme: cfg.app_icon_theme,
            auto_start: cfg.auto_start,
            webhook_server: cfg.webhook_server.clone(),
            plugins: cfg.plugins.clone(),
            enable_sampling: cfg.enable_sampling,
            refresh_interval_ms: cfg.refresh_interval_ms,
            collect_flags: cfg.collect_flags(),
        }
    }
}
