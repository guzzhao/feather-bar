use serde_json::Value;

use super::super::extract_json_path;
use super::parse_common::{
    apply_fallback_duration, duration_from_json_value, is_control_param, parse_dot_value,
    parse_dots_list_strict, parse_json_or_hash_value, value_as_string, DURATION_KEYS,
};
use super::{ParsedWebhookGroup, ParsedWebhookPayload};
use crate::collectors::WebhookGroup;
use crate::config::WebhookServerConfig;

pub(super) fn group_from_json_value(
    fallback_id: &str,
    val: &Value,
    max_dots: usize,
) -> Option<ParsedWebhookGroup> {
    match val {
        Value::Object(map) => {
            let id = ["id", "group", "name", "key"]
                .iter()
                .find_map(|k| map.get(*k))
                .map(value_as_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| fallback_id.to_string());
            let explicit_text = ["text", "message", "msg", "value", "content", "label", "title"]
                .iter()
                .find_map(|k| map.get(*k))
                .map(value_as_string);
            let dots = ["dots", "colors", "statuses", "color"]
                .iter()
                .find_map(|k| map.get(*k))
                .map(|dv| parse_dot_value(dv, max_dots))
                .unwrap_or_default();
            let duration_secs = DURATION_KEYS
                .iter()
                .find_map(|k| map.get(*k))
                .and_then(duration_from_json_value);
            let text = explicit_text.unwrap_or_else(|| {
                if !dots.is_empty() && !id.is_empty() && id != "default" {
                    id.clone()
                } else {
                    String::new()
                }
            });
            if text.trim().is_empty() && dots.is_empty() {
                None
            } else {
                Some(ParsedWebhookGroup {
                    group: WebhookGroup { id, text, dots },
                    duration_secs,
                })
            }
        }
        Value::Array(_) => {
            let dots = parse_dot_value(val, max_dots);
            if dots.is_empty() {
                None
            } else {
                Some(ParsedWebhookGroup {
                    group: WebhookGroup {
                        id: fallback_id.to_string(),
                        text: if fallback_id != "default" {
                            fallback_id.to_string()
                        } else {
                            String::new()
                        },
                        dots,
                    },
                    duration_secs: None,
                })
            }
        }
        Value::String(s) => parse_shorthand_group(fallback_id, s, max_dots).map(|group| {
            ParsedWebhookGroup {
                group,
                duration_secs: None,
            }
        }),
        _ => {
            let text = value_as_string(val);
            if text.is_empty() {
                None
            } else {
                Some(ParsedWebhookGroup {
                    group: WebhookGroup {
                        id: fallback_id.to_string(),
                        text,
                        dots: Vec::new(),
                    },
                    duration_secs: None,
                })
            }
        }
    }
}

fn parse_groups_container(val: &Value, max_dots: usize) -> Vec<ParsedWebhookGroup> {
    match val {
        Value::Array(arr) => arr
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| group_from_json_value(&format!("g{}", idx + 1), item, max_dots))
            .collect(),
        Value::Object(map) => map
            .iter()
            .filter_map(|(k, item)| group_from_json_value(k, item, max_dots))
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn parse_structured_value(
    val: &Value,
    query_group_id: &str,
    merge_flag: bool,
    max_dots: usize,
    cfg: &WebhookServerConfig,
) -> Option<ParsedWebhookPayload> {
    if let Value::Object(map) = val {
        if map
            .get("clear")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            let gid = map
                .get("group")
                .or_else(|| map.get("id"))
                .map(value_as_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| query_group_id.trim().to_string());
            return Some(if gid.is_empty() {
                ParsedWebhookPayload::ClearAll
            } else {
                ParsedWebhookPayload::ClearGroup(gid)
            });
        }
    }

    let obj_merge = val
        .as_object()
        .and_then(|m| m.get("merge"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let obj_duration = val.as_object().and_then(|m| {
        DURATION_KEYS
            .iter()
            .find_map(|k| m.get(*k))
            .and_then(duration_from_json_value)
    });
    let merge = merge_flag || obj_merge;

    // 1) 数组形式：[{text, dots, duration}, ...]
    if let Value::Array(_) = val {
        let groups = parse_groups_container(val, max_dots);
        if !groups.is_empty() {
            return Some(if merge {
                ParsedWebhookPayload::UpsertMany(groups)
            } else {
                ParsedWebhookPayload::SetAll(groups)
            });
        }
        return None;
    }

    let map = val.as_object()?;

    // 2) 显式 groups / items / list 容器
    if let Some(container) = map
        .get("groups")
        .or_else(|| map.get("items"))
        .or_else(|| map.get("list"))
    {
        let groups = parse_groups_container(container, max_dots);
        if !groups.is_empty() {
            let payload = if merge {
                ParsedWebhookPayload::UpsertMany(groups)
            } else {
                ParsedWebhookPayload::SetAll(groups)
            };
            return Some(apply_fallback_duration(payload, obj_duration));
        }
    }

    // 3) 命中自定义 json_path / dots_json_path，或常见单组字段（text / dots / msg 等）
    let single_keys = ["text", "message", "msg", "value", "content", "dots", "colors", "statuses"];
    let custom_text_hit = !cfg.json_path.trim().is_empty()
        && extract_json_path(val, cfg.json_path.trim()).is_some();
    let custom_dots_hit = !cfg.dots_json_path.trim().is_empty()
        && extract_json_path(val, cfg.dots_json_path.trim()).is_some();
    let has_single_key = single_keys.iter().any(|k| map.contains_key(*k));

    if custom_text_hit || custom_dots_hit || has_single_key {
        let text = if !cfg.json_path.trim().is_empty() {
            extract_json_path(val, cfg.json_path.trim())
                .map(value_as_string)
                .unwrap_or_default()
        } else {
            ["text", "message", "msg", "value", "content"]
                .iter()
                .find_map(|k| map.get(*k))
                .map(value_as_string)
                .unwrap_or_default()
        };
        let dots = if !cfg.dots_json_path.trim().is_empty() {
            extract_json_path(val, cfg.dots_json_path.trim())
                .map(|v| parse_dot_value(v, max_dots))
                .unwrap_or_default()
        } else {
            ["dots", "colors", "statuses"]
                .iter()
                .find_map(|k| map.get(*k))
                .map(|v| parse_dot_value(v, max_dots))
                .unwrap_or_default()
        };
        if text.trim().is_empty() && dots.is_empty() {
            return None;
        }
        let body_gid = map
            .get("group")
            .or_else(|| map.get("id"))
            .map(value_as_string)
            .unwrap_or_default();
        let gid = if !query_group_id.trim().is_empty() {
            query_group_id.trim().to_string()
        } else if !body_gid.trim().is_empty() {
            body_gid.trim().to_string()
        } else {
            "default".to_string()
        };
        let replace_all = gid == "default" && !merge;
        return Some(ParsedWebhookPayload::UpsertGroup {
            item: ParsedWebhookGroup {
                group: WebhookGroup { id: gid, text, dots },
                duration_secs: obj_duration,
            },
            replace_all,
        });
    }

    // 4) Hash / Map 形式的多组对象：{"CI": {"text":"OK","dots":["green"]}, "DB": ["red"]}
    let mut map_groups = Vec::new();
    for (k, v) in map {
        if is_control_param(k) {
            continue;
        }
        if let Some(g) = group_from_json_value(k, v, max_dots) {
            map_groups.push(g);
        }
    }
    if !map_groups.is_empty() {
        let payload = if merge {
            ParsedWebhookPayload::UpsertMany(map_groups)
        } else {
            ParsedWebhookPayload::SetAll(map_groups)
        };
        return Some(apply_fallback_duration(payload, obj_duration));
    }

    None
}

pub(super) fn parse_shorthand_group(
    id: &str,
    val_str: &str,
    max_dots: usize,
) -> Option<WebhookGroup> {
    let trimmed = val_str.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Some(val) = parse_json_or_hash_value(trimmed) {
            return group_from_json_value(id, &val, max_dots).map(|p| p.group);
        }
    }
    if let Some(dots) = parse_dots_list_strict(trimmed, max_dots) {
        return Some(WebhookGroup {
            id: id.to_string(),
            text: if id != "default" {
                id.to_string()
            } else {
                String::new()
            },
            dots,
        });
    }
    for sep in ['|', '@'] {
        if let Some((left, right)) = trimmed.split_once(sep) {
            if let Some(dots) = parse_dots_list_strict(right, max_dots) {
                let text = if left.trim().is_empty() && id != "default" {
                    id.to_string()
                } else {
                    left.trim().to_string()
                };
                return Some(WebhookGroup {
                    id: id.to_string(),
                    text,
                    dots,
                });
            }
        }
    }
    Some(WebhookGroup {
        id: id.to_string(),
        text: trimmed.to_string(),
        dots: Vec::new(),
    })
}
