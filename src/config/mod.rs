mod defaults;
mod normalize;
mod types;

use defaults::{
    default_font_family, is_1000_u64, is_100_u8, is_10_f32, is_12_f32, is_150_f32, is_20_f32,
    is_20_i32, is_50_f32, is_5_f32, is_75_u8, is_90_u8, is_default, is_default_bar_items,
    is_default_font_family, is_default_label_color, is_default_plugins, is_default_text_color,
    is_rate_g, is_rate_k, is_rate_m, is_true,
};
pub use types::{
    AppIconTheme, BarIconKind, BarItemConfig, BarItemKind, LayoutMode, ValueFilter, ValueReplacement,
    WebhookPluginConfig, WebhookServerConfig,
};

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    // 1. 常规与外观
    #[serde(skip_serializing_if = "is_default")]
    pub layout_mode: LayoutMode,
    #[serde(skip_serializing_if = "is_default")]
    pub lock_position: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub mouse_through: bool,
    #[serde(skip_serializing_if = "is_true")]
    pub show_tray_icon: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub app_icon_theme: AppIconTheme,
    #[serde(skip_serializing_if = "is_default")]
    pub auto_start: bool,
    /// 任务栏字体（空字符串表示系统默认等宽，其余为系统字体族名）
    #[serde(
        default = "default_font_family",
        skip_serializing_if = "is_default_font_family"
    )]
    pub font_family: String,
    /// 任务栏文字大小（逻辑像素，9.0..=18.0）
    #[serde(skip_serializing_if = "is_12_f32")]
    pub font_size: f32,
    /// 标签与图标颜色 (Hex，如 "CPU "、"MEM "、"↑" 等前缀/标签)
    #[serde(skip_serializing_if = "is_default_label_color")]
    pub label_color: String,
    /// 内容数值颜色 (Hex，如 "23.5%"、"3.4M" 等正文数值)
    #[serde(skip_serializing_if = "is_default_text_color")]
    pub text_color: String,
    #[serde(skip_serializing_if = "is_100_u8")]
    pub text_opacity: u8, // 30..=100 (%)
    /// 任务栏模式下的水平偏移（像素，相对任务栏左边缘）
    #[serde(skip_serializing_if = "is_20_i32")]
    pub taskbar_offset_x: i32,

    // 2. 显示项、内部布局与告警阈值
    #[serde(skip_serializing_if = "is_default_bar_items")]
    pub bar_items: Vec<BarItemConfig>,
    #[serde(skip_serializing_if = "is_rate_k")]
    pub rate_unit_k: String,
    #[serde(skip_serializing_if = "is_rate_m")]
    pub rate_unit_m: String,
    #[serde(skip_serializing_if = "is_rate_g")]
    pub rate_unit_g: String,
    #[serde(skip_serializing_if = "is_true")]
    pub enable_usage_alert: bool,
    #[serde(skip_serializing_if = "is_75_u8")]
    pub warn_threshold: u8,
    #[serde(skip_serializing_if = "is_90_u8")]
    pub crit_threshold: u8,
    #[serde(skip_serializing_if = "is_true")]
    pub enable_net_up_alert: bool,
    #[serde(skip_serializing_if = "is_5_f32")]
    pub net_up_warn_mbps: f32,
    #[serde(skip_serializing_if = "is_20_f32")]
    pub net_up_crit_mbps: f32,
    #[serde(skip_serializing_if = "is_true")]
    pub enable_net_down_alert: bool,
    #[serde(skip_serializing_if = "is_10_f32")]
    pub net_down_warn_mbps: f32,
    #[serde(skip_serializing_if = "is_50_f32")]
    pub net_down_crit_mbps: f32,
    #[serde(skip_serializing_if = "is_true")]
    pub enable_disk_alert: bool,
    #[serde(skip_serializing_if = "is_50_f32")]
    pub disk_warn_mbps: f32,
    #[serde(skip_serializing_if = "is_150_f32")]
    pub disk_crit_mbps: f32,
    #[serde(skip_serializing_if = "is_true")]
    pub enable_sampling: bool,
    #[serde(skip_serializing_if = "is_1000_u64")]
    pub refresh_interval_ms: u64,

    // 3. 外部 HTTP API 定时调用
    #[serde(skip_serializing_if = "is_default_plugins")]
    pub plugins: Vec<WebhookPluginConfig>,

    // 4. 本地 Webhook 接收服务
    #[serde(skip_serializing_if = "is_default")]
    pub webhook_server: WebhookServerConfig,
}

pub(crate) fn default_bar_items() -> Vec<BarItemConfig> {
    vec![
        BarItemConfig {
            kind: BarItemKind::Cpu,
            enabled: true,
            format: "{value}".into(),
            suffix: "%".into(),
            icon: BarIconKind::Cpu,
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::Disk,
            enabled: false,
            format: "DSK {value}".into(),
            icon: BarIconKind::HardDrive,
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::Network,
            enabled: false,
            format: "↑{up} ↓{down}".into(),
            icon: BarIconKind::Wifi,
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::Uptime,
            enabled: false,
            format: "UP {value}".into(),
            icon: BarIconKind::Clock,
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::NetUpload,
            enabled: true,
            format: "{value}".into(),
            icon: BarIconKind::ArrowUp,
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::Plugin,
            enabled: true,
            format: "{value}".into(),
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::Webhook,
            enabled: true,
            format: "{value}".into(),
            icon: BarIconKind::Zap,
            row: 0,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::Memory,
            enabled: true,
            format: " {value}".into(),
            suffix: "%".into(),
            icon: BarIconKind::Layers,
            row: 1,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::NetDownload,
            enabled: true,
            format: "{value}".into(),
            icon: BarIconKind::ArrowDown,
            row: 1,
            ..BarItemConfig::default()
        },
        BarItemConfig {
            kind: BarItemKind::IdleTime,
            enabled: true,
            format: " {value}".into(),
            icon: BarIconKind::Hourglass,
            row: 1,
            ..BarItemConfig::default()
        },
    ]
}

pub(crate) fn default_plugins() -> Vec<WebhookPluginConfig> {
    vec![WebhookPluginConfig {
        enabled: true,
        name: "天气".into(),
        show_name: false,
        method: "GET".into(),
        url: "https://wttr.in/Beijing?format=%c+%C+%t&lang=zh-cn".into(),
        headers: String::new(),
        body: String::new(),
        timeout_secs: 10,
        interval_secs: 900,
        json_path: String::new(),
        format: "{value}".into(),
        value_filters: vec![ValueFilter::Trim, ValueFilter::CollapseSpaces],
        value_replacements: vec![ValueReplacement {
            pattern: r"\+(\d)".into(),
            replacement: "$1".into(),
        }],
        placeholder: "--".into(),
        icon: BarIconKind::Sun,
    }]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            layout_mode: LayoutMode::TwoRow,
            lock_position: false,
            mouse_through: false,
            show_tray_icon: true,
            app_icon_theme: AppIconTheme::Auto,
            auto_start: false,
            font_family: default_font_family(),
            font_size: 12.0,
            label_color: "#595959".into(),
            text_color: "#202023".into(),
            text_opacity: 100,
            taskbar_offset_x: 20,
            bar_items: default_bar_items(),
            rate_unit_k: "K".into(),
            rate_unit_m: "M".into(),
            rate_unit_g: "G".into(),
            enable_usage_alert: true,
            warn_threshold: 75,
            crit_threshold: 90,
            enable_net_up_alert: true,
            net_up_warn_mbps: 5.0,
            net_up_crit_mbps: 20.0,
            enable_net_down_alert: true,
            net_down_warn_mbps: 10.0,
            net_down_crit_mbps: 50.0,
            enable_disk_alert: true,
            disk_warn_mbps: 50.0,
            disk_crit_mbps: 150.0,
            enable_sampling: true,
            refresh_interval_ms: 1000,
            plugins: default_plugins(),
            webhook_server: WebhookServerConfig::default(),
        }
    }
}

pub fn parse_hex_color_opt(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches('#');
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            let expand = |n: u32| (n & 0xF) * 0x11;
            Some((expand(v >> 8) << 16) | (expand(v >> 4) << 8) | expand(v))
        }
        6 => u32::from_str_radix(hex, 16).ok(),
        _ => None,
    }
}

pub fn parse_hex_color(raw: &str, fallback: u32) -> u32 {
    parse_hex_color_opt(raw).unwrap_or(fallback)
}

impl AppConfig {
    pub fn show_cpu(&self) -> bool {
        self.bar_items
            .iter()
            .any(|i| i.kind == BarItemKind::Cpu && i.enabled)
    }

    pub fn show_memory(&self) -> bool {
        self.bar_items
            .iter()
            .any(|i| i.kind == BarItemKind::Memory && i.enabled)
    }

    pub fn show_network(&self) -> bool {
        self.bar_items.iter().any(|i| {
            matches!(
                i.kind,
                BarItemKind::Network | BarItemKind::NetUpload | BarItemKind::NetDownload
            ) && i.enabled
        })
    }

    pub fn show_disk(&self) -> bool {
        self.bar_items
            .iter()
            .any(|i| i.kind == BarItemKind::Disk && i.enabled)
    }

    pub fn show_uptime(&self) -> bool {
        self.bar_items
            .iter()
            .any(|i| i.kind == BarItemKind::Uptime && i.enabled)
    }

    pub fn show_idle(&self) -> bool {
        self.bar_items
            .iter()
            .any(|i| i.kind == BarItemKind::IdleTime && i.enabled)
    }

    pub fn collect_flags(&self) -> crate::collectors::CollectFlags {
        crate::collectors::CollectFlags {
            cpu: self.show_cpu(),
            memory: self.show_memory(),
            network: self.show_network(),
            disk: self.show_disk(),
            uptime: self.show_uptime(),
            idle: self.show_idle(),
        }
    }

    pub fn config_path() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("config.toml")))
            .unwrap_or_else(|| PathBuf::from("config.toml"))
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = toml::from_str::<Self>(&content) {
                cfg.normalize();
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let content = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(&Self::config_path(), &content)
    }
}

/// 配置写入使用的临时文件名（与原文件同目录，保证 rename 是原子替换）。
fn temp_config_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "config.toml".into());
    name.push(".tmp");
    path.with_file_name(name)
}

/// 先写临时文件，再原子替换目标文件，避免写到一半留下损坏的 config.toml。
fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    let tmp = temp_config_path(path);
    fs::write(&tmp, content).map_err(|e| format!("写入临时配置失败: {e}"))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("替换配置文件失败: {e}"));
    }
    Ok(())
}
