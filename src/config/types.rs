use serde::{Deserialize, Serialize};

use super::defaults::{
    is_10_u64, is_17890_u16, is_6_u8, is_8_u8, is_900_u64, is_default, is_default_placeholder,
    is_default_value_fmt, is_get_method, is_globe_icon, is_loopback_addr, is_true, is_webhook_path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppIconTheme {
    /// 随 Windows 任务栏深浅自动切换（浅色任务栏用黑色，深色任务栏用白色）
    #[default]
    Auto,
    /// 黑色图标
    Black,
    /// 白色图标
    White,
}

impl AppIconTheme {
    pub fn to_u8(self) -> u8 {
        match self {
            AppIconTheme::Auto => 0,
            AppIconTheme::Black => 1,
            AppIconTheme::White => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => AppIconTheme::Black,
            2 => AppIconTheme::White,
            _ => AppIconTheme::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LayoutMode {
    /// 横排单行紧凑条
    Horizontal,
    /// 横排双排紧凑条
    #[default]
    TwoRow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarItemKind {
    Cpu,
    Memory,
    Network,
    NetUpload,
    NetDownload,
    Disk,
    Uptime,
    IdleTime,
    Plugin,
    Webhook,
}

impl BarItemKind {
    /// 是否为系统提供的采集项（任务栏渲染时使用稳定槽宽与统一图标列）
    pub fn is_system_collector(self) -> bool {
        !matches!(self, BarItemKind::Plugin | BarItemKind::Webhook)
    }
}

macro_rules! define_bar_icons {
    ($($variant:ident => $label:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
        pub enum BarIconKind {
            #[default]
            None,
            $($variant,)*
        }

        impl BarIconKind {
            pub const ALL: &'static [BarIconKind] = &[
                BarIconKind::None,
                $(BarIconKind::$variant,)*
            ];

            pub fn label(self) -> &'static str {
                match self {
                    BarIconKind::None => "无",
                    $(BarIconKind::$variant => $label,)*
                }
            }

            pub fn to_cpui_icon(self) -> Option<cpui::IconName> {
                self.to_icon_name()
            }

            pub fn to_icon_name(self) -> Option<cpui_icons::IconName> {
                match self {
                    BarIconKind::None => None,
                    $(BarIconKind::$variant => Some(cpui_icons::IconName::$variant),)*
                }
            }
        }
    };
}

define_bar_icons!(
    Cpu => "芯片",
    Layers => "内存",
    Wifi => "网络",
    ArrowUp => "上传",
    ArrowDown => "下载",
    HardDrive => "磁盘",
    Server => "主机",
    Database => "数据",
    Monitor => "屏幕",
    Battery => "电池",
    Power => "电源",
    Terminal => "终端",
    Clock => "时钟",
    Timer => "计时",
    Hourglass => "沙漏",
    Coffee => "休息",
    Calendar => "日历",
    User => "用户",
    Sun => "晴天",
    Cloud => "云端",
    CloudRain => "雨天",
    Moon => "夜晚",
    Flame => "火焰",
    Snowflake => "雪花",
    Globe => "地球",
    Zap => "闪电",
    Bell => "通知",
    Rocket => "火箭",
    Sparkle => "星光",
    Shield => "安全",
    Heart => "爱心",
    Star => "星星",
    DollarSign => "货币",
    Music => "音乐",
    Volume => "音量",
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarItemConfig {
    pub kind: BarItemKind,
    #[serde(skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// 值模板（可包含 {value} 等占位符），与前置/后置组合成最终显示
    #[serde(skip_serializing_if = "is_default_value_fmt")]
    pub format: String,
    /// 前置文字（可单独启用/停用）
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// 后置文字（可单独启用/停用）
    #[serde(skip_serializing_if = "String::is_empty")]
    pub suffix: String,
    #[serde(skip_serializing_if = "is_true")]
    pub prefix_enabled: bool,
    #[serde(skip_serializing_if = "is_true")]
    pub suffix_enabled: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub icon: BarIconKind,
    /// 所在行索引：0 = 第1行，1 = 第2行（最多 2 行）
    #[serde(skip_serializing_if = "is_default")]
    pub row: u8,
}

impl Default for BarItemConfig {
    fn default() -> Self {
        Self {
            kind: BarItemKind::Cpu,
            enabled: true,
            format: "{value}".into(),
            prefix: String::new(),
            suffix: String::new(),
            prefix_enabled: true,
            suffix_enabled: true,
            icon: BarIconKind::None,
            row: 0,
        }
    }
}

impl BarItemConfig {
    /// 组合最终渲染模板：启用时依次拼接 前置 + 值 + 后置。
    pub fn effective_format(&self) -> String {
        compose_template(
            &self.prefix,
            self.prefix_enabled,
            &self.format,
            &self.suffix,
            self.suffix_enabled,
        )
    }
}

/// 将前置/值/后置拼成一个可直接用于渲染与格式化的模板。
fn compose_template(
    prefix: &str,
    prefix_enabled: bool,
    format: &str,
    suffix: &str,
    suffix_enabled: bool,
) -> String {
    let mut out = String::with_capacity(prefix.len() + format.len() + suffix.len());
    if prefix_enabled {
        out.push_str(prefix);
    }
    out.push_str(format);
    if suffix_enabled {
        out.push_str(suffix);
    }
    out
}

/// API 插件返回值的内置清理规则，按数组顺序执行。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueFilter {
    /// 去除首尾空白
    Trim,
    /// 合并连续空白为单个空格
    CollapseSpaces,
    /// 只保留第一个数值（支持负号与小数）
    KeepNumber,
}

impl ValueFilter {
    pub const ALL: &'static [ValueFilter] = &[
        ValueFilter::Trim,
        ValueFilter::CollapseSpaces,
        ValueFilter::KeepNumber,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ValueFilter::Trim => "去除首尾空白",
            ValueFilter::CollapseSpaces => "合并连续空格",
            ValueFilter::KeepNumber => "只保留数字",
        }
    }
}

/// 自定义正则替换规则，可配置多条并按顺序执行。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ValueReplacement {
    /// 正则表达式
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pattern: String,
    /// 替换内容，支持 `$1`、`${name}` 等捕获组
    #[serde(skip_serializing_if = "String::is_empty")]
    pub replacement: String,
}

/// 定时调用外部 HTTP API 拉取数据的配置
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebhookPluginConfig {
    #[serde(skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub name: String,
    #[serde(skip_serializing_if = "is_true")]
    pub show_name: bool,
    #[serde(skip_serializing_if = "is_get_method")]
    pub method: String,
    #[serde(skip_serializing_if = "is_default")]
    pub url: String,
    #[serde(skip_serializing_if = "is_default")]
    pub headers: String,
    #[serde(skip_serializing_if = "is_default")]
    pub body: String,
    #[serde(skip_serializing_if = "is_10_u64")]
    pub timeout_secs: u64,
    #[serde(skip_serializing_if = "is_900_u64")]
    pub interval_secs: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub json_path: String,
    /// 值模板（可包含 {1} {2}... 或 {value}）；前置/后置由布局中的 API 插件组件控制
    #[serde(skip_serializing_if = "is_default_value_fmt")]
    pub format: String,
    /// 值后处理：内置清理规则，按数组顺序执行
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub value_filters: Vec<ValueFilter>,
    /// 值后处理：自定义正则替换，按数组顺序执行
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub value_replacements: Vec<ValueReplacement>,
    #[serde(skip_serializing_if = "is_default_placeholder")]
    pub placeholder: String,
    #[serde(skip_serializing_if = "is_globe_icon")]
    pub icon: BarIconKind,
}

impl Default for WebhookPluginConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            name: String::new(),
            show_name: true,
            method: "GET".into(),
            url: String::new(),
            headers: String::new(),
            body: String::new(),
            timeout_secs: 10,
            interval_secs: 900,
            json_path: String::new(),
            format: "{value}".into(),
            value_filters: Vec::new(),
            value_replacements: Vec::new(),
            placeholder: "--".into(),
            icon: BarIconKind::Globe,
        }
    }
}

/// 本地 Webhook HTTP 接收服务配置（被动接收外部推送）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebhookServerConfig {
    #[serde(skip_serializing_if = "is_default")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "is_loopback_addr")]
    pub bind_addr: String,
    #[serde(skip_serializing_if = "is_17890_u16")]
    pub port: u16,
    #[serde(skip_serializing_if = "is_webhook_path")]
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub secret_token: String,
    #[serde(skip_serializing_if = "is_default")]
    pub json_path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub dots_json_path: String,
    #[serde(skip_serializing_if = "is_default_value_fmt")]
    pub format: String,
    #[serde(skip_serializing_if = "is_true")]
    pub show_text: bool,
    #[serde(skip_serializing_if = "is_true")]
    pub show_dots: bool,
    #[serde(skip_serializing_if = "is_8_u8")]
    pub dot_size: u8,
    #[serde(skip_serializing_if = "is_6_u8")]
    pub max_dots: u8,
    /// 默认显示时长（秒），0 表示常驻显示直到下次推送；请求参数传 duration / ttl 可覆盖
    #[serde(skip_serializing_if = "is_default")]
    pub default_duration_secs: u64,
}

impl Default for WebhookServerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_addr: "127.0.0.1".into(),
            port: 17890,
            path: "/webhook".into(),
            secret_token: String::new(),
            json_path: String::new(),
            dots_json_path: String::new(),
            format: "{value}".into(),
            show_text: true,
            show_dots: true,
            dot_size: 8,
            max_dots: 6,
            default_duration_secs: 0,
        }
    }
}
