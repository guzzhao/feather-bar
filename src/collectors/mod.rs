#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebhookGroup {
    pub id: String,
    pub text: String,
    pub dots: Vec<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CollectFlags {
    pub cpu: bool,
    pub memory: bool,
    pub network: bool,
    pub disk: bool,
    pub uptime: bool,
    pub idle: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MetricsSnapshot {
    pub cpu_percent: f32,
    pub mem_percent: f32,
    pub mem_used_gb: f32,
    pub mem_total_gb: f32,
    pub upload_bps: u64,
    pub download_bps: u64,
    pub disk_bps: u64,
    pub uptime_secs: u64,
    pub idle_secs: u64,
    pub plugin_text: String,
    pub plugin_settled: bool,
    pub webhook_groups: Vec<WebhookGroup>,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct SystemCollector {
    has_cpu_prev: bool,
    prev_cpu_total: u64,
    prev_cpu_idle: u64,
    has_net_prev: bool,
    prev_rx_bytes: u64,
    prev_tx_bytes: u64,
    has_disk_prev: bool,
    prev_disk_bytes: u64,
    #[cfg(target_os = "windows")]
    disk_handles: Vec<isize>,
    #[cfg(target_os = "windows")]
    disk_handles_probed: bool,
}

impl SystemCollector {
    pub fn new() -> Self {
        Self {
            has_cpu_prev: false,
            prev_cpu_total: 0,
            prev_cpu_idle: 0,
            has_net_prev: false,
            prev_rx_bytes: 0,
            prev_tx_bytes: 0,
            has_disk_prev: false,
            prev_disk_bytes: 0,
            #[cfg(target_os = "windows")]
            disk_handles: Vec::new(),
            #[cfg(target_os = "windows")]
            disk_handles_probed: false,
        }
    }

    pub fn sample(
        &mut self,
        snapshot: &mut MetricsSnapshot,
        elapsed_secs: f64,
        flags: CollectFlags,
    ) {
        if flags.cpu {
            snapshot.cpu_percent = self.read_cpu_percent();
        } else {
            snapshot.cpu_percent = 0.0;
            self.has_cpu_prev = false;
        }
        if flags.memory {
            let (mem_pct, used_gb, total_gb) = self.read_memory();
            snapshot.mem_percent = mem_pct;
            snapshot.mem_used_gb = used_gb;
            snapshot.mem_total_gb = total_gb;
        } else {
            snapshot.mem_percent = 0.0;
            snapshot.mem_used_gb = 0.0;
            snapshot.mem_total_gb = 0.0;
        }
        if flags.network {
            let (rx_bps, tx_bps) = self.read_network_bps(elapsed_secs);
            snapshot.download_bps = rx_bps;
            snapshot.upload_bps = tx_bps;
        } else {
            snapshot.download_bps = 0;
            snapshot.upload_bps = 0;
            self.has_net_prev = false;
        }
        if flags.disk {
            snapshot.disk_bps = self.read_disk_bps(elapsed_secs);
        } else {
            snapshot.disk_bps = 0;
            self.has_disk_prev = false;
            self.prev_disk_bytes = 0;
            #[cfg(target_os = "windows")]
            self.close_disk_handles();
        }
        snapshot.uptime_secs = if flags.uptime {
            self.read_uptime_secs()
        } else {
            0
        };
        snapshot.idle_secs = if flags.idle {
            self.read_idle_secs()
        } else {
            0
        };
    }

    #[cfg(not(target_os = "windows"))]
    fn read_cpu_percent(&mut self) -> f32 {
        0.0
    }

    #[cfg(target_os = "windows")]
    fn read_cpu_percent(&mut self) -> f32 {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetSystemTimes;

        let ft_to_u64 = |ft: FILETIME| -> u64 {
            ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
        };

        let mut idle = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };

        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return 0.0;
        }

        let idle_u = ft_to_u64(idle);
        let total_u = ft_to_u64(kernel) + ft_to_u64(user);
        if !self.has_cpu_prev {
            self.has_cpu_prev = true;
            self.prev_cpu_total = total_u;
            self.prev_cpu_idle = idle_u;
            return 0.0;
        }

        let delta_total = total_u.saturating_sub(self.prev_cpu_total);
        let delta_idle = idle_u.saturating_sub(self.prev_cpu_idle);
        self.prev_cpu_total = total_u;
        self.prev_cpu_idle = idle_u;

        if delta_total == 0 {
            return 0.0;
        }
        ((delta_total.saturating_sub(delta_idle)) as f32 / delta_total as f32) * 100.0
    }

    #[cfg(not(target_os = "windows"))]
    fn read_memory(&self) -> (f32, f32, f32) {
        (0.0, 0.0, 0.0)
    }

    #[cfg(target_os = "windows")]
    fn read_memory(&self) -> (f32, f32, f32) {
        use std::mem::{size_of, zeroed};
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status: MEMORYSTATUSEX = unsafe { zeroed() };
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return (0.0, 0.0, 0.0);
        }
        let total_gb = status.ullTotalPhys as f32 / 1024.0 / 1024.0 / 1024.0;
        let used_bytes = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
        let used_gb = used_bytes as f32 / 1024.0 / 1024.0 / 1024.0;
        (status.dwMemoryLoad as f32, used_gb, total_gb)
    }

    #[cfg(not(target_os = "windows"))]
    fn read_network_bps(&mut self, _elapsed_secs: f64) -> (u64, u64) {
        (0, 0)
    }

    #[cfg(target_os = "windows")]
    fn read_network_bps(&mut self, elapsed_secs: f64) -> (u64, u64) {
        use std::ptr::null_mut;
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
        };
        use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;

        let mut table_ptr: *mut MIB_IF_TABLE2 = null_mut();
        if unsafe { GetIfTable2(&mut table_ptr) } != 0 || table_ptr.is_null() {
            return (0, 0);
        }

        let mut total_rx = 0u64;
        let mut total_tx = 0u64;
        unsafe {
            let num = (*table_ptr).NumEntries as usize;
            let rows: &[MIB_IF_ROW2] = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), num);
            for row in rows {
                // 过滤回环接口 (IF_TYPE_SOFTWARE_LOOPBACK = 24) 与未启用接口
                if row.Type == 24 || row.OperStatus != IfOperStatusUp {
                    continue;
                }
                total_rx += row.InOctets;
                total_tx += row.OutOctets;
            }
            FreeMibTable(table_ptr as *const _);
        }

        if !self.has_net_prev {
            self.has_net_prev = true;
            self.prev_rx_bytes = total_rx;
            self.prev_tx_bytes = total_tx;
            return (0, 0);
        }

        let rx_delta = total_rx.saturating_sub(self.prev_rx_bytes);
        let tx_delta = total_tx.saturating_sub(self.prev_tx_bytes);
        self.prev_rx_bytes = total_rx;
        self.prev_tx_bytes = total_tx;

        let secs = elapsed_secs.max(0.1);
        ((rx_delta as f64 / secs) as u64, (tx_delta as f64 / secs) as u64)
    }

    #[cfg(target_os = "windows")]
    fn close_disk_handles(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        for h in self.disk_handles.drain(..) {
            unsafe {
                CloseHandle(h as HANDLE);
            }
        }
        self.disk_handles_probed = false;
    }

    #[cfg(target_os = "windows")]
    fn ensure_disk_handles(&mut self) {
        if self.disk_handles_probed {
            return;
        }
        self.disk_handles_probed = true;
        use std::ptr::null_mut;
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };

        for idx in 0..8 {
            let path: Vec<u16> = format!("\\\\.\\PhysicalDrive{idx}\0")
                .encode_utf16()
                .collect();
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    null_mut(),
                    OPEN_EXISTING,
                    0,
                    null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                self.disk_handles.push(handle as isize);
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn read_disk_bps(&mut self, _elapsed_secs: f64) -> u64 {
        0
    }

    #[cfg(target_os = "windows")]
    fn read_disk_bps(&mut self, elapsed_secs: f64) -> u64 {
        use std::mem::{size_of, zeroed};
        use std::ptr::null_mut;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
        use windows_sys::Win32::System::IO::DeviceIoControl;

        self.ensure_disk_handles();
        if self.disk_handles.is_empty() {
            return 0;
        }

        let mut total = 0u64;
        let mut any_ok = false;
        for &raw_handle in &self.disk_handles {
            let mut perf: DISK_PERFORMANCE = unsafe { zeroed() };
            let mut bytes_ret: u32 = 0;
            let ok = unsafe {
                DeviceIoControl(
                    raw_handle as HANDLE,
                    IOCTL_DISK_PERFORMANCE,
                    null_mut(),
                    0,
                    &mut perf as *mut _ as *mut _,
                    size_of::<DISK_PERFORMANCE>() as u32,
                    &mut bytes_ret,
                    null_mut(),
                )
            };
            if ok != 0 {
                any_ok = true;
                total = total
                    .saturating_add(perf.BytesRead as u64)
                    .saturating_add(perf.BytesWritten as u64);
            }
        }

        if !any_ok {
            self.close_disk_handles();
            return 0;
        }

        if !self.has_disk_prev {
            self.has_disk_prev = true;
            self.prev_disk_bytes = total;
            return 0;
        }
        let delta = total.saturating_sub(self.prev_disk_bytes);
        self.prev_disk_bytes = total;
        (delta as f64 / elapsed_secs.max(0.1)) as u64
    }

    #[cfg(not(target_os = "windows"))]
    fn read_uptime_secs(&self) -> u64 {
        0
    }

    #[cfg(target_os = "windows")]
    fn read_uptime_secs(&self) -> u64 {
        use windows_sys::Win32::System::SystemInformation::GetTickCount64;
        unsafe { GetTickCount64() / 1000 }
    }

    #[cfg(not(target_os = "windows"))]
    fn read_idle_secs(&self) -> u64 {
        0
    }

    #[cfg(target_os = "windows")]
    fn read_idle_secs(&self) -> u64 {
        use std::mem::size_of;
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

        let mut lii = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if unsafe { GetLastInputInfo(&mut lii) } == 0 {
            return 0;
        }
        let now_tick = unsafe { GetTickCount() };
        (now_tick.wrapping_sub(lii.dwTime) / 1000) as u64
    }
}

impl Drop for SystemCollector {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        self.close_disk_handles();
    }
}

/// 按整数位数自适应小数精度：
/// - `< 10`（1 位整数）：保留 2 位小数（如 `3.25`、`2.00`）
/// - `10..100`（2 位整数）：保留 1 位小数（如 `48.2`、`12.3`）
/// - `>= 100`（3 位+整数）：不显示小数（如 `100`、`120`）
pub fn format_adaptive_number(val: f64) -> String {
    let v = if val.is_finite() { val.max(0.0) } else { 0.0 };
    let int_len = |s: &str| s.split('.').next().map_or(0, str::len);
    if v < 10.0 {
        let s2 = format!("{:.2}", v);
        if int_len(&s2) < 2 {
            return s2;
        }
    }
    if v < 100.0 {
        let s1 = format!("{:.1}", v);
        if int_len(&s1) < 3 {
            return s1;
        }
    }
    format!("{:.0}", v)
}

/// 紧凑速率格式化（使用自定义 K / M / G 单位后缀，数值部分遵循自适应小数位数）
pub fn format_rate_with_units(bps: u64, unit_k: &str, unit_m: &str, unit_g: &str) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bps as f64;
    if b >= GB {
        format!("{}{unit_g}", format_adaptive_number(b / GB))
    } else if b >= MB {
        format!("{}{unit_m}", format_adaptive_number(b / MB))
    } else {
        format!("{}{unit_k}", format_adaptive_number(b / KB))
    }
}

/// 紧凑速率格式化（默认 K / M / G）
#[allow(dead_code)]
pub fn format_rate_compact(bps: u64) -> String {
    format_rate_with_units(bps, "K", "M", "G")
}

/// 紧凑时长格式化：
/// - `< 60s`：`{s}s`（如 `0s`、`45s`）
/// - `60s..3600s`：`show_subhour_secs` 为 `true` 时显示 `{m}m{s:02}s`，否则显示 `{m}m`
/// - `1h..24h`：`{h}h{m:02}m`
/// - `>= 24h`：`{d}d{h:02}h`
pub fn format_duration_compact(secs: u64, show_subhour_secs: bool) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        let m = secs / 60;
        let s = secs % 60;
        if show_subhour_secs {
            format!("{m}m{s:02}s")
        } else {
            format!("{m}m")
        }
    } else if secs < 86_400 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        format!("{h}h{m:02}m")
    } else {
        let d = secs / 86_400;
        let h = (secs % 86_400) / 3600;
        format!("{d}d{h:02}h")
    }
}

/// 生成用于去重判定的时长键，避免未展示秒级的区间每秒触发重绘
pub fn duration_display_key(secs: u64, show_subhour_secs: bool) -> u64 {
    let min_step = if show_subhour_secs { 3600 } else { 60 };
    if secs < min_step {
        secs
    } else {
        min_step + secs / 60
    }
}

#[cfg(test)]
mod tests {
    use super::{
        duration_display_key, format_adaptive_number, format_duration_compact,
        format_rate_compact, format_rate_with_units,
    };

    #[test]
    fn adaptive_number_precision_matches_rules() {
        assert_eq!(format_adaptive_number(0.0), "0.00");
        assert_eq!(format_adaptive_number(3.254), "3.25");
        assert_eq!(format_adaptive_number(9.994), "9.99");
        assert_eq!(format_adaptive_number(9.996), "10.0");
        assert_eq!(format_adaptive_number(48.24), "48.2");
        assert_eq!(format_adaptive_number(99.94), "99.9");
        assert_eq!(format_adaptive_number(99.96), "100");
        assert_eq!(format_adaptive_number(100.0), "100");
        assert_eq!(format_adaptive_number(256.8), "257");
    }

    #[test]
    fn format_rate_units() {
        assert_eq!(format_rate_compact(0), "0.00K");
        assert_eq!(format_rate_compact(512), "0.50K");
        assert_eq!(format_rate_compact(2048), "2.00K");
        assert_eq!(format_rate_compact(12_595), "12.3K");
        assert_eq!(format_rate_compact(122_880), "120K");
        assert_eq!(format_rate_compact(1_572_864), "1.50M");
        assert_eq!(format_rate_compact(15_728_640), "15.0M");
        assert_eq!(format_rate_compact(125_829_120), "120M");
        assert_eq!(
            format_rate_with_units(2048, "KB/s", "MB/s", "GB/s"),
            "2.00KB/s"
        );
        assert_eq!(
            format_rate_with_units(1_572_864, "KB/s", "MB/s", "GB/s"),
            "1.50MB/s"
        );
    }

    #[test]
    fn duration_formats_compactly() {
        assert_eq!(format_duration_compact(0, false), "0s");
        assert_eq!(format_duration_compact(42, false), "42s");
        assert_eq!(format_duration_compact(900, false), "15m");
        assert_eq!(format_duration_compact(65, true), "1m05s");
        assert_eq!(format_duration_compact(3900, false), "1h05m");
        assert_eq!(format_duration_compact(93_600, true), "1d02h");

        assert_ne!(duration_display_key(59, false), duration_display_key(60, false));
        assert_eq!(duration_display_key(61, false), duration_display_key(119, false));
        assert_ne!(duration_display_key(61, true), duration_display_key(62, true));
        assert_eq!(duration_display_key(3605, true), duration_display_key(3659, true));
    }
}
