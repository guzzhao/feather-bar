mod parse_common;
mod parse_json;
mod parse_kv;
mod server;
mod state;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cpui::Waker;

use crate::collectors::{MetricsSnapshot, WebhookGroup};
use crate::config::AppConfig;

pub use parse_common::normalize_path;

pub(super) type ExpiryTable = Arc<(Mutex<HashMap<String, Instant>>, Condvar)>;

#[derive(Debug, Clone, Default)]
pub struct WebhookServerStatus {
    pub listening: bool,
    pub bound_addr: String,
    pub last_message: String,
    pub last_dots: Vec<u32>,
    pub groups: Vec<WebhookGroup>,
    pub last_error: String,
    pub request_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedWebhookGroup {
    pub group: WebhookGroup,
    pub duration_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedWebhookPayload {
    ClearAll,
    ClearGroup(String),
    SetAll(Vec<ParsedWebhookGroup>),
    UpsertMany(Vec<ParsedWebhookGroup>),
    UpsertGroup {
        item: ParsedWebhookGroup,
        replace_all: bool,
    },
}

pub struct WebhookServerController {
    config: Arc<Mutex<AppConfig>>,
    generation: Arc<AtomicU64>,
    wake_signal: Arc<(Mutex<u64>, Condvar)>,
    workers_started: AtomicBool,
    active_addr: Arc<Mutex<Option<SocketAddr>>>,
    pub status: Arc<Mutex<WebhookServerStatus>>,
    snapshot: Arc<Mutex<MetricsSnapshot>>,
    snapshot_version: Arc<AtomicU64>,
    expiry_state: ExpiryTable,
    waker: Waker,
}

impl WebhookServerController {
    pub fn spawn(
        config: Arc<Mutex<AppConfig>>,
        snapshot: Arc<Mutex<MetricsSnapshot>>,
        snapshot_version: Arc<AtomicU64>,
        waker: Waker,
    ) -> Self {
        let controller = Self {
            config,
            generation: Arc::new(AtomicU64::new(1)),
            wake_signal: Arc::new((Mutex::new(1), Condvar::new())),
            workers_started: AtomicBool::new(false),
            active_addr: Arc::new(Mutex::new(None)),
            status: Arc::new(Mutex::new(WebhookServerStatus::default())),
            snapshot,
            snapshot_version,
            expiry_state: Arc::new((Mutex::new(HashMap::new()), Condvar::new())),
            waker,
        };
        let initial_enabled = controller
            .config
            .lock()
            .map(|c| c.webhook_server.enabled)
            .unwrap_or(false);
        if initial_enabled {
            controller.ensure_workers();
        }
        controller
    }

    fn ensure_workers(&self) {
        if self.workers_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let config_loop = Arc::clone(&self.config);
        let gen_loop = Arc::clone(&self.generation);
        let wake_loop = Arc::clone(&self.wake_signal);
        let addr_clone = Arc::clone(&self.active_addr);
        let status_clone = Arc::clone(&self.status);
        let snap_clone = Arc::clone(&self.snapshot);
        let snap_ver_loop = Arc::clone(&self.snapshot_version);
        let expiry_loop = Arc::clone(&self.expiry_state);
        let waker_clone = self.waker.clone();

        std::thread::spawn(move || {
            server::run_server_loop(
                config_loop,
                snap_clone,
                snap_ver_loop,
                waker_clone,
                gen_loop,
                wake_loop,
                addr_clone,
                status_clone,
                expiry_loop,
            );
        });

        let expiry_reaper = Arc::clone(&self.expiry_state);
        let snap_reaper = Arc::clone(&self.snapshot);
        let snap_ver_reaper = Arc::clone(&self.snapshot_version);
        let status_reaper = Arc::clone(&self.status);
        let waker_reaper = self.waker.clone();
        std::thread::spawn(move || {
            state::run_expiry_reaper(
                expiry_reaper,
                snap_reaper,
                snap_ver_reaper,
                status_reaper,
                waker_reaper,
            );
        });
    }

    pub fn reload(&self) {
        let enabled = self
            .config
            .lock()
            .map(|c| c.webhook_server.enabled)
            .unwrap_or(false);
        if enabled {
            self.ensure_workers();
        } else if !self.workers_started.load(Ordering::SeqCst) {
            return;
        }
        let next_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let (lock, cvar) = &*self.wake_signal;
        if let Ok(mut g) = lock.lock() {
            *g = next_gen;
            cvar.notify_all();
        }
        if let Ok(guard) = self.active_addr.lock() {
            if let Some(addr) = *guard {
                let wake_addr = if addr.ip().is_unspecified() {
                    SocketAddr::from(([127, 0, 0, 1], addr.port()))
                } else {
                    addr
                };
                let _ = TcpStream::connect_timeout(&wake_addr, Duration::from_millis(100));
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut snap) = self.snapshot.lock() {
            snap.webhook_groups.clear();
            let _ = state::sync_snap_summary(&mut snap, &self.snapshot_version, &self.status, false);
        }
        let (lock, cvar) = &*self.expiry_state;
        if let Ok(mut map) = lock.lock() {
            map.clear();
            cvar.notify_one();
        }
        self.waker.wake();
    }

    pub fn snapshot_status(&self) -> WebhookServerStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
}
