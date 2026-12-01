use super::parse_common::{
    apply_fallback_duration, is_control_param, is_group_field, kv_duration, kv_get,
    looks_like_kv_body, parse_body_kv_pairs, parse_dot_color, parse_dot_value, parse_dots_list,
    parse_dots_list_strict, parse_duration_secs, parse_json_or_hash_value, parse_kv_pairs,
    DURATION_KEYS,
};
use super::parse_json::{parse_shorthand_group, parse_structured_value};
use super::{ParsedWebhookGroup, ParsedWebhookPayload};
use crate::collectors::WebhookGroup;
use crate::config::WebhookServerConfig;

pub fn parse_webhook_request(
    method: &str,
    query: Option<&str>,
    body_text: &str,
    is_form_body: bool,
    cfg: &WebhookServerConfig,
) -> Option<ParsedWebhookPayload> {
    let max_dots = cfg.max_dots.clamp(1, 12) as usize;
    let query_pairs = query.map(parse_kv_pairs).unwrap_or_default();
    let query_duration = kv_duration(&query_pairs);

    let target_group_id = kv_get(&query_pairs, "group")
        .or_else(|| kv_get(&query_pairs, "id"))
        .unwrap_or_default();
    let clear_flag = kv_get(&query_pairs, "clear")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if method.eq_ignore_ascii_case("DELETE") || clear_flag {
        return Some(if target_group_id.trim().is_empty() {
            ParsedWebhookPayload::ClearAll
        } else {
            ParsedWebhookPayload::ClearGroup(target_group_id.trim().to_string())
        });
    }

    let merge_flag = kv_get(&query_pairs, "merge")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    // 1. 优先检查查询参数中的结构化/多组参数（JSON 或 Hash 格式）
    if !query_pairs.is_empty() {
        let only_control_keys = query_pairs.iter().all(|(k, _)| is_control_param(k));
        if !only_control_keys {
            if let Some(payload) = parse_kv_payload(&query_pairs, merge_flag, max_dots, cfg) {
                return Some(apply_fallback_duration(payload, query_duration));
            }
        } else if body_text.trim().is_empty() {
            return None;
        }
    }

    let trimmed = body_text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 2. Body 为 JSON 或类 Ruby/JS Hash 字面量（{...} / [...] / key => val）
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Some(val) = parse_json_or_hash_value(trimmed) {
            return parse_structured_value(&val, target_group_id, merge_flag, max_dots, cfg)
                .map(|p| apply_fallback_duration(p, query_duration));
        }
    }

    // 3. Body 为 form-urlencoded 或 Hash 键值对（a=b&c=d / groups[ci][text]=... / 多行 k=v）
    if is_form_body || looks_like_kv_body(trimmed) {
        let pairs = parse_body_kv_pairs(trimmed);
        if !pairs.is_empty() {
            if let Some(payload) = parse_kv_payload(&pairs, merge_flag, max_dots, cfg) {
                return Some(apply_fallback_duration(payload, query_duration));
            }
        }
    }

    // 4. 分号/换行分隔的多组 Hash 简写（如 `CI: text=OK, dots=green; DB: dots=red`）
    if let Some(groups) = parse_inline_group_hash(trimmed, max_dots) {
        if groups.len() > 1 || trimmed.contains(':') {
            let payload = if merge_flag {
                ParsedWebhookPayload::UpsertMany(groups)
            } else {
                ParsedWebhookPayload::SetAll(groups)
            };
            return Some(apply_fallback_duration(payload, query_duration));
        }
    }

    // 5. 纯文本兜底
    let gid = if target_group_id.trim().is_empty() {
        "default".to_string()
    } else {
        target_group_id.trim().to_string()
    };
    Some(ParsedWebhookPayload::UpsertGroup {
        item: ParsedWebhookGroup {
            group: WebhookGroup {
                id: gid,
                text: trimmed.to_string(),
                dots: Vec::new(),
            },
            duration_secs: query_duration,
        },
        replace_all: target_group_id.trim().is_empty() && !merge_flag,
    })
}

fn split_bracket_or_dot_key(key: &str) -> Option<(String, String)> {
    // 1. `groups[id][field]` / `items[id][field]` / `id[field]`
    if key.contains('[') && key.ends_with(']') {
        let mut parts: Vec<&str> = Vec::new();
        let mut rest = key;
        if let Some((head, tail)) = key.split_once('[') {
            if !head.is_empty() {
                parts.push(head);
            }
            rest = tail;
        }
        for seg in rest.split('[') {
            parts.push(seg.trim_end_matches(']'));
        }
        if parts.len() >= 3 && matches!(parts[0], "groups" | "items" | "list") {
            let gid = parts[1].trim();
            let field = parts[2].trim();
            if !gid.is_empty() && !field.is_empty() {
                return Some((gid.to_string(), field.to_ascii_lowercase()));
            }
        } else if parts.len() == 2 {
            let gid = parts[0].trim();
            let field = parts[1].trim();
            if !gid.is_empty() && !field.is_empty() {
                return Some((gid.to_string(), field.to_ascii_lowercase()));
            }
        }
    }

    // 2. `groups.id.field` / `id.field`
    let segs: Vec<&str> = key.split('.').collect();
    if segs.len() >= 3 && matches!(segs[0], "groups" | "items" | "list") {
        let gid = segs[1].trim();
        let field = segs[2].trim();
        if !gid.is_empty() && !field.is_empty() {
            return Some((gid.to_string(), field.to_ascii_lowercase()));
        }
    } else if segs.len() == 2 {
        let field = segs[1].trim().to_ascii_lowercase();
        if is_group_field(&field) {
            return Some((segs[0].trim().to_string(), field));
        }
    }

    None
}

/// 冒号前的组 ID 必须是无空白的简单标识符，避免把 URL / 时间 / 路径当成组名。
fn is_group_identifier(gid: &str) -> bool {
    let gid = gid.trim();
    !gid.is_empty()
        && gid.chars().count() <= 64
        && !gid.chars().any(char::is_whitespace)
        && !gid.contains(['/', '\\', '='])
}

/// 判断 `gid: body` 是否真的是组简写，而不是普通文本中的冒号。
fn is_colon_group_entry(gid: &str, body: &str, max_dots: usize) -> bool {
    if !is_group_identifier(gid) {
        return false;
    }
    let body = body.trim();
    if body.is_empty() {
        return false;
    }
    if parse_dots_list_strict(body, max_dots).is_some() {
        return true;
    }
    if ['|', '@'].iter().any(|sep| {
        body.split_once(*sep).is_some_and(|(left, right)| {
            !left.trim().is_empty() && parse_dots_list_strict(right, max_dots).is_some()
        })
    }) {
        return true;
    }
    // 字段语法要求至少有一个已知字段（text/dots/duration...），可忽略未知字段。
    body.split(',').any(|part| {
        part.split_once('=')
            .is_some_and(|(k, _)| is_group_field(&k.trim().to_ascii_lowercase()))
    })
}

fn parse_inline_group_hash(raw: &str, max_dots: usize) -> Option<Vec<ParsedWebhookGroup>> {
    let entries: Vec<&str> = raw
        .split([';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if entries.is_empty() {
        return None;
    }

    let mut groups = Vec::new();
    for entry in entries {
        if let Some((gid, body)) = entry.split_once(':') {
            let gid = gid.trim();
            if !is_colon_group_entry(gid, body, max_dots) {
                // 普通文本中的冒号（如 "Deploy done: 12:30"）按纯文本兜底。
                continue;
            }
            if body.contains('=') {
                let mut text = String::new();
                let mut dots = Vec::new();
                let mut dur: Option<u64> = None;
                for part in body.split(',') {
                    if let Some((fk, fv)) = part.split_once('=') {
                        let fk_l = fk.trim().to_ascii_lowercase();
                        if DURATION_KEYS.contains(&fk_l.as_str()) {
                            dur = parse_duration_secs(fv);
                            continue;
                        }
                        match fk_l.as_str() {
                            "text" | "msg" | "message" | "value" | "label" => {
                                text = fv.trim().to_string();
                            }
                            "dots" | "colors" | "statuses" | "color" => {
                                dots = parse_dots_list(fv, max_dots);
                            }
                            _ => {}
                        }
                    } else if let Some(c) = parse_dot_color(part) {
                        if dots.len() < max_dots {
                            dots.push(c);
                        }
                    }
                }
                if !text.is_empty() || !dots.is_empty() {
                    groups.push(ParsedWebhookGroup {
                        group: WebhookGroup {
                            id: gid.to_string(),
                            text,
                            dots,
                        },
                        duration_secs: dur,
                    });
                }
            } else if let Some(g) = parse_shorthand_group(gid, body, max_dots) {
                groups.push(ParsedWebhookGroup {
                    group: g,
                    duration_secs: None,
                });
            }
        } else if let Some((gid, val)) = entry.split_once('=') {
            if let Some(g) = parse_shorthand_group(gid.trim(), val.trim(), max_dots) {
                groups.push(ParsedWebhookGroup {
                    group: g,
                    duration_secs: None,
                });
            }
        }
    }
    if groups.is_empty() {
        None
    } else {
        Some(groups)
    }
}

fn parse_kv_payload(
    pairs: &[(String, String)],
    merge_flag: bool,
    max_dots: usize,
    cfg: &WebhookServerConfig,
) -> Option<ParsedWebhookPayload> {
    let target_gid = kv_get(pairs, "group")
        .or_else(|| kv_get(pairs, "id"))
        .unwrap_or_default()
        .trim();
    let top_duration = kv_duration(pairs);

    // 1) 参数里直接传入 JSON 或 Hash 字符串（?groups=... / ?payload=... / ?data=... / ?config=...）
    for container_key in ["groups", "items", "payload", "data", "config"] {
        if let Some(raw_val) = kv_get(pairs, container_key) {
            if let Some(json_val) = parse_json_or_hash_value(raw_val) {
                if let Some(parsed) =
                    parse_structured_value(&json_val, target_gid, merge_flag, max_dots, cfg)
                {
                    return Some(apply_fallback_duration(parsed, top_duration));
                }
            }
            if let Some(groups) = parse_inline_group_hash(raw_val, max_dots) {
                let payload = if merge_flag {
                    ParsedWebhookPayload::UpsertMany(groups)
                } else {
                    ParsedWebhookPayload::SetAll(groups)
                };
                return Some(apply_fallback_duration(payload, top_duration));
            }
        }
    }

    // 2) 中括号/点号嵌套 Hash 参数：groups[ci][text]=OK&groups[ci][dots]=green&groups[ci][duration]=10
    struct PendingKvGroup {
        gid: String,
        explicit_text: Option<String>,
        dots: Vec<u32>,
        name_opt: Option<String>,
        duration_secs: Option<u64>,
    }
    let mut ordered_groups: Vec<PendingKvGroup> = Vec::new();
    for (k, v) in pairs {
        if let Some((gid, field)) = split_bracket_or_dot_key(k) {
            let pos = if let Some(p) = ordered_groups.iter().position(|g| g.gid == gid) {
                p
            } else {
                ordered_groups.push(PendingKvGroup {
                    gid,
                    explicit_text: None,
                    dots: Vec::new(),
                    name_opt: None,
                    duration_secs: None,
                });
                ordered_groups.len() - 1
            };
            if DURATION_KEYS.contains(&field.as_str()) {
                ordered_groups[pos].duration_secs = parse_duration_secs(v);
                continue;
            }
            match field.as_str() {
                "text" | "msg" | "message" | "value" | "content" | "label" | "title" => {
                    ordered_groups[pos].explicit_text = Some(v.clone());
                }
                "dots" | "colors" | "statuses" | "dot" | "color" => {
                    if let Some(val) = parse_json_or_hash_value(v) {
                        ordered_groups[pos].dots = parse_dot_value(&val, max_dots);
                    } else {
                        let parsed = parse_dots_list(v, max_dots);
                        if !parsed.is_empty() {
                            ordered_groups[pos].dots.extend(parsed);
                            ordered_groups[pos].dots.truncate(max_dots);
                        }
                    }
                }
                "name" | "id" => ordered_groups[pos].name_opt = Some(v.clone()),
                _ => {}
            }
        }
    }
    if !ordered_groups.is_empty() {
        let built: Vec<ParsedWebhookGroup> = ordered_groups
            .into_iter()
            .filter_map(|g| {
                let id = g
                    .name_opt
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(g.gid);
                let text = g.explicit_text.unwrap_or_else(|| {
                    if !g.dots.is_empty() {
                        id.clone()
                    } else {
                        String::new()
                    }
                });
                if text.trim().is_empty() && g.dots.is_empty() {
                    None
                } else {
                    Some(ParsedWebhookGroup {
                        group: WebhookGroup {
                            id,
                            text,
                            dots: g.dots,
                        },
                        duration_secs: g.duration_secs.or(top_duration),
                    })
                }
            })
            .collect();
        if !built.is_empty() {
            return Some(if merge_flag {
                ParsedWebhookPayload::UpsertMany(built)
            } else {
                ParsedWebhookPayload::SetAll(built)
            });
        }
    }

    // 3) 单组常用参数：text / value / msg + dots / colors + duration
    let text = kv_get(pairs, "text")
        .or_else(|| kv_get(pairs, "value"))
        .or_else(|| kv_get(pairs, "msg"))
        .or_else(|| kv_get(pairs, "message"))
        .or_else(|| kv_get(pairs, "content"))
        .unwrap_or("")
        .to_string();
    let dots_raw = kv_get(pairs, "dots")
        .or_else(|| kv_get(pairs, "colors"))
        .or_else(|| kv_get(pairs, "statuses"))
        .unwrap_or("");
    let dots = if let Some(v) = parse_json_or_hash_value(dots_raw) {
        parse_dot_value(&v, max_dots)
    } else {
        parse_dots_list(dots_raw, max_dots)
    };
    if !text.trim().is_empty() || !dots.is_empty() {
        let gid = if target_gid.is_empty() {
            "default".to_string()
        } else {
            target_gid.to_string()
        };
        let replace_all = gid == "default" && !merge_flag;
        return Some(ParsedWebhookPayload::UpsertGroup {
            item: ParsedWebhookGroup {
                group: WebhookGroup { id: gid, text, dots },
                duration_secs: top_duration,
            },
            replace_all,
        });
    }

    // 4) 简写 Hash 参数（除控制字段外的每个 k=v 视为一组，如 `?CI=green,yellow&DB=red&duration=10`）
    let mut shorthand_groups = Vec::new();
    for (k, v) in pairs {
        if is_control_param(k) {
            continue;
        }
        if let Some(g) = parse_shorthand_group(k, v, max_dots) {
            shorthand_groups.push(ParsedWebhookGroup {
                group: g,
                duration_secs: top_duration,
            });
        }
    }
    if !shorthand_groups.is_empty() {
        return Some(if merge_flag {
            ParsedWebhookPayload::UpsertMany(shorthand_groups)
        } else {
            ParsedWebhookPayload::SetAll(shorthand_groups)
        });
    }

    None
}
