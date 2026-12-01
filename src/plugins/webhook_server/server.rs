use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use cpui::Waker;

use super::parse_common::{kv_get, normalize_path, parse_kv_pairs};
use super::parse_kv::parse_webhook_request;
use super::state::{apply_webhook_payload, sync_snap_summary};
use super::{ExpiryTable, WebhookServerStatus};
use crate::collectors::MetricsSnapshot;
use crate::config::{AppConfig, WebhookServerConfig};

#[allow(clippy::too_many_arguments)]
pub(super) fn run_server_loop(
    config: Arc<Mutex<AppConfig>>,
    snapshot: Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: Arc<AtomicU64>,
    waker: Waker,
    generation: Arc<AtomicU64>,
    wake_signal: Arc<(Mutex<u64>, Condvar)>,
    active_addr: Arc<Mutex<Option<SocketAddr>>>,
    status: Arc<Mutex<WebhookServerStatus>>,
    expiry_state: ExpiryTable,
) {
    let mut seen_gen = 0u64;
    loop {
        let cur_gen = generation.load(Ordering::SeqCst);
        if cur_gen != seen_gen {
            seen_gen = cur_gen;
        }

        let cfg = config
            .lock()
            .map(|c| c.webhook_server.clone())
            .unwrap_or_default();

        if !cfg.enabled {
            if let Ok(mut a) = active_addr.lock() {
                *a = None;
            }
            if let Ok(mut st) = status.lock() {
                st.listening = false;
                st.bound_addr.clear();
                st.last_error.clear();
            }
            let (lock, cvar) = &*expiry_state;
            if let Ok(mut map) = lock.lock() {
                map.clear();
                cvar.notify_one();
            }
            if let Ok(mut snap) = snapshot.lock() {
                if !snap.webhook_groups.is_empty() {
                    snap.webhook_groups.clear();
                    let _ = sync_snap_summary(&mut snap, &snapshot_version, &status, false);
                    waker.wake();
                }
            }
            let (wlock, wcvar) = &*wake_signal;
            let mut wgen = wlock.lock().unwrap_or_else(|e| e.into_inner());
            while *wgen == seen_gen && generation.load(Ordering::SeqCst) == seen_gen {
                wgen = wcvar.wait(wgen).unwrap_or_else(|e| e.into_inner());
            }
            continue;
        }

        let bind_str = format!("{}:{}", cfg.bind_addr.trim(), cfg.port);
        match TcpListener::bind(&bind_str) {
            Ok(listener) => {
                let local_addr = listener.local_addr().ok();
                if let Ok(mut a) = active_addr.lock() {
                    *a = local_addr;
                }
                if let Ok(mut st) = status.lock() {
                    st.listening = true;
                    st.bound_addr = local_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| bind_str.clone());
                    st.last_error.clear();
                }
                waker.wake();

                for stream in listener.incoming() {
                    if generation.load(Ordering::SeqCst) != seen_gen {
                        break;
                    }
                    let Ok(stream) = stream else {
                        continue;
                    };
                    let live_cfg = config
                        .lock()
                        .map(|c| c.webhook_server.clone())
                        .unwrap_or_else(|_| cfg.clone());
                    if !live_cfg.enabled {
                        break;
                    }
                    handle_connection(
                        stream,
                        &live_cfg,
                        &snapshot,
                        &snapshot_version,
                        &status,
                        &expiry_state,
                        &waker,
                    );
                }

                if let Ok(mut a) = active_addr.lock() {
                    *a = None;
                }
            }
            Err(e) => {
                if let Ok(mut a) = active_addr.lock() {
                    *a = None;
                }
                if let Ok(mut st) = status.lock() {
                    st.listening = false;
                    st.bound_addr.clear();
                    st.last_error = format!("端口绑定失败 ({bind_str}): {e}");
                }
                waker.wake();
                let (wlock, wcvar) = &*wake_signal;
                let wgen = wlock.lock().unwrap_or_else(|e| e.into_inner());
                if *wgen == seen_gen && generation.load(Ordering::SeqCst) == seen_gen {
                    let _ = wcvar.wait_timeout(wgen, Duration::from_secs(5));
                }
            }
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    cfg: &WebhookServerConfig,
    snapshot: &Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: &Arc<AtomicU64>,
    status: &Arc<Mutex<WebhookServerStatus>>,
    expiry_state: &ExpiryTable,
    waker: &Waker,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let mut header_end = None;
    let mut content_len = 0usize;

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        content_len = parse_content_length(&buf[..pos]).min(32 * 1024);
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + content_len {
                        break;
                    }
                }
                if buf.len() >= 36 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let Some(end) = header_end else {
        write_http_json(&mut stream, 400, r#"{"ok":false,"error":"bad request"}"#);
        return;
    };

    let head = String::from_utf8_lossy(&buf[..end]);
    let mut lines = head.lines();
    let Some(req_line) = lines.next() else {
        write_http_json(&mut stream, 400, r#"{"ok":false,"error":"empty request"}"#);
        return;
    };
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let (req_path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };

    let expected_path = normalize_path(&cfg.path);
    if req_path != expected_path {
        write_http_json(&mut stream, 404, r#"{"ok":false,"error":"not found"}"#);
        return;
    }

    let mut auth_header: Option<String> = None;
    let mut token_header: Option<String> = None;
    let mut content_type_header: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                auth_header = Some(v.trim().to_string());
            } else if k.eq_ignore_ascii_case("x-webhook-token") {
                token_header = Some(v.trim().to_string());
            } else if k.eq_ignore_ascii_case("content-type") {
                content_type_header = Some(v.trim().to_string());
            }
        }
    }

    if !cfg.secret_token.trim().is_empty() {
        let expected = cfg.secret_token.trim();
        let bearer_ok = auth_header
            .as_deref()
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .is_some_and(|t| t.trim() == expected);
        let header_ok = token_header.as_deref().is_some_and(|t| t == expected);
        let query_ok = query.is_some_and(|q| {
            let pairs = parse_kv_pairs(q);
            kv_get(&pairs, "token").is_some_and(|t| t == expected)
        });
        if !bearer_ok && !header_ok && !query_ok {
            write_http_json(&mut stream, 401, r#"{"ok":false,"error":"unauthorized"}"#);
            return;
        }
    }

    let body_bytes = &buf[end..buf.len().min(end + content_len)];
    let body_text = String::from_utf8_lossy(body_bytes).trim().to_string();

    let is_form = content_type_header
        .as_deref()
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/x-www-form-urlencoded"));

    let Some(parsed) = parse_webhook_request(method, query, &body_text, is_form, cfg) else {
        write_http_json(
            &mut stream,
            400,
            r#"{"ok":false,"error":"missing text/value, dots, or groups payload"}"#,
        );
        return;
    };

    let (groups, summary_text, all_dots) =
        apply_webhook_payload(parsed, cfg, snapshot, snapshot_version, status, expiry_state);
    waker.wake();

    let resp = serde_json::json!({
        "ok": true,
        "display": summary_text,
        "dots_count": all_dots.len(),
        "groups_count": groups.len(),
    })
    .to_string();
    write_http_json(&mut stream, 200, &resp);
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_content_length(header_bytes: &[u8]) -> usize {
    let text = String::from_utf8_lossy(header_bytes);
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                if let Ok(n) = v.trim().parse::<usize>() {
                    return n;
                }
            }
        }
    }
    0
}

fn write_http_json(stream: &mut TcpStream, code: u16, body: &str) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "Error",
    };
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}
