//! 全局资源上限：避免异常输入导致超长任务栏、超大离屏位图或内存膨胀。

/// 单条任务栏文本的最大字符数（超出部分以省略号截断）。
pub const MAX_DISPLAY_TEXT_CHARS: usize = 512;

/// 单个 API 插件响应体的最大字节数。
pub const MAX_PLUGIN_RESPONSE_BYTES: usize = 256 * 1024;

/// 本地 Webhook 同时保留的最大组数量。
pub const MAX_WEBHOOK_GROUPS: usize = 64;

/// Webhook 组 ID 的最大字符数。
pub const MAX_GROUP_ID_CHARS: usize = 128;

/// 任务栏条的最大逻辑宽度（像素）。
pub const MAX_BAR_WIDTH: f32 = 4096.0;

/// 任务栏条的最大物理像素宽度（渲染/离屏位图上限）。
pub const MAX_BAR_PHYSICAL_WIDTH: f32 = 8192.0;

/// 按字符数截断文本，超出时保留 `max_chars - 1` 个字符并追加省略号。
pub fn truncate_display_text(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.len() <= max_chars {
        // 字符数不会超过字节数，快速路径。
        return text.to_string();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars - 1;
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::truncate_display_text;

    #[test]
    fn truncates_by_chars_and_keeps_short_text() {
        assert_eq!(truncate_display_text("hello", 10), "hello");
        assert_eq!(truncate_display_text("hello", 5), "hello");
        assert_eq!(truncate_display_text("hello", 4), "hel…");
        assert_eq!(truncate_display_text("中文测试", 3), "中文…");
        assert_eq!(truncate_display_text("abc", 0), "");
    }
}
