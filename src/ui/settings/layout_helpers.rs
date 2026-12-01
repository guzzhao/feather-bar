use crate::config::{AppConfig, BarItemConfig, BarItemKind};

pub(super) fn sample_preview_text(item: &BarItemConfig, cfg: &AppConfig) -> String {
    let k_sample = format!("120{}", cfg.rate_unit_k);
    let m_sample = format!("3.4{}", cfg.rate_unit_m);
    let disk_sample = format!("4.2{}", cfg.rate_unit_m);
    let fmt = item.effective_format();
    match item.kind {
        BarItemKind::Cpu => fmt.replace("{value}", "23.5"),
        BarItemKind::Memory => fmt.replace("{value}", "48.2"),
        BarItemKind::Network => fmt.replace("{up}", &k_sample).replace("{down}", &m_sample),
        BarItemKind::NetUpload => fmt.replace("{value}", &k_sample),
        BarItemKind::NetDownload => fmt.replace("{value}", &m_sample),
        BarItemKind::Disk => fmt.replace("{value}", &disk_sample),
        BarItemKind::Uptime => fmt.replace("{value}", "3d04h"),
        BarItemKind::IdleTime => fmt.replace("{value}", "1m20s"),
        BarItemKind::Plugin => {
            let plugin_sample = cfg
                .plugins
                .iter()
                .find(|p| p.enabled)
                .map(|p| {
                    if p.url.trim().is_empty() {
                        crate::plugins::format_plugin_placeholder(p)
                            .unwrap_or_else(|| "--".into())
                    } else if p.show_name && !p.name.trim().is_empty() {
                        format!("{} 22°C", p.name.trim())
                    } else {
                        "22°C".into()
                    }
                })
                .unwrap_or_else(|| "--".into());
            fmt.replace("{value}", &plugin_sample)
        }
        BarItemKind::Webhook => fmt.replace("{value}", "Webhook"),
    }
}

pub(super) fn item_kind_name(kind: BarItemKind) -> &'static str {
    match kind {
        BarItemKind::Cpu => "CPU",
        BarItemKind::Memory => "内存",
        BarItemKind::Network => "网速(合并)",
        BarItemKind::NetUpload => "上传网速",
        BarItemKind::NetDownload => "下载网速",
        BarItemKind::Disk => "磁盘",
        BarItemKind::Uptime => "运行时长",
        BarItemKind::IdleTime => "空闲时长",
        BarItemKind::Plugin => "API 插件",
        BarItemKind::Webhook => "Webhook",
    }
}

pub(super) fn pointer_in_rect(rect: cpui_render::Rect, pointer: Option<(f32, f32)>) -> bool {
    pointer.is_some_and(|(x, y)| {
        x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) enum DropTarget {
    Row {
        row: u8,
        insert_bar_idx: usize,
        bar_x: f32,
        bar_y: f32,
        bar_h: f32,
    },
    HiddenBox {
        insert_bar_idx: usize,
    },
}

pub(super) fn compute_row_insertion(
    chips: &[(usize, cpui_render::Rect)],
    d_idx: usize,
    px: f32,
    row_rect: cpui_render::Rect,
    total_len: usize,
) -> (usize, f32, f32, f32) {
    let others: Vec<(usize, cpui_render::Rect)> =
        chips.iter().copied().filter(|(i, _)| *i != d_idx).collect();
    let slot = others
        .iter()
        .take_while(|(_, r)| px >= r.x + r.w * 0.5)
        .count();

    let bar_y = row_rect.y + 1.0;
    let bar_h = row_rect.h.max(22.0) - 2.0;
    let bar_x = if others.is_empty() {
        row_rect.x + 6.0
    } else if slot == 0 {
        (others[0].1.x - 4.0).max(row_rect.x + 2.0)
    } else if slot >= others.len() {
        let last = others.last().unwrap().1;
        last.x + last.w + 4.0
    } else {
        let prev = others[slot - 1].1;
        let next = others[slot].1;
        (prev.x + prev.w + next.x) * 0.5
    };

    let insert_bar_idx = if others.is_empty() {
        total_len.saturating_sub(1)
    } else if slot < others.len() {
        let target_orig = others[slot].0;
        if target_orig > d_idx {
            target_orig - 1
        } else {
            target_orig
        }
    } else {
        let after_orig = others.last().unwrap().0;
        if after_orig > d_idx {
            after_orig
        } else {
            after_orig + 1
        }
    };

    (insert_bar_idx, bar_x, bar_y, bar_h)
}
