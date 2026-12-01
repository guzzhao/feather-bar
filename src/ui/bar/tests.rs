use super::entries::{build_bar_entries, layout_window_size, split_template_segments};
use super::render::compute_entry_slot_layout;
use crate::collectors::MetricsSnapshot;
use crate::config::{AppConfig, BarItemKind};
use crate::limits::MAX_BAR_WIDTH;

#[test]
fn item_prefix_suffix_respect_enabled_flags() {
    use crate::config::BarItemConfig;

    let mut item = BarItemConfig {
        kind: BarItemKind::Cpu,
        format: "{value}%".into(),
        prefix: "CPU ".into(),
        suffix: " 占用".into(),
        ..Default::default()
    };
    assert_eq!(item.effective_format(), "CPU {value}% 占用");
    item.prefix_enabled = false;
    assert_eq!(item.effective_format(), "{value}% 占用");
    item.prefix_enabled = true;
    item.suffix_enabled = false;
    assert_eq!(item.effective_format(), "CPU {value}%");
}

#[test]
fn percent_sign_uses_value_color() {
    let label_hex = 0x71717A;
    let text_hex = 0x18181B;
    let alert_hex = 0xEF4444;

    assert_eq!(
        split_template_segments(
            "CPU {value}%",
            &[("{value}", "23.5", text_hex)],
            label_hex,
            text_hex
        ),
        vec![("CPU ".into(), label_hex), ("23.5%".into(), text_hex)]
    );
    assert_eq!(
        split_template_segments(
            "MEM {value}%",
            &[("{value}", "95.0", alert_hex)],
            label_hex,
            text_hex
        ),
        vec![("MEM ".into(), label_hex), ("95.0%".into(), alert_hex)]
    );
    assert_eq!(
        split_template_segments(
            "CPU {value} %",
            &[("{value}", "23.5", text_hex)],
            label_hex,
            text_hex
        ),
        vec![
            ("CPU ".into(), label_hex),
            ("23.5".into(), text_hex),
            (" ".into(), label_hex),
            ("%".into(), text_hex),
        ]
    );
}

#[test]
fn cpu_and_rate_values_have_no_leading_padding() {
    let mut cfg = AppConfig::default();
    for item in &mut cfg.bar_items {
        if item.kind == BarItemKind::Network {
            item.enabled = true;
        }
    }
    let snap = MetricsSnapshot {
        cpu_percent: 3.2,
        mem_percent: 48.2,
        upload_bps: 2048,
        download_bps: 1_572_864,
        ..Default::default()
    };
    let entries = build_bar_entries(&cfg, &snap);
    let entry_text = |idx: usize| -> String {
        entries[idx].groups[0]
            .segments
            .iter()
            .map(|(s, _)| s.as_str())
            .collect()
    };
    // 默认配置顺序：Cpu(0), Network(1, 手动启用), NetUpload(2), Plugin(3), Memory(4), NetDownload(5), IdleTime(6)
    assert_eq!(entry_text(0), "3.20%");
    assert_eq!(entry_text(1), "↑2.00K ↓1.50M");
    assert_eq!(entry_text(2), "2.00K");
    assert_eq!(entry_text(4), "48.2%");
    assert_eq!(entry_text(5), "1.50M");
    assert_eq!(entries[0].worst, "99.9%");
    assert_eq!(entries[1].worst, "↑99.9M ↓99.9M");
    assert_eq!(entries[4].worst, "99.9%");

    let mut custom = cfg;
    custom.rate_unit_k = "KB/s".into();
    custom.rate_unit_m = "MB/s".into();
    custom.rate_unit_g = "GB/s".into();
    let custom_entries = build_bar_entries(&custom, &snap);
    let custom_net: String = custom_entries[1].groups[0]
        .segments
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert_eq!(custom_net, "↑2.00KB/s ↓1.50MB/s");
    assert_eq!(custom_entries[1].worst, "↑99.9MB/s ↓99.9MB/s");
}

#[test]
fn uptime_and_idle_entries_render_compactly() {
    let mut cfg = AppConfig::default();
    for item in &mut cfg.bar_items {
        item.enabled = matches!(item.kind, BarItemKind::Uptime | BarItemKind::IdleTime);
    }
    let snap = MetricsSnapshot {
        uptime_secs: 3 * 86_400 + 4 * 3600 + 120,
        idle_secs: 80,
        ..Default::default()
    };
    let entries = build_bar_entries(&cfg, &snap);
    assert_eq!(entries.len(), 2);
    let up_text: String = entries[0].groups[0]
        .segments
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    let idle_text: String = entries[1].groups[0]
        .segments
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert_eq!(up_text, "UP 3d04h");
    assert_eq!(idle_text, "1m20s");
    assert_eq!(entries[0].worst, "UP 99d23h");
    assert_eq!(entries[1].worst, "59m59s");
}

#[test]
fn plugin_shows_placeholder_when_snapshot_empty() {
    let mut cfg = AppConfig::default();
    for item in &mut cfg.bar_items {
        item.enabled = item.kind == BarItemKind::Plugin;
    }
    let snap = MetricsSnapshot::default();
    let entries = build_bar_entries(&cfg, &snap);
    assert_eq!(entries.len(), 1);
    let text: String = entries[0].groups[0]
        .segments
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert_eq!(text, "--");

    // 留空占位符时隐藏
    cfg.plugins[0].placeholder.clear();
    assert!(build_bar_entries(&cfg, &snap).is_empty());

    // 请求失败（已完成调度但结果为空）时不显示
    cfg.plugins[0].placeholder = "--".into();
    let failed_snap = MetricsSnapshot {
        plugin_settled: true,
        ..Default::default()
    };
    assert!(build_bar_entries(&cfg, &failed_snap).is_empty());

    // 已有真实响应时展示真实数据
    let live_snap = MetricsSnapshot {
        plugin_text: "23.5°C".into(),
        plugin_settled: true,
        ..Default::default()
    };
    let live_entries = build_bar_entries(&cfg, &live_snap);
    let live_text: String = live_entries[0].groups[0]
        .segments
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert_eq!(live_text, "23.5°C");
}

#[test]
fn plugin_prefix_and_suffix_come_from_layout_item() {
    let mut cfg = AppConfig::default();
    for item in &mut cfg.bar_items {
        item.enabled = item.kind == BarItemKind::Plugin;
        if item.kind == BarItemKind::Plugin {
            item.prefix = "温度 ".into();
            item.suffix = " 度".into();
        }
    }
    let snap = MetricsSnapshot {
        plugin_text: "23.5°C".into(),
        plugin_settled: true,
        ..Default::default()
    };
    let entries = build_bar_entries(&cfg, &snap);
    assert_eq!(entries.len(), 1);
    let text: String = entries[0].groups[0]
        .segments
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert_eq!(text, "温度 23.5°C 度");
}

#[test]
fn slot_layout_packs_text_right_next_to_icon() {
    // 图标固定在槽位左侧，文字从图标列后紧跟开始，不再被推到槽位最右侧
    let layout = compute_entry_slot_layout(10.0, 16.0);
    assert_eq!(layout.x, 10.0);
    assert_eq!(layout.content_x, 26.0);

    // 没有图标列时文字紧贴槽位起点
    let no_icon = compute_entry_slot_layout(10.0, 0.0);
    assert_eq!(no_icon.content_x, 10.0);
}

#[test]
fn system_collector_item_width_is_stable_across_values_and_icon_removal() {
    let mut cfg = AppConfig::default();
    let base = MetricsSnapshot {
        cpu_percent: 3.2,
        mem_percent: 48.2,
        upload_bps: 2048,
        download_bps: 1_572_864,
        idle_secs: 80,
        ..Default::default()
    };
    let busy = MetricsSnapshot {
        cpu_percent: 99.9,
        mem_percent: 9.99,
        upload_bps: 987_654_321,
        download_bps: 123_456_789,
        idle_secs: 3599,
        ..Default::default()
    };
    let (base_w, _) = layout_window_size(&cfg, &base);
    let (busy_w, _) = layout_window_size(&cfg, &busy);
    assert_eq!(base_w, busy_w);

    // 取消单个系统项的图标时，只要其他系统项仍保留图标，整体槽宽保持不变
    cfg.bar_items
        .iter_mut()
        .find(|i| i.kind == BarItemKind::Cpu)
        .unwrap()
        .icon = crate::config::BarIconKind::None;
    let (no_icon_w, _) = layout_window_size(&cfg, &base);
    assert_eq!(base_w, no_icon_w);
}

#[test]
fn extremely_long_plugin_text_is_capped_to_max_bar_width() {
    let mut cfg = AppConfig::default();
    for item in &mut cfg.bar_items {
        item.enabled = item.kind == BarItemKind::Plugin;
        item.prefix.clear();
        item.suffix.clear();
        item.format = "{value}".into();
    }
    let snap = MetricsSnapshot {
        plugin_text: "x".repeat(16_384),
        plugin_settled: true,
        ..Default::default()
    };
    let (width, _) = layout_window_size(&cfg, &snap);
    assert!(width <= MAX_BAR_WIDTH, "unexpected width {width}");
}

#[test]
fn system_collector_items_mark_is_system_and_grow_independently() {
    let mut cfg = AppConfig::default();
    let snap = MetricsSnapshot::default();
    let entries = build_bar_entries(&cfg, &snap);

    assert!(entries[0].is_system); // Cpu
    assert!(entries[1].is_system); // NetUpload
    assert!(!entries[2].is_system); // Plugin
    assert!(entries[3].is_system); // Memory
    assert!(entries[4].is_system); // NetDownload
    assert!(entries[5].is_system); // IdleTime

    // 将第 1 行的某系统采集项模板加长时，只扩展该项自身的固定槽宽
    let (base_w, _) = layout_window_size(&cfg, &snap);
    cfg.bar_items
        .iter_mut()
        .find(|i| i.kind == BarItemKind::IdleTime)
        .unwrap()
        .format = "IDLE {value}".into();
    let (wider_w, _) = layout_window_size(&cfg, &snap);
    assert!(wider_w > base_w);
}
