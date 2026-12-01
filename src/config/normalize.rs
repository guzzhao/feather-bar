use super::{default_bar_items, parse_hex_color, AppConfig, LayoutMode};

fn sanitize_rate_pair(warn: &mut f32, crit: &mut f32, max_val: f32) {
    if !warn.is_finite() {
        *warn = 0.0;
    }
    if !crit.is_finite() {
        *crit = 0.0;
    }
    *warn = warn.clamp(0.0, max_val);
    *crit = crit.clamp(0.0, max_val);
    if *warn > 0.0 && *crit > 0.0 && *crit < *warn {
        *crit = *warn;
    }
}

impl AppConfig {
    pub fn parsed_text_color(&self) -> u32 {
        parse_hex_color(&self.text_color, 0x202023)
    }

    pub fn parsed_label_color(&self) -> u32 {
        if self.label_color.trim().is_empty() {
            self.parsed_text_color()
        } else {
            parse_hex_color(&self.label_color, self.parsed_text_color())
        }
    }

    /// 统一校准 `bar_items` 的行号与 `layout_mode`（任务栏仅支持单行与双行）
    pub fn sync_layout_rows(&mut self) {
        let has_row0 = self.bar_items.iter().any(|i| i.enabled && i.row == 0);
        if !has_row0 {
            for item in &mut self.bar_items {
                if item.enabled {
                    item.row = 0;
                }
            }
        }
        for item in &mut self.bar_items {
            item.row = if item.enabled { item.row.min(1) } else { 0 };
        }
        let has_row1 = self.bar_items.iter().any(|i| i.enabled && i.row > 0);
        self.layout_mode = if has_row1 {
            LayoutMode::TwoRow
        } else {
            LayoutMode::Horizontal
        };
    }

    /// 补全新增组件并校验所有数值/阈值/端口等字段处于安全有效范围
    pub fn normalize(&mut self) {
        for def in default_bar_items() {
            if !self.bar_items.iter().any(|item| item.kind == def.kind) {
                self.bar_items.push(def);
            }
        }
        self.sync_layout_rows();

        if !self.font_size.is_finite() {
            self.font_size = 12.0;
        }
        self.font_size = self.font_size.clamp(9.0, 18.0);
        self.text_opacity = self.text_opacity.clamp(30, 100);
        self.taskbar_offset_x = self.taskbar_offset_x.clamp(0, 4000);

        self.warn_threshold = self.warn_threshold.clamp(10, 98);
        self.crit_threshold = self.crit_threshold.clamp(self.warn_threshold, 100);
        sanitize_rate_pair(&mut self.net_up_warn_mbps, &mut self.net_up_crit_mbps, 500.0);
        sanitize_rate_pair(
            &mut self.net_down_warn_mbps,
            &mut self.net_down_crit_mbps,
            1000.0,
        );
        sanitize_rate_pair(&mut self.disk_warn_mbps, &mut self.disk_crit_mbps, 2000.0);

        self.refresh_interval_ms = self.refresh_interval_ms.clamp(500, 10000);

        for p in &mut self.plugins {
            p.timeout_secs = p.timeout_secs.clamp(2, 60);
            p.interval_secs = p.interval_secs.clamp(30, 86400);
            if p.method.trim().is_empty() {
                p.method = "GET".into();
            }
        }

        if self.webhook_server.bind_addr.trim().is_empty() {
            self.webhook_server.bind_addr = "127.0.0.1".into();
        }
        if self.webhook_server.port < 1024 {
            self.webhook_server.port = 17890;
        }
        self.webhook_server.dot_size = self.webhook_server.dot_size.clamp(5, 14);
        self.webhook_server.max_dots = self.webhook_server.max_dots.clamp(1, 12);
        self.webhook_server.default_duration_secs =
            self.webhook_server.default_duration_secs.min(86400);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BarItemKind;

    #[test]
    fn partial_toml_uses_defaults() {
        let raw = r#"
layout_mode = "Horizontal"

[[plugins]]
enabled = true
name = "天气"
url = "https://example.com/weather"
interval_secs = 600
json_path = "temp"
format = "{value}°C"
"#;
        let mut cfg: AppConfig = toml::from_str(raw).expect("should parse partial config");
        cfg.normalize();
        assert_eq!(cfg.layout_mode, LayoutMode::TwoRow);
        assert_eq!(cfg.plugins.len(), 1);
        assert!(cfg.plugins[0].show_name);
        assert_eq!(cfg.plugins[0].method, "GET");
        assert_eq!(cfg.plugins[0].placeholder, "--");
        assert!(cfg.bar_items.iter().any(|i| i.kind == BarItemKind::NetUpload));
        assert!(cfg.bar_items.iter().any(|i| i.kind == BarItemKind::NetDownload));
        assert!(cfg.bar_items.iter().any(|i| i.kind == BarItemKind::Uptime));
        assert!(cfg.bar_items.iter().any(|i| i.kind == BarItemKind::IdleTime));
        assert!(cfg.bar_items.iter().any(|i| i.kind == BarItemKind::Webhook));
        assert_eq!(cfg.net_down_warn_mbps, 10.0);
        assert_eq!(cfg.net_down_crit_mbps, 50.0);
        assert_eq!(cfg.rate_unit_k, "K");
        assert_eq!(cfg.rate_unit_m, "M");
        assert_eq!(cfg.rate_unit_g, "G");
        assert!(cfg.show_cpu());
        assert!(cfg.show_network());
        assert!(!cfg.show_disk());
        assert!(!cfg.show_uptime());
        assert!(cfg.show_idle());
        for &icon in crate::config::BarIconKind::ALL {
            assert!(!icon.label().is_empty());
            assert_eq!(
                icon.to_icon_name().is_some(),
                icon != crate::config::BarIconKind::None
            );
        }
    }

    #[test]
    fn normalize_clamps_invalid_thresholds_and_intervals() {
        let mut cfg = AppConfig {
            warn_threshold: 95,
            crit_threshold: 60,
            net_down_warn_mbps: 80.0,
            net_down_crit_mbps: 20.0,
            refresh_interval_ms: 100,
            font_size: 40.0,
            ..Default::default()
        };
        cfg.webhook_server.port = 80;
        cfg.normalize();
        assert_eq!(cfg.warn_threshold, 95);
        assert_eq!(cfg.crit_threshold, 95);
        assert_eq!(cfg.net_down_crit_mbps, 80.0);
        assert_eq!(cfg.refresh_interval_ms, 500);
        assert_eq!(cfg.font_size, 18.0);
        assert_eq!(cfg.webhook_server.port, 17890);
        assert_eq!(parse_hex_color("#0f8", 0), 0x00FF88);
    }

    #[test]
    fn default_config_serializes_empty_and_roundtrips_custom_fields() {
        let def = AppConfig::default();
        let def_toml = toml::to_string_pretty(&def).expect("serialize default");
        assert!(def_toml.trim().is_empty(), "expected empty toml, got:\n{def_toml}");
        let parsed_def: AppConfig = toml::from_str(&def_toml).expect("deserialize empty");
        assert_eq!(parsed_def, def);

        let mut custom = AppConfig {
            lock_position: true,
            font_size: 14.0,
            ..Default::default()
        };
        custom.webhook_server.enabled = true;
        custom.plugins[0].show_name = true;
        custom.bar_items[0].row = 1;
        custom.sync_layout_rows();

        let custom_toml = toml::to_string_pretty(&custom).expect("serialize custom");
        assert!(!custom_toml.contains("mouse_through"));
        assert!(!custom_toml.contains("bind_addr"));
        assert!(!custom_toml.contains("timeout_secs"));
        let mut parsed_custom: AppConfig = toml::from_str(&custom_toml).expect("deserialize custom");
        parsed_custom.normalize();
        assert_eq!(parsed_custom, custom);
    }

    #[test]
    fn atomic_config_write_replaces_file_without_leaving_temp() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "feather-bar-config-test-{}-{}.toml",
            std::process::id(),
            unique
        ));

        std::fs::write(&path, "old").expect("write original");
        super::super::write_atomic(&path, "new").expect("atomic write");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!super::super::temp_config_path(&path).exists());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn release_snapshot_toml_matches_default_config() {
        let raw = r##"
layout_mode = "TwoRow"
label_color = "#595959"
text_color = "#202023"
taskbar_offset_x = 20

[[bar_items]]
kind = "Cpu"
format = "{value}"
suffix = "%"
icon = "Cpu"

[[bar_items]]
kind = "Disk"
enabled = false
format = "DSK {value}"
icon = "HardDrive"

[[bar_items]]
kind = "Network"
enabled = false
format = "↑{up} ↓{down}"
icon = "Wifi"

[[bar_items]]
kind = "Uptime"
enabled = false
format = "UP {value}"
icon = "Clock"

[[bar_items]]
kind = "NetUpload"
icon = "ArrowUp"

[[bar_items]]
kind = "Plugin"

[[bar_items]]
kind = "Webhook"
icon = "Zap"

[[bar_items]]
kind = "Memory"
format = " {value}"
suffix = "%"
icon = "Layers"
row = 1

[[bar_items]]
kind = "NetDownload"
icon = "ArrowDown"
row = 1

[[bar_items]]
kind = "IdleTime"
format = " {value}"
icon = "Hourglass"
row = 1

[[plugins]]
name = "天气"
show_name = false
url = "https://wttr.in/Beijing?format=%c+%C+%t&lang=zh-cn"
value_filters = ["trim", "collapse_spaces"]
value_replacements = [{ pattern = "\\+(\\d)", replacement = "$1" }]
icon = "Sun"
"##;
        let mut parsed: AppConfig = toml::from_str(raw).expect("parse release config");
        parsed.normalize();
        assert_eq!(parsed, AppConfig::default());
    }
}
