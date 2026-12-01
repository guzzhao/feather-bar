use super::{default_bar_items, default_plugins, BarIconKind, BarItemConfig, WebhookPluginConfig};

pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

pub(crate) fn is_true(v: &bool) -> bool {
    *v
}

macro_rules! skip_if_eq {
    ($fn_name:ident, $ty:ty, $val:expr) => {
        pub(crate) fn $fn_name(v: &$ty) -> bool {
            *v == $val
        }
    };
}

skip_if_eq!(is_12_f32, f32, 12.0);
skip_if_eq!(is_5_f32, f32, 5.0);
skip_if_eq!(is_10_f32, f32, 10.0);
skip_if_eq!(is_20_f32, f32, 20.0);
skip_if_eq!(is_50_f32, f32, 50.0);
skip_if_eq!(is_150_f32, f32, 150.0);

skip_if_eq!(is_20_i32, i32, 20);
skip_if_eq!(is_6_u8, u8, 6);
skip_if_eq!(is_8_u8, u8, 8);
skip_if_eq!(is_75_u8, u8, 75);
skip_if_eq!(is_90_u8, u8, 90);
skip_if_eq!(is_100_u8, u8, 100);
skip_if_eq!(is_17890_u16, u16, 17890);
skip_if_eq!(is_10_u64, u64, 10);
skip_if_eq!(is_900_u64, u64, 900);
skip_if_eq!(is_1000_u64, u64, 1000);

skip_if_eq!(is_globe_icon, BarIconKind, BarIconKind::Globe);

pub(crate) fn is_default_value_fmt(v: &str) -> bool {
    v == "{value}"
}

/// 默认任务栏字体（Windows 10/11 自带）
pub(crate) const DEFAULT_FONT_FAMILY: &str = "Microsoft YaHei UI";

pub(crate) fn default_font_family() -> String {
    DEFAULT_FONT_FAMILY.to_string()
}

pub(crate) fn is_default_font_family(v: &str) -> bool {
    v == DEFAULT_FONT_FAMILY
}

pub(crate) fn is_default_placeholder(v: &str) -> bool {
    v == "--"
}

pub(crate) fn is_get_method(v: &str) -> bool {
    v == "GET"
}

pub(crate) fn is_loopback_addr(v: &str) -> bool {
    v == "127.0.0.1"
}

pub(crate) fn is_webhook_path(v: &str) -> bool {
    v == "/webhook"
}

pub(crate) fn is_default_label_color(v: &str) -> bool {
    v == "#595959"
}

pub(crate) fn is_default_text_color(v: &str) -> bool {
    v == "#202023"
}

pub(crate) fn is_rate_k(v: &str) -> bool {
    v == "K"
}

pub(crate) fn is_rate_m(v: &str) -> bool {
    v == "M"
}

pub(crate) fn is_rate_g(v: &str) -> bool {
    v == "G"
}

pub(crate) fn is_default_bar_items(v: &[BarItemConfig]) -> bool {
    v == default_bar_items().as_slice()
}

pub(crate) fn is_default_plugins(v: &[WebhookPluginConfig]) -> bool {
    v == default_plugins().as_slice()
}
