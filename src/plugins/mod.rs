pub mod webhook_server;

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cpui::Waker;
use regex::Regex;
use serde_json::Value;

use crate::collectors::MetricsSnapshot;
use crate::config::{AppConfig, ValueFilter, ValueReplacement, WebhookPluginConfig};
use crate::limits::{
    truncate_display_text, MAX_DISPLAY_TEXT_CHARS, MAX_PLUGIN_RESPONSE_BYTES,
};

/// 请求失败后的重试间隔上限，避免一次网络抖动导致数据消失整整一个拉取周期。
const PLUGIN_FAILURE_RETRY: Duration = Duration::from_secs(30);

/// 复用的阻塞 HTTP 客户端（避免测试按钮与调度器重复初始化 rustls 根证书）
pub fn shared_http_client() -> Result<&'static reqwest::blocking::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// 根据点号分隔的路径从 JSON 中提取值，支持对象键与数组下标（如 `current_weather.temperature` 或 `data.0.temp`）
pub fn extract_json_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        if let Ok(idx) = seg.parse::<usize>() {
            cur = cur.get(idx)?;
        } else {
            cur = cur.get(seg)?;
        }
    }
    Some(cur)
}

fn value_to_display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// 只保留第一个数值（支持负号与小数）。
fn keep_first_number(value: &str) -> String {
    static NUMBER: OnceLock<Regex> = OnceLock::new();
    let re = NUMBER.get_or_init(|| Regex::new(r"-?\d+(?:\.\d+)?").expect("valid number regex"));
    re.find(value)
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| value.to_string())
}

/// 对插件提取到的值依次执行内置清理规则和自定义正则替换。
fn apply_value_filters(
    values: Vec<String>,
    plugin: &WebhookPluginConfig,
) -> Result<Vec<String>, String> {
    values
        .into_iter()
        .map(|mut value| {
            for &filter in ValueFilter::ALL {
                if !plugin.value_filters.contains(&filter) {
                    continue;
                }
                value = match filter {
                    ValueFilter::Trim => value.trim().to_string(),
                    ValueFilter::CollapseSpaces => {
                        value.split_whitespace().collect::<Vec<_>>().join(" ")
                    }
                    ValueFilter::KeepNumber => keep_first_number(&value),
                };
            }

            for rule in &plugin.value_replacements {
                let pattern = rule.pattern.trim();
                if pattern.is_empty() {
                    continue;
                }
                let re = Regex::new(pattern).map_err(|e| format!("正则表达式无效: {e}"))?;
                value = re
                    .replace_all(&value, rule.replacement.as_str())
                    .into_owned();
            }
            Ok(value)
        })
        .collect()
}

/// 解析多个 JSON 路径：支持逗号、分号或换行分隔，按顺序对应模板中的 `{1}`、`{2}`...
pub fn parse_json_paths(raw: &str) -> Vec<&str> {
    raw.split(['\n', '\r', ',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn format_plugin_response(
    resp_body: &str,
    plugin: &WebhookPluginConfig,
) -> Result<String, String> {
    let paths = parse_json_paths(&plugin.json_path);
    let values: Vec<String> = if paths.is_empty() {
        let single = if let Ok(json) = serde_json::from_str::<Value>(resp_body) {
            value_to_display(&json)
        } else {
            resp_body.trim().to_string()
        };
        vec![single]
    } else {
        let json: Value =
            serde_json::from_str(resp_body).map_err(|e| format!("JSON 解析失败: {e}"))?;
        let mut extracted = Vec::with_capacity(paths.len());
        for (idx, path) in paths.iter().enumerate() {
            let val = extract_json_path(&json, path)
                .ok_or_else(|| format!("未找到第 {} 个路径 {}", idx + 1, path))?;
            extracted.push(value_to_display(val));
        }
        extracted
    };

    let values = apply_value_filters(values, plugin)?;

    let combined_value = if values.len() == 1 {
        values[0].clone()
    } else {
        values.join(" ")
    };

    let template = plugin.format.clone();
    let mut rendered = template.clone();
    for (idx, val) in values.iter().enumerate().rev() {
        let placeholder = format!("{{{}}}", idx + 1);
        rendered = rendered.replace(&placeholder, val);
    }
    rendered = rendered.replace("{value}", &combined_value);

    let display_name = if plugin.show_name {
        plugin.name.trim()
    } else {
        ""
    };
    let text = if rendered.contains("{name}") || template.contains("{name}") {
        rendered.replace("{name}", display_name).trim().to_string()
    } else if display_name.is_empty() {
        rendered.trim().to_string()
    } else {
        format!("{display_name} {rendered}").trim().to_string()
    };
    Ok(truncate_display_text(&text, MAX_DISPLAY_TEXT_CHARS))
}

pub fn format_plugin_placeholder(plugin: &WebhookPluginConfig) -> Option<String> {
    let text = plugin.placeholder.trim();
    if text.is_empty() {
        return None;
    }
    let name = plugin.name.trim();
    let rendered = if plugin.show_name && !name.is_empty() {
        format!("{name} {text}").trim().to_string()
    } else {
        text.to_string()
    };
    Some(truncate_display_text(
        &rendered,
        MAX_DISPLAY_TEXT_CHARS,
    ))
}

pub fn fetch_plugin_once(
    client: &reqwest::blocking::Client,
    plugin: &WebhookPluginConfig,
) -> Result<String, String> {
    let url = plugin.url.trim();
    if url.is_empty() {
        return Err("API URL 为空".into());
    }
    let method = plugin.method.trim().to_ascii_uppercase();
    let mut req = match method.as_str() {
        "POST" => client.post(url),
        "PUT" => client.put(url),
        "PATCH" => client.patch(url),
        "DELETE" => client.delete(url),
        _ => client.get(url),
    };

    let timeout_secs = plugin.timeout_secs.clamp(2, 60);
    req = req.timeout(Duration::from_secs(timeout_secs));

    let mut has_content_type = false;
    for line in plugin.headers.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() {
                if key.eq_ignore_ascii_case("content-type") {
                    has_content_type = true;
                }
                req = req.header(key, val);
            }
        }
    }

    if !plugin.body.trim().is_empty() && method != "GET" {
        let trimmed_body = plugin.body.trim();
        if !has_content_type && (trimmed_body.starts_with('{') || trimmed_body.starts_with('[')) {
            req = req.header("Content-Type", "application/json");
        }
        req = req.body(plugin.body.clone());
    }

    let resp = req.send().map_err(|e| format!("请求失败: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }

    let resp_body = if let Some(len) = resp.content_length() {
        if len > MAX_PLUGIN_RESPONSE_BYTES as u64 {
            return Err(format!(
                "响应体过大 ({} 字节，上限 {} 字节)",
                len, MAX_PLUGIN_RESPONSE_BYTES
            ));
        }
        // 已知长度时保留 reqwest 的字符集处理。
        resp.text().map_err(|e| format!("读取响应失败: {e}"))?
    } else {
        // 未知长度（如 chunked）时分块读取并硬性截断。
        let mut limited = resp.take(MAX_PLUGIN_RESPONSE_BYTES as u64 + 1);
        let mut bytes = Vec::new();
        limited
            .read_to_end(&mut bytes)
            .map_err(|e| format!("读取响应失败: {e}"))?;
        if bytes.len() > MAX_PLUGIN_RESPONSE_BYTES {
            return Err(format!(
                "响应体超过上限 {} 字节",
                MAX_PLUGIN_RESPONSE_BYTES
            ));
        }
        String::from_utf8_lossy(&bytes).into_owned()
    };
    format_plugin_response(&resp_body, plugin)
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct PluginCacheKey {
    name: String,
    show_name: bool,
    method: String,
    url: String,
    headers: String,
    body: String,
    json_path: String,
    format: String,
    value_filters: Vec<ValueFilter>,
    value_replacements: Vec<ValueReplacement>,
}

impl PluginCacheKey {
    fn from_cfg(p: &WebhookPluginConfig) -> Self {
        Self {
            name: p.name.clone(),
            show_name: p.show_name,
            method: p.method.clone(),
            url: p.url.clone(),
            headers: p.headers.clone(),
            body: p.body.clone(),
            json_path: p.json_path.clone(),
            format: p.format.clone(),
            value_filters: p.value_filters.clone(),
            value_replacements: p.value_replacements.clone(),
        }
    }
}

struct PluginCacheEntry {
    last_fetch: Instant,
    text: String,
    failed: bool,
}

#[derive(Clone, Default)]
pub struct PluginSchedulerWake {
    inner: Arc<(Mutex<u64>, Condvar)>,
}

impl PluginSchedulerWake {
    pub fn notify(&self) {
        let (lock, cvar) = &*self.inner;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cvar.notify_all();
        }
    }
}

pub fn spawn_plugin_scheduler(
    config: Arc<Mutex<AppConfig>>,
    snapshot: Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: Arc<AtomicU64>,
    force_refresh: Arc<AtomicBool>,
    wake_signal: PluginSchedulerWake,
    waker: Waker,
) {
    std::thread::spawn(move || {
        let mut cache: HashMap<PluginCacheKey, PluginCacheEntry> = HashMap::new();
        let mut seen_seq = 0u64;

        loop {
            let plugins: Vec<WebhookPluginConfig> = config
                .lock()
                .map(|g| g.plugins.clone())
                .unwrap_or_default();

            let forced = force_refresh.swap(false, Ordering::Relaxed);
            let mut active_keys: Vec<PluginCacheKey> = Vec::with_capacity(plugins.len());
            let mut combined_parts: Vec<String> = Vec::with_capacity(plugins.len());
            let mut next_wait: Option<Duration> = None;

            for plugin in &plugins {
                if !plugin.enabled {
                    continue;
                }
                if plugin.url.trim().is_empty() {
                    if let Some(ph) = format_plugin_placeholder(plugin) {
                        combined_parts.push(ph);
                    }
                    continue;
                }
                let key = PluginCacheKey::from_cfg(plugin);
                let interval = Duration::from_secs(plugin.interval_secs.max(30));
                let cached = cache.get(&key);
                let wait = cached
                    .map(|e| {
                        if e.failed {
                            PLUGIN_FAILURE_RETRY.min(interval)
                        } else {
                            interval
                        }
                    })
                    .unwrap_or(interval);
                let due = forced || cached.is_none_or(|e| e.last_fetch.elapsed() >= wait);

                let text = if due {
                    match shared_http_client().and_then(|client| fetch_plugin_once(client, plugin))
                    {
                        Ok(fetched) => {
                            cache.insert(
                                key.clone(),
                                PluginCacheEntry {
                                    last_fetch: Instant::now(),
                                    text: fetched.clone(),
                                    failed: false,
                                },
                            );
                            next_wait = Some(next_wait.map_or(interval, |w| w.min(interval)));
                            fetched
                        }
                        Err(_) => {
                            // 保留上一次成功值；首次失败时退回占位符，并缩短重试间隔。
                            let last = cached
                                .map(|e| e.text.clone())
                                .or_else(|| format_plugin_placeholder(plugin))
                                .unwrap_or_default();
                            let retry = PLUGIN_FAILURE_RETRY.min(interval);
                            cache.insert(
                                key.clone(),
                                PluginCacheEntry {
                                    last_fetch: Instant::now(),
                                    text: last.clone(),
                                    failed: true,
                                },
                            );
                            next_wait = Some(next_wait.map_or(retry, |w| w.min(retry)));
                            last
                        }
                    }
                } else if let Some(entry) = cached {
                    let rem = wait.saturating_sub(entry.last_fetch.elapsed());
                    next_wait = Some(next_wait.map_or(rem, |w| w.min(rem)));
                    entry.text.clone()
                } else {
                    String::new()
                };

                if !text.is_empty() {
                    combined_parts.push(text);
                }
                active_keys.push(key);
            }

            cache.retain(|k, _| active_keys.contains(k));
            let combined =
                truncate_display_text(&combined_parts.join(" | "), MAX_DISPLAY_TEXT_CHARS);
            if let Ok(mut snap) = snapshot.lock() {
                if snap.plugin_text != combined || !snap.plugin_settled {
                    snap.plugin_text = combined;
                    snap.plugin_settled = true;
                    snapshot_version.fetch_add(1, Ordering::Relaxed);
                    waker.wake();
                }
            }

            let (lock, cvar) = &*wake_signal.inner;
            let mut seq = lock.lock().unwrap_or_else(|e| e.into_inner());
            if *seq == seen_seq && !force_refresh.load(Ordering::Relaxed) {
                match next_wait {
                    None => {
                        while *seq == seen_seq && !force_refresh.load(Ordering::Relaxed) {
                            seq = cvar.wait(seq).unwrap_or_else(|e| e.into_inner());
                        }
                    }
                    Some(dur) => {
                        let wait_dur = dur.max(Duration::from_secs(1));
                        let (guard, _) = cvar
                            .wait_timeout(seq, wait_dur)
                            .unwrap_or_else(|e| e.into_inner());
                        seq = guard;
                    }
                }
            }
            seen_seq = *seq;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{extract_json_path, format_plugin_response, parse_json_paths};
    use crate::config::WebhookPluginConfig;
    use crate::limits::MAX_DISPLAY_TEXT_CHARS;
    use serde_json::json;

    #[test]
    fn plugin_output_is_truncated_by_chars() {
        let plugin = WebhookPluginConfig {
            placeholder: String::new(),
            ..Default::default()
        };
        let body = "x".repeat(MAX_DISPLAY_TEXT_CHARS + 100);
        let out = format_plugin_response(&body, &plugin).unwrap();
        assert_eq!(out.chars().count(), MAX_DISPLAY_TEXT_CHARS);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn extract_nested_and_array_paths() {
        let v = json!({
            "current_weather": { "temperature": 23.5 },
            "items": [{ "name": "ok" }]
        });
        assert_eq!(
            extract_json_path(&v, "current_weather.temperature"),
            Some(&json!(23.5))
        );
        assert_eq!(extract_json_path(&v, "items.0.name"), Some(&json!("ok")));
        assert_eq!(extract_json_path(&v, "missing.path"), None);
    }

    #[test]
    fn format_supports_multiple_json_paths_and_numbered_placeholders() {
        let body = r#"{
            "current_weather": { "temperature": 23.5, "windspeed": 12.4 },
            "meta": { "city": "Shanghai" }
        }"#;
        let mut cfg = WebhookPluginConfig {
            name: "天气".into(),
            json_path: "current_weather.temperature, current_weather.windspeed\nmeta.city".into(),
            format: "{3} {1}°C 风{2}".into(),
            ..Default::default()
        };
        assert_eq!(
            parse_json_paths(&cfg.json_path),
            vec![
                "current_weather.temperature",
                "current_weather.windspeed",
                "meta.city"
            ]
        );
        assert_eq!(
            format_plugin_response(body, &cfg).unwrap(),
            "天气 Shanghai 23.5°C 风12.4"
        );

        // 兼容 {name} 与 {value}
        cfg.format = "{name}:{1}/{2}".into();
        assert_eq!(
            format_plugin_response(body, &cfg).unwrap(),
            "天气:23.5/12.4"
        );

        // 隐藏插件名称
        cfg.show_name = false;
        cfg.format = "{1}°C 风{2}".into();
        assert_eq!(format_plugin_response(body, &cfg).unwrap(), "23.5°C 风12.4");
        cfg.format = "{name} {1}°C".into();
        assert_eq!(format_plugin_response(body, &cfg).unwrap(), "23.5°C");

        // 缺失路径给出明确提示
        cfg.json_path = "current_weather.temperature, current_weather.missing".into();
        assert!(format_plugin_response(body, &cfg).is_err());
    }

    #[test]
    fn applies_value_filters_and_replacements() {
        use crate::config::{ValueFilter, ValueReplacement};

        let body = r#"{"temp":"+23°C","wind":"+12km/h"}"#;
        let mut cfg = WebhookPluginConfig {
            name: "天气".into(),
            show_name: false,
            json_path: "temp, wind".into(),
            format: "{1} 风{2}".into(),
            value_filters: vec![ValueFilter::Trim, ValueFilter::CollapseSpaces],
            value_replacements: vec![ValueReplacement {
                pattern: r"\+(\d)".into(),
                replacement: "$1".into(),
            }],
            ..Default::default()
        };
        assert_eq!(format_plugin_response(body, &cfg).unwrap(), "23°C 风12km/h");

        // 只保留数字
        cfg.value_filters = vec![ValueFilter::KeepNumber];
        cfg.value_replacements.clear();
        assert_eq!(format_plugin_response(body, &cfg).unwrap(), "23 风12");

        // 多条自定义替换按顺序执行
        cfg.value_filters.clear();
        cfg.value_replacements = vec![
            ValueReplacement {
                pattern: r"\+(\d)".into(),
                replacement: "$1".into(),
            },
            ValueReplacement {
                pattern: "km/h".into(),
                replacement: "公里/时".into(),
            },
        ];
        assert_eq!(
            format_plugin_response(body, &cfg).unwrap(),
            "23°C 风12公里/时"
        );

        // 天气文本：折叠图标与天气之间的多余空格，并通过自定义替换去掉正号
        let weather = WebhookPluginConfig {
            value_filters: vec![ValueFilter::Trim, ValueFilter::CollapseSpaces],
            value_replacements: vec![ValueReplacement {
                pattern: r"\+(\d)".into(),
                replacement: "$1".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            format_plugin_response("  ☀️  晴 +5°C ", &weather).unwrap(),
            "☀️ 晴 5°C"
        );
        assert_eq!(
            format_plugin_response("晴 -5°C", &weather).unwrap(),
            "晴 -5°C"
        );

        // 无效正则返回明确错误
        cfg.value_replacements = vec![ValueReplacement {
            pattern: "(".into(),
            replacement: String::new(),
        }];
        assert!(format_plugin_response(body, &cfg).is_err());
    }
}
