use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Condvar, Mutex};

use super::super::extract_json_path;
use super::parse_common::{
    parse_dot_color, parse_dot_value, parse_duration_secs, parse_json_or_hash_value, url_decode,
    value_as_string,
};
use super::parse_kv::parse_webhook_request;
use super::{ParsedWebhookGroup, ParsedWebhookPayload, WebhookServerStatus};
use crate::collectors::WebhookGroup;
use crate::config::WebhookServerConfig;
use crate::limits::MAX_WEBHOOK_GROUPS;

fn extract_payload_dots(body: &str, dots_json_path: &str, max_dots: usize) -> Vec<u32> {
    let Some(json) = parse_json_or_hash_value(body) else {
        return Vec::new();
    };
    let target = if !dots_json_path.trim().is_empty() {
        extract_json_path(&json, dots_json_path.trim())
    } else {
        json.get("dots").or_else(|| json.get("colors"))
    };
    target
        .map(|val| parse_dot_value(val, max_dots))
        .unwrap_or_default()
}

fn extract_payload_value(body: &str, json_path: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(json) = parse_json_or_hash_value(trimmed) {
        let target = if !json_path.trim().is_empty() {
            extract_json_path(&json, json_path.trim())
        } else if let Some(val) = ["text", "message", "msg", "value", "content"]
            .iter()
            .find_map(|k| json.get(*k))
        {
            Some(val)
        } else if json.get("dots").is_some() || json.get("colors").is_some() {
            // 仅传 dots/colors 时不把整个 JSON 对象当文字
            None
        } else {
            Some(&json)
        };
        if let Some(val) = target {
            return value_as_string(val);
        }
        return String::new();
    }
    trimmed.to_string()
}

fn g(id: &str, text: &str, dots: Vec<u32>, duration_secs: Option<u64>) -> ParsedWebhookGroup {
    ParsedWebhookGroup {
        group: WebhookGroup {
            id: id.into(),
            text: text.into(),
            dots,
        },
        duration_secs,
    }
}

#[test]
fn webhook_payload_extracts_json_and_plain_text() {
    assert_eq!(
        extract_payload_value(r#"{"data":{"msg":"Build OK"}}"#, "data.msg"),
        "Build OK"
    );
    assert_eq!(
        extract_payload_value(r#"{"text":"Alert 1"}"#, ""),
        "Alert 1"
    );
    assert_eq!(
        extract_payload_value(r#"{"dots":["green","red"]}"#, ""),
        ""
    );
    assert_eq!(extract_payload_value("Hello Bar", ""), "Hello Bar");
    assert_eq!(url_decode("Hello%20World+22%C2%B0C"), "Hello World 22°C");
    assert_eq!(parse_dot_color("green"), Some(0x22C55E));
    assert_eq!(parse_dot_color("#0ea5e9"), Some(0x0EA5E9));
    assert_eq!(
        extract_payload_dots(r##"{"dots":["green","#FF0000","blue"]}"##, "", 6),
        vec![0x22C55E, 0xFF0000, 0x3B82F6]
    );
}

#[test]
fn webhook_supports_multi_group_json_and_hash_params() {
    let cfg = WebhookServerConfig::default();

    // 1. JSON 数组多组
    let json_arr = r##"[{"name":"CI","text":"CI OK","dots":["green","#F59E0B"]},{"name":"DB","text":"ERR","dots":["red"]}]"##;
    assert_eq!(
        parse_webhook_request("POST", None, json_arr, false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("CI", "CI OK", vec![0x22C55E, 0xF59E0B], None),
            g("DB", "ERR", vec![0xEF4444], None),
        ]))
    );

    // 2. Ruby/JS Hash 对象多组
    let hash_body =
        r#"{:ci => {:text => "Build", :dots => ["green", "blue"]}, db: {dots: ['red']}}"#;
    assert_eq!(
        parse_webhook_request("POST", None, hash_body, false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("ci", "Build", vec![0x22C55E, 0x3B82F6], None),
            g("db", "db", vec![0xEF4444], None),
        ]))
    );

    // 3. URL / Form 中括号 Hash 参数（保序）
    let query_hash = "groups[ci][text]=CI+OK&groups[ci][dots]=green,yellow&groups[api][text]=UP&groups[api][dots]=blue";
    assert_eq!(
        parse_webhook_request("GET", Some(query_hash), "", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("ci", "CI OK", vec![0x22C55E, 0xF59E0B], None),
            g("api", "UP", vec![0x3B82F6], None),
        ]))
    );

    // 4. URL 查询参数传入 JSON 数组
    let query_json = "groups=%5B%7B%22text%22%3A%22A%22%2C%22dots%22%3A%5B%22green%22%5D%7D%2C%7B%22text%22%3A%22B%22%2C%22dots%22%3A%5B%22red%22%5D%7D%5D";
    assert_eq!(
        parse_webhook_request("GET", Some(query_json), "", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("g1", "A", vec![0x22C55E], None),
            g("g2", "B", vec![0xEF4444], None),
        ]))
    );

    // 5. 简写 Hash 参数 + 按组增量更新
    let shorthand = "CI=green,yellow&DB=延迟|red";
    assert_eq!(
        parse_webhook_request("GET", Some(shorthand), "", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("CI", "CI", vec![0x22C55E, 0xF59E0B], None),
            g("DB", "延迟", vec![0xEF4444], None),
        ]))
    );

    assert_eq!(
        parse_webhook_request("GET", Some("group=gpu&text=95%25&dots=red"), "", false, &cfg),
        Some(ParsedWebhookPayload::UpsertGroup {
            item: g("gpu", "95%", vec![0xEF4444], None),
            replace_all: false,
        })
    );
}

#[test]
fn plain_text_with_colons_or_semicolons_stays_plain_text() {
    let cfg = WebhookServerConfig::default();
    for text in [
        "Deploy done: 12:30",
        "https://example.com/a?x=1",
        "12:30",
        r"C:\temp\file",
        "hello; world",
        "2+2=4",
    ] {
        assert_eq!(
            parse_webhook_request("POST", None, text, false, &cfg),
            Some(ParsedWebhookPayload::UpsertGroup {
                item: g("default", text, Vec::new(), None),
                replace_all: true,
            }),
            "plain text should not be parsed as groups: {text}"
        );
    }

    // 合法的组简写仍然支持。
    assert_eq!(
        parse_webhook_request(
            "POST",
            None,
            "CI: text=OK, dots=green; DB: dots=red",
            false,
            &cfg
        ),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("CI", "OK", vec![0x22C55E], None),
            g("DB", "", vec![0xEF4444], None),
        ]))
    );
    assert_eq!(
        parse_webhook_request("POST", None, "CI: green, yellow", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![g(
            "CI",
            "CI",
            vec![0x22C55E, 0xF59E0B],
            None
        )]))
    );
    assert_eq!(
        parse_webhook_request("POST", None, "CI: 延迟|red", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![g(
            "CI",
            "延迟",
            vec![0xEF4444],
            None
        )]))
    );
}

#[test]
fn webhook_group_count_is_capped() {
    let cfg = WebhookServerConfig::default();
    let snapshot = Arc::new(Mutex::new(crate::collectors::MetricsSnapshot::default()));
    let version = Arc::new(AtomicU64::new(0));
    let status = Arc::new(Mutex::new(WebhookServerStatus::default()));
    let expiry: super::ExpiryTable = Arc::new((Mutex::new(HashMap::new()), Condvar::new()));

    let items = (0..MAX_WEBHOOK_GROUPS + 10)
        .map(|i| g(&format!("g{i}"), "x", Vec::new(), None))
        .collect();
    super::state::apply_webhook_payload(
        ParsedWebhookPayload::SetAll(items),
        &cfg,
        &snapshot,
        &version,
        &status,
        &expiry,
    );

    let snap = snapshot.lock().unwrap();
    assert_eq!(snap.webhook_groups.len(), MAX_WEBHOOK_GROUPS);
    assert_eq!(
        snap.webhook_groups.last().unwrap().id,
        format!("g{}", MAX_WEBHOOK_GROUPS - 1)
    );
}

#[test]
fn webhook_supports_duration_ttl_params() {
    let cfg = WebhookServerConfig::default();

    assert_eq!(parse_duration_secs("0"), Some(0));
    assert_eq!(parse_duration_secs("15s"), Some(15));
    assert_eq!(parse_duration_secs("2m"), Some(120));
    assert_eq!(parse_duration_secs("1h"), Some(3600));

    // JSON 每组独立时长 + 查询参数全局回落
    let json_dur =
        r#"[{"name":"CI","text":"OK","dots":["green"],"duration":20},{"name":"DB","dots":["red"]}]"#;
    assert_eq!(
        parse_webhook_request("POST", Some("duration=8"), json_dur, false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![
            g("CI", "OK", vec![0x22C55E], Some(20)),
            g("DB", "DB", vec![0xEF4444], Some(8)),
        ]))
    );

    // 简写 Hash + ttl（不把 duration/ttl 当成一个组）
    assert_eq!(
        parse_webhook_request("GET", Some("CI=green&ttl=30s"), "", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![g(
            "CI",
            "CI",
            vec![0x22C55E],
            Some(30)
        )]))
    );

    // 中括号 Hash 单组 duration
    let q = "groups[ci][text]=OK&groups[ci][duration]=12";
    assert_eq!(
        parse_webhook_request("GET", Some(q), "", false, &cfg),
        Some(ParsedWebhookPayload::SetAll(vec![g(
            "ci",
            "OK",
            vec![],
            Some(12)
        )]))
    );
}
