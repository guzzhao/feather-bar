use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::Waker;

use super::{ExpiryTable, ParsedWebhookPayload, WebhookServerStatus};
use crate::collectors::{MetricsSnapshot, WebhookGroup};
use crate::config::WebhookServerConfig;
use crate::limits::{
    truncate_display_text, MAX_DISPLAY_TEXT_CHARS, MAX_GROUP_ID_CHARS, MAX_WEBHOOK_GROUPS,
};

pub(super) fn sync_snap_summary(
    snap: &mut MetricsSnapshot,
    snapshot_version: &Arc<AtomicU64>,
    status: &Arc<Mutex<WebhookServerStatus>>,
    bump_count: bool,
) -> (Vec<WebhookGroup>, String, Vec<u32>) {
    let summary_text = snap
        .webhook_groups
        .iter()
        .map(|g| g.text.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    let all_dots: Vec<u32> = snap
        .webhook_groups
        .iter()
        .flat_map(|g| g.dots.iter().copied())
        .collect();
    snapshot_version.fetch_add(1, Ordering::Relaxed);
    let final_groups = snap.webhook_groups.clone();

    if let Ok(mut st) = status.lock() {
        st.groups = final_groups.clone();
        st.last_message = summary_text.clone();
        st.last_dots = all_dots.clone();
        if bump_count {
            st.request_count += 1;
        }
        st.last_error.clear();
    }

    (final_groups, summary_text, all_dots)
}

pub(super) fn run_expiry_reaper(
    expiry_state: ExpiryTable,
    snapshot: Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: Arc<AtomicU64>,
    status: Arc<Mutex<WebhookServerStatus>>,
    waker: Waker,
) {
    let (lock, cvar) = &*expiry_state;
    let mut map = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let now = Instant::now();
        let expired_ids: Vec<String> = map
            .iter()
            .filter_map(|(id, &deadline)| {
                if deadline <= now {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();
        if !expired_ids.is_empty() {
            for id in &expired_ids {
                map.remove(id);
            }
            drop(map);
            let mut changed = false;
            if let Ok(mut snap) = snapshot.lock() {
                let before = snap.webhook_groups.len();
                snap.webhook_groups
                    .retain(|g| !expired_ids.iter().any(|id| id == &g.id));
                if snap.webhook_groups.len() != before {
                    let _ = sync_snap_summary(&mut snap, &snapshot_version, &status, false);
                    changed = true;
                }
            }
            if changed {
                waker.wake();
            }
            map = lock.lock().unwrap_or_else(|e| e.into_inner());
            continue;
        }

        let next_deadline = map.values().copied().min();
        match next_deadline {
            None => {
                map = cvar.wait(map).unwrap_or_else(|e| e.into_inner());
            }
            Some(deadline) => {
                let wait_dur = deadline.saturating_duration_since(now);
                let (guard, _) = cvar
                    .wait_timeout(map, wait_dur)
                    .unwrap_or_else(|e| e.into_inner());
                map = guard;
            }
        }
    }
}

fn format_group_entry(
    id: String,
    raw_text: String,
    mut dots: Vec<u32>,
    cfg: &WebhookServerConfig,
) -> Option<WebhookGroup> {
    let text = if !cfg.show_text || raw_text.trim().is_empty() {
        String::new()
    } else if cfg.format.trim().is_empty() {
        raw_text.trim().to_string()
    } else {
        cfg.format.replace("{value}", raw_text.trim())
    };
    let text = truncate_display_text(&text, MAX_DISPLAY_TEXT_CHARS);
    let id = truncate_display_text(&id, MAX_GROUP_ID_CHARS);
    if !cfg.show_dots {
        dots.clear();
    }
    if text.is_empty() && dots.is_empty() {
        None
    } else {
        Some(WebhookGroup { id, text, dots })
    }
}

/// 超过组数量上限时淘汰最旧的组，保证内存与任务栏宽度可控。
fn push_group_capped(
    snap: &mut MetricsSnapshot,
    group: WebhookGroup,
    remove_expiry_ids: &mut Vec<String>,
) {
    if snap.webhook_groups.len() >= MAX_WEBHOOK_GROUPS {
        let removed = snap.webhook_groups.remove(0);
        remove_expiry_ids.push(removed.id);
    }
    snap.webhook_groups.push(group);
}

fn update_group_expiry(
    expiries: &mut HashMap<String, Instant>,
    id: &str,
    duration_override: Option<u64>,
    cfg: &WebhookServerConfig,
    now: Instant,
) {
    let secs = duration_override
        .unwrap_or(cfg.default_duration_secs)
        .min(86400);
    if secs > 0 {
        expiries.insert(id.to_string(), now + Duration::from_secs(secs));
    } else {
        expiries.remove(id);
    }
}

pub(super) fn apply_webhook_payload(
    parsed: ParsedWebhookPayload,
    cfg: &WebhookServerConfig,
    snapshot: &Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: &Arc<AtomicU64>,
    status: &Arc<Mutex<WebhookServerStatus>>,
    expiry_state: &ExpiryTable,
) -> (Vec<WebhookGroup>, String, Vec<u32>) {
    let now = Instant::now();
    let mut expiry_updates: Vec<(String, Option<u64>)> = Vec::new();
    let mut clear_all_expiries = false;
    let mut remove_expiry_ids: Vec<String> = Vec::new();

    let result = if let Ok(mut snap) = snapshot.lock() {
        match parsed {
            ParsedWebhookPayload::ClearAll => {
                snap.webhook_groups.clear();
                clear_all_expiries = true;
            }
            ParsedWebhookPayload::ClearGroup(id) => {
                let id = truncate_display_text(&id, MAX_GROUP_ID_CHARS);
                snap.webhook_groups.retain(|g| g.id != id);
                remove_expiry_ids.push(id);
            }
            ParsedWebhookPayload::SetAll(items) => {
                clear_all_expiries = true;
                snap.webhook_groups = items
                    .into_iter()
                    .filter_map(|item| {
                        let dur = item.duration_secs;
                        let formatted =
                            format_group_entry(item.group.id, item.group.text, item.group.dots, cfg)?;
                        expiry_updates.push((formatted.id.clone(), dur));
                        Some(formatted)
                    })
                    .take(MAX_WEBHOOK_GROUPS)
                    .collect();
            }
            ParsedWebhookPayload::UpsertMany(items) => {
                for item in items {
                    let dur = item.duration_secs;
                    if let Some(formatted) =
                        format_group_entry(item.group.id, item.group.text, item.group.dots, cfg)
                    {
                        expiry_updates.push((formatted.id.clone(), dur));
                        if let Some(existing) =
                            snap.webhook_groups.iter_mut().find(|x| x.id == formatted.id)
                        {
                            *existing = formatted;
                        } else {
                            push_group_capped(&mut snap, formatted, &mut remove_expiry_ids);
                        }
                    }
                }
            }
            ParsedWebhookPayload::UpsertGroup { item, replace_all } => {
                if replace_all {
                    clear_all_expiries = true;
                }
                let dur = item.duration_secs;
                if let Some(formatted) =
                    format_group_entry(item.group.id, item.group.text, item.group.dots, cfg)
                {
                    expiry_updates.push((formatted.id.clone(), dur));
                    if replace_all {
                        snap.webhook_groups = vec![formatted];
                    } else if let Some(existing) =
                        snap.webhook_groups.iter_mut().find(|x| x.id == formatted.id)
                    {
                        *existing = formatted;
                    } else {
                        push_group_capped(&mut snap, formatted, &mut remove_expiry_ids);
                    }
                }
            }
        }
        sync_snap_summary(&mut snap, snapshot_version, status, true)
    } else {
        (Vec::new(), String::new(), Vec::new())
    };

    let (lock, cvar) = &**expiry_state;
    if let Ok(mut map) = lock.lock() {
        if clear_all_expiries {
            map.clear();
        }
        for id in &remove_expiry_ids {
            map.remove(id);
        }
        for (id, dur) in expiry_updates {
            update_group_expiry(&mut map, &id, dur, cfg, now);
        }
        cvar.notify_one();
    }

    result
}
