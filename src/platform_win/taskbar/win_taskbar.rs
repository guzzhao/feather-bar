use std::mem::zeroed;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cpui::Waker;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetParent, GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetTimer, SetWindowPos, TranslateMessage, CS_DBLCLKS, CS_HREDRAW,
    CS_VREDRAW, HTCLIENT, HTTRANSPARENT, HWND_TOP, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE,
    SWP_NOSIZE, WM_APP, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

use super::super::{
    apply_themed_window_icon, is_system_light_taskbar, show_context_menu_for_hwnd, to_wide_z,
    window_dpi_scale, PlatformActions,
};
use super::attach::{find_shell_tray, maintain_taskbar_attachment, sample_taskbar_bg};
use super::render::{paint_taskbar_bar, update_layered_bar, CachedDib};
use crate::config::AppConfig;

pub const WM_TASKBAR_UPDATE: u32 = WM_APP + 10;
pub const WM_TASKBAR_DESTROY: u32 = WM_APP + 11;
const WM_DISPLAYCHANGE_MSG: u32 = 0x007E;
const WM_DPICHANGED_MSG: u32 = 0x02E0;
const TIMER_MAINTAIN_ID: usize = 1;
const TIMER_ACTIVE_MS: u32 = 250;
const TIMER_IDLE_MS: u32 = 2000;

pub struct TaskbarInner {
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    pub cfg: AppConfig,
}

pub struct TaskbarSharedState {
    pub inner: Mutex<TaskbarInner>,
}

impl TaskbarSharedState {
    pub fn new(cfg: &AppConfig) -> Self {
        Self {
            inner: Mutex::new(TaskbarInner {
                pixels: Vec::new(),
                width: 0,
                height: 0,
                cfg: cfg.clone(),
            }),
        }
    }
}

pub(super) struct TaskbarCtx {
    pub shared: Arc<TaskbarSharedState>,
    pub actions: Arc<PlatformActions>,
    pub waker: Waker,
    pub shell_tray_raw: isize,
    pub attach_attempted_tray_raw: isize,
    pub last_w: i32,
    pub last_h: i32,
    pub last_x: i32,
    pub last_y: i32,
    pub dragging: bool,
    pub drag_start_cursor_x: i32,
    pub drag_start_offset_px: i32,
    pub current_x_px: i32,
    pub cached_bg: (u8, u8, u8),
    pub bg_ticks: u32,
    pub dib_buf: Vec<u32>,
    pub cached_dib: CachedDib,
    pub layered_ulw: bool,
    pub timer_interval_ms: u32,
}

impl TaskbarCtx {
    pub(super) fn shell_tray(&self) -> HWND {
        self.shell_tray_raw as HWND
    }
}

fn sync_maintain_timer(hwnd: HWND, ctx: &mut TaskbarCtx, desired_ms: u32) {
    if ctx.timer_interval_ms != desired_ms {
        ctx.timer_interval_ms = desired_ms;
        unsafe {
            SetTimer(hwnd, TIMER_MAINTAIN_ID, desired_ms, None);
        }
    }
}

static TASKBAR_CTX: OnceLock<Mutex<TaskbarCtx>> = OnceLock::new();
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        if let Some(ctx_mutex) = TASKBAR_CTX.get() {
            if let Ok(mut ctx) = ctx_mutex.lock() {
                ctx.shell_tray_raw = 0;
                maintain_taskbar_attachment(hwnd, &mut ctx, true);
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
        return 0;
    }

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    paint_taskbar_bar(hwnd, &mut ctx);
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TASKBAR_UPDATE => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    maintain_taskbar_attachment(hwnd, &mut ctx, false);
                    if !update_layered_bar(hwnd, &mut ctx) {
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                }
            }
            0
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE_MSG | WM_DPICHANGED_MSG => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    ctx.cached_bg = sample_taskbar_bg(hwnd, ctx.shell_tray());
                    maintain_taskbar_attachment(hwnd, &mut ctx, true);
                    if !update_layered_bar(hwnd, &mut ctx) {
                        InvalidateRect(hwnd, null_mut(), 0);
                    }
                    sync_maintain_timer(hwnd, &mut ctx, TIMER_ACTIVE_MS);
                }
            }
            0
        }
        WM_TIMER => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    ctx.bg_ticks = ctx.bg_ticks.wrapping_add(1);
                    let raised = maintain_taskbar_attachment(hwnd, &mut ctx, false);
                    if raised {
                        if !update_layered_bar(hwnd, &mut ctx) {
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                        sync_maintain_timer(hwnd, &mut ctx, TIMER_ACTIVE_MS);
                    } else if !ctx.layered_ulw && ctx.bg_ticks.is_multiple_of(8) {
                        let new_bg = sample_taskbar_bg(hwnd, ctx.shell_tray());
                        if new_bg != ctx.cached_bg {
                            ctx.cached_bg = new_bg;
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                        sync_maintain_timer(hwnd, &mut ctx, TIMER_ACTIVE_MS);
                    } else if ctx.layered_ulw && ctx.shell_tray_raw != 0 {
                        sync_maintain_timer(hwnd, &mut ctx, TIMER_IDLE_MS);
                    }
                }
            }
            0
        }
        WM_NCHITTEST => {
            let through = TASKBAR_CTX
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|c| c.shared.inner.lock().ok().map(|g| g.cfg.mouse_through))
                .unwrap_or(false);
            if through {
                HTTRANSPARENT as LRESULT
            } else {
                HTCLIENT as LRESULT
            }
        }
        WM_LBUTTONDOWN => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    let (locked, through) = ctx
                        .shared
                        .inner
                        .lock()
                        .map(|g| (g.cfg.lock_position, g.cfg.mouse_through))
                        .unwrap_or((false, false));
                    if !locked && !through {
                        let mut pt: POINT = zeroed();
                        GetCursorPos(&mut pt);
                        ctx.dragging = true;
                        ctx.drag_start_cursor_x = pt.x;
                        ctx.drag_start_offset_px = ctx.current_x_px;
                        SetCapture(hwnd);
                    }
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    if ctx.dragging {
                        let mut pt: POINT = zeroed();
                        GetCursorPos(&mut pt);
                        let tray = ctx.shell_tray();
                        let mut tray_rect: RECT = zeroed();
                        let tray_w = if !tray.is_null()
                            && GetWindowRect(tray, &mut tray_rect) != 0
                        {
                            (tray_rect.right - tray_rect.left).max(1)
                        } else {
                            1920
                        };
                        let max_x = (tray_w - ctx.last_w).max(0);
                        let next_x = (ctx.drag_start_offset_px + (pt.x - ctx.drag_start_cursor_x))
                            .clamp(0, max_x);
                        if next_x != ctx.current_x_px {
                            ctx.current_x_px = next_x;
                            let is_child = !tray.is_null() && GetParent(hwnd) == tray;
                            let target_x = if is_child {
                                next_x
                            } else {
                                tray_rect.left + next_x
                            };
                            ctx.last_x = target_x;
                            SetWindowPos(
                                hwnd,
                                if is_child { HWND_TOP } else { HWND_TOPMOST },
                                target_x,
                                ctx.last_y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                if let Ok(mut ctx) = ctx_mutex.lock() {
                    if ctx.dragging {
                        ctx.dragging = false;
                        ReleaseCapture();
                        let tray = ctx.shell_tray();
                        let scale = if !tray.is_null() {
                            window_dpi_scale(tray).max(1.0)
                        } else {
                            1.0
                        };
                        let logical_x = (ctx.current_x_px as f32 / scale).round() as i32;
                        if let Ok(mut g) = ctx.shared.inner.lock() {
                            g.cfg.taskbar_offset_x = logical_x;
                        }
                        if let Ok(mut out) = ctx.actions.new_taskbar_offset_x.lock() {
                            *out = Some(logical_x);
                        }
                        if !ctx.layered_ulw {
                            ctx.cached_bg = sample_taskbar_bg(hwnd, tray);
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                        ctx.waker.wake();
                    }
                }
            }
            0
        }
        WM_RBUTTONUP => {
            if let Some(ctx_mutex) = TASKBAR_CTX.get() {
                let snapshot = ctx_mutex
                    .lock()
                    .ok()
                    .and_then(|c| c.shared.inner.lock().ok().map(|g| g.cfg.clone()));
                if let Some(cfg) = snapshot {
                    if !cfg.mouse_through {
                        if let Some(cmd) = show_context_menu_for_hwnd(hwnd, &cfg) {
                            if let Ok(ctx) = ctx_mutex.lock() {
                                if let Ok(mut pending) = ctx.actions.pending_menu_cmd.lock() {
                                    *pending = Some(cmd);
                                }
                                ctx.waker.wake();
                            }
                        }
                    }
                }
            }
            0
        }
        WM_TASKBAR_DESTROY => {
            KillTimer(hwnd, TIMER_MAINTAIN_ID);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_MAINTAIN_ID);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_taskbar_loop(
    shared: Arc<TaskbarSharedState>,
    hwnd_out: Arc<AtomicIsize>,
    actions: Arc<PlatformActions>,
    waker: Waker,
) {
    let taskbar_created_msg = unsafe {
        let name = to_wide_z("TaskbarCreated");
        RegisterWindowMessageW(name.as_ptr())
    };
    TASKBAR_CREATED_MSG.store(taskbar_created_msg, Ordering::Relaxed);
    let init_bg = if is_system_light_taskbar() {
        (238, 244, 249)
    } else {
        (28, 28, 28)
    };
    let _ = TASKBAR_CTX.set(Mutex::new(TaskbarCtx {
        shared,
        actions,
        waker,
        shell_tray_raw: find_shell_tray() as isize,
        attach_attempted_tray_raw: 0,
        last_w: 0,
        last_h: 0,
        last_x: 0,
        last_y: 0,
        dragging: false,
        drag_start_cursor_x: 0,
        drag_start_offset_px: 0,
        current_x_px: 12,
        cached_bg: init_bg,
        bg_ticks: 0,
        dib_buf: Vec::new(),
        cached_dib: CachedDib::default(),
        layered_ulw: false,
        timer_interval_ms: TIMER_ACTIVE_MS,
    }));

    unsafe {
        let tray = find_shell_tray();
        let target_dpi_ctx = if !tray.is_null() {
            let c = GetWindowDpiAwarenessContext(tray);
            if c.is_null() {
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
            } else {
                c
            }
        } else {
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
        };
        SetThreadDpiAwarenessContext(target_dpi_ctx);

        let hinst = GetModuleHandleW(null_mut());
        let class_name = to_wide_z("FeatherBarTaskbarClass");
        let title = to_wide_z("FeatherBarTaskbar");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: super::super::load_app_icon(0, 0),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null_mut(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        // 先以顶级 WS_POPUP (hWndParent = NULL) 创建，再跨进程 SetParent 到 Shell_TrayWnd
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_CLIPSIBLINGS,
            -32000,
            -32000,
            250,
            40,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        let init_theme = TASKBAR_CTX
            .get()
            .and_then(|m| m.lock().ok())
            .and_then(|c| c.shared.inner.lock().ok().map(|g| g.cfg.app_icon_theme))
            .unwrap_or_default();
        apply_themed_window_icon(hwnd, init_theme);
        hwnd_out.store(hwnd as isize, Ordering::SeqCst);

        if let Some(ctx_mutex) = TASKBAR_CTX.get() {
            if let Ok(mut ctx) = ctx_mutex.lock() {
                maintain_taskbar_attachment(hwnd, &mut ctx, true);
            }
        }
        InvalidateRect(hwnd, null_mut(), 0);
        SetTimer(hwnd, TIMER_MAINTAIN_ID, TIMER_ACTIVE_MS, None);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
