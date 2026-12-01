use serde_json::Value;

use super::ParsedWebhookPayload;

pub(super) const DURATION_KEYS: [&str; 7] = [
    "duration",
    "ttl",
    "expire",
    "expires",
    "duration_secs",
    "show_secs",
    "seconds",
];

pub(super) fn is_control_param(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "token" | "group" | "id" | "merge" | "clear" | "replace"
    ) || DURATION_KEYS.contains(&lower.as_str())
}

/// 是否为 Webhook 组可识别的字段名。
pub(super) fn is_group_field(key: &str) -> bool {
    DURATION_KEYS.contains(&key)
        || matches!(
            key,
            "text"
                | "msg"
                | "message"
                | "value"
                | "content"
                | "label"
                | "title"
                | "dots"
                | "colors"
                | "statuses"
                | "dot"
                | "color"
                | "name"
                | "id"
        )
}

pub fn parse_duration_secs(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let (num_str, mult): (&str, f64) = if let Some(v) = s.strip_suffix("sec") {
        (v.trim(), 1.0)
    } else if let Some(v) = s.strip_suffix("min") {
        (v.trim(), 60.0)
    } else if let Some(v) = s.strip_suffix('s') {
        (v.trim(), 1.0)
    } else if let Some(v) = s.strip_suffix('m') {
        (v.trim(), 60.0)
    } else if let Some(v) = s.strip_suffix('h') {
        (v.trim(), 3600.0)
    } else {
        (s.as_str(), 1.0)
    };
    let n: f64 = num_str.parse().ok()?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    if n == 0.0 {
        return Some(0);
    }
    Some(((n * mult).ceil() as u64).clamp(1, 86400))
}

pub(super) fn duration_from_json_value(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Some(u.min(86400))
            } else {
                n.as_f64().and_then(|f| {
                    if !f.is_finite() || f < 0.0 {
                        None
                    } else if f == 0.0 {
                        Some(0)
                    } else {
                        Some((f.ceil() as u64).clamp(1, 86400))
                    }
                })
            }
        }
        Value::String(s) => parse_duration_secs(s),
        _ => None,
    }
}

pub(super) fn kv_duration(pairs: &[(String, String)]) -> Option<u64> {
    DURATION_KEYS
        .iter()
        .find_map(|k| kv_get(pairs, k).and_then(parse_duration_secs))
}

pub(super) fn apply_fallback_duration(
    payload: ParsedWebhookPayload,
    fallback: Option<u64>,
) -> ParsedWebhookPayload {
    let Some(dur) = fallback else {
        return payload;
    };
    match payload {
        ParsedWebhookPayload::SetAll(mut items) => {
            for it in &mut items {
                if it.duration_secs.is_none() {
                    it.duration_secs = Some(dur);
                }
            }
            ParsedWebhookPayload::SetAll(items)
        }
        ParsedWebhookPayload::UpsertMany(mut items) => {
            for it in &mut items {
                if it.duration_secs.is_none() {
                    it.duration_secs = Some(dur);
                }
            }
            ParsedWebhookPayload::UpsertMany(items)
        }
        ParsedWebhookPayload::UpsertGroup {
            mut item,
            replace_all,
        } => {
            if item.duration_secs.is_none() {
                item.duration_secs = Some(dur);
            }
            ParsedWebhookPayload::UpsertGroup { item, replace_all }
        }
        other => other,
    }
}

pub(super) fn url_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn normalize_path(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() {
        "/webhook".into()
    } else if p.starts_with('/') {
        p.to_string()
    } else {
        format!("/{p}")
    }
}

pub fn parse_dot_color(raw: &str) -> Option<u32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    match s.to_ascii_lowercase().as_str() {
        "green" | "ok" | "success" | "emerald" => return Some(0x22C55E),
        "red" | "err" | "error" | "danger" => return Some(0xEF4444),
        "yellow" | "warn" | "warning" | "amber" => return Some(0xF59E0B),
        "orange" => return Some(0xF97316),
        "blue" | "info" => return Some(0x3B82F6),
        "cyan" => return Some(0x06B6D4),
        "purple" => return Some(0xA855F7),
        "pink" => return Some(0xEC4899),
        "gray" | "grey" | "idle" | "muted" => return Some(0x94A3B8),
        "white" => return Some(0xFFFFFF),
        _ => {}
    }
    crate::config::parse_hex_color_opt(s)
}

pub(super) fn parse_dots_list(raw: &str, max_dots: usize) -> Vec<u32> {
    raw.split([',', ';', ' '])
        .filter_map(parse_dot_color)
        .take(max_dots)
        .collect()
}

pub(super) fn parse_dots_list_strict(raw: &str, max_dots: usize) -> Option<Vec<u32>> {
    let tokens: Vec<&str> = raw
        .split([',', ';', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let mut colors = Vec::with_capacity(tokens.len().min(max_dots));
    for tok in tokens {
        let c = parse_dot_color(tok)?;
        if colors.len() < max_dots {
            colors.push(c);
        }
    }
    Some(colors)
}

pub(super) fn parse_kv_pairs(raw: &str) -> Vec<(String, String)> {
    raw.split('&')
        .filter_map(|pair| {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                Some((url_decode(k.trim()), url_decode(v.trim())))
            } else {
                Some((url_decode(trimmed), String::new()))
            }
        })
        .collect()
}

/// 键名只允许字母、数字与常见的嵌套/分组分隔符，避免把 URL 或普通文本误判成键值对。
fn is_simple_kv_key(key: &str) -> bool {
    let key = key.trim();
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '[' | ']'))
}

pub(super) fn looks_like_kv_body(body: &str) -> bool {
    if body.starts_with('{') || body.starts_with('[') {
        return false;
    }
    if body.contains('&') && body.contains('=') {
        return body
            .split('&')
            .filter(|pair| !pair.trim().is_empty())
            .all(|pair| {
                pair.split_once('=')
                    .is_some_and(|(k, _)| is_simple_kv_key(k))
            });
    }
    body.lines().all(|line| {
        let l = line.trim();
        l.is_empty() || l.split_once('=').is_some_and(|(k, _)| is_simple_kv_key(k))
    })
}

pub(super) fn parse_body_kv_pairs(body: &str) -> Vec<(String, String)> {
    if body.contains('&') && !body.contains('\n') {
        return parse_kv_pairs(body);
    }
    let mut out = Vec::new();
    for line in body.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        if l.contains('&') && !l.contains(' ') {
            out.extend(parse_kv_pairs(l));
        } else if let Some((k, v)) = l.split_once('=') {
            out.push((url_decode(k.trim()), url_decode(v.trim())));
        }
    }
    out
}

pub(super) fn kv_get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

pub(super) fn parse_dot_value(val: &Value, max_dots: usize) -> Vec<u32> {
    match val {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| item.as_str().and_then(parse_dot_color))
            .take(max_dots)
            .collect(),
        Value::String(s) => parse_dots_list(s, max_dots),
        _ => Vec::new(),
    }
}

/// 将类 Ruby / JS Hash 字面量（支持 `=>`、`:sym`、未加引号键、单引号字符串与尾逗号）规范化为 JSON
fn normalize_hash_to_json(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(raw.len() + 16);
    let mut i = 0usize;

    while i < len {
        let ch = chars[i];
        if ch == '"' || ch == '\'' {
            let quote = ch;
            out.push('"');
            i += 1;
            while i < len {
                let c = chars[i];
                if c == '\\' && i + 1 < len {
                    let next = chars[i + 1];
                    if quote == '\'' && next == '\'' {
                        out.push('\'');
                    } else {
                        out.push('\\');
                        out.push(next);
                    }
                    i += 2;
                } else if c == quote {
                    i += 1;
                    break;
                } else if c == '"' && quote == '\'' {
                    out.push_str("\\\"");
                    i += 1;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            out.push('"');
            continue;
        }

        if ch == '=' && i + 1 < len && chars[i + 1] == '>' {
            out.push(':');
            i += 2;
            continue;
        }

        // 跳过尾随逗号（`,` 后直接是 `}` 或 `]`）
        if ch == ',' {
            let mut j = i + 1;
            while j < len && chars[j].is_whitespace() {
                j += 1;
            }
            if j < len && (chars[j] == '}' || chars[j] == ']') {
                i += 1;
                continue;
            }
            out.push(',');
            i += 1;
            continue;
        }

        // Ruby symbol: `:key` -> `"key"`
        if ch == ':'
            && i + 1 < len
            && (chars[i + 1].is_ascii_alphanumeric() || chars[i + 1] == '_')
        {
            i += 1;
            let start = i;
            while i < len && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '-')) {
                i += 1;
            }
            let sym: String = chars[start..i].iter().collect();
            out.push('"');
            out.push_str(&sym);
            out.push('"');
            continue;
        }

        // 未加引号的键名或简单标量值
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '#' {
            let start = i;
            i += 1;
            while i < len && (chars[i].is_ascii_alphanumeric() || matches!(chars[i], '_' | '-')) {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < len && chars[j].is_whitespace() {
                j += 1;
            }
            let is_key = (j < len && chars[j] == ':')
                || (j + 1 < len && chars[j] == '=' && chars[j + 1] == '>');
            if is_key || !matches!(ident.as_str(), "true" | "false" | "null") {
                out.push('"');
                out.push_str(&ident);
                out.push('"');
            } else {
                out.push_str(&ident);
            }
            continue;
        }

        out.push(ch);
        i += 1;
    }

    serde_json::from_str::<Value>(&out).ok().map(|_| out)
}

pub(super) fn parse_json_or_hash_value(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Some(v);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Some(norm) = normalize_hash_to_json(trimmed) {
            return serde_json::from_str::<Value>(&norm).ok();
        }
    }
    None
}

pub(super) fn value_as_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
