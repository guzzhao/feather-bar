use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{find_own_window_by_title, FRAME_EX_STYLE_MASK, FRAME_STYLE_MASK};

#[cfg(target_os = "windows")]
static CACHED_SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);
#[cfg(target_os = "windows")]
static SETTINGS_STYLE_APPLIED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "windows")]
fn resolve_window_hwnd(title: &str) -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
    let cached = CACHED_SETTINGS_HWND.load(Ordering::Relaxed) as windows_sys::Win32::Foundation::HWND;
    if !cached.is_null() && unsafe { IsWindow(cached) } != 0 {
        return cached;
    }
    let found = find_own_window_by_title(title);
    if !found.is_null() {
        CACHED_SETTINGS_HWND.store(found as isize, Ordering::Relaxed);
    } else {
        CACHED_SETTINGS_HWND.store(0, Ordering::Relaxed);
    }
    found
}

/// 将 cpui 隐藏宿主窗口设为无边框 0% 透明 1x1 工具窗口（仅承载设置页、详情弹窗与事件循环）
#[cfg(target_os = "windows")]
pub fn hide_host_main_window(title: &str, icon_theme: crate::config::AppIconTheme) -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, IsWindowVisible, SetLayeredWindowAttributes, SetWindowLongPtrW,
        SetWindowPos, GWL_EXSTYLE, GWL_STYLE, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOZORDER, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        WS_POPUP, WS_VISIBLE,
    };

    let hwnd = find_own_window_by_title(title);
    if hwnd.is_null() || unsafe { IsWindowVisible(hwnd) } == 0 {
        return false;
    }

    unsafe {
        let old_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            (old_style & !FRAME_STYLE_MASK) | (WS_POPUP | WS_VISIBLE) as isize,
        );

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            (ex_style & !FRAME_EX_STYLE_MASK)
                | (WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)
                    as isize,
        );
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            1,
            1,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
    super::apply_themed_window_icon(hwnd, icon_theme);
    true
}

#[cfg(not(target_os = "windows"))]
pub fn hide_host_main_window(_title: &str, _icon_theme: crate::config::AppIconTheme) -> bool {
    true
}

/// 去掉设置窗口的原生标题栏，保留圆角/任务栏可见性（仅在窗口可见后生效，防止被 winit 覆盖）
#[cfg(target_os = "windows")]
pub fn apply_settings_window_style(title: &str, icon_theme: crate::config::AppIconTheme) -> bool {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, IsWindowVisible, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
        GWL_STYLE, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_BORDER, WS_CAPTION,
        WS_DLGFRAME, WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_THICKFRAME,
        WS_VISIBLE,
    };

    let hwnd = resolve_window_hwnd(title);
    if hwnd.is_null() || unsafe { IsWindowVisible(hwnd) } == 0 {
        return false;
    }

    if SETTINGS_STYLE_APPLIED.load(Ordering::Relaxed) {
        return true;
    }

    type DwmSetAttr = unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;
    static DWM_SET_ATTR: OnceLock<Option<usize>> = OnceLock::new();

    unsafe {
        let old_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let check_mask = (WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME) as isize;
        if (old_style & check_mask) != 0 || (old_style & WS_POPUP as isize) == 0 {
            SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                (old_style & !FRAME_STYLE_MASK)
                    | (WS_POPUP | WS_VISIBLE | WS_MINIMIZEBOX | WS_MAXIMIZEBOX) as isize,
            );

            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let cleaned_ex = ex_style & !(FRAME_EX_STYLE_MASK & !(WS_EX_APPWINDOW as isize));
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, cleaned_ex | WS_EX_APPWINDOW as isize);

            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );

            // Windows 11 原生圆角与阴影 (DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2)
            let proc_addr = *DWM_SET_ATTR.get_or_init(|| {
                let dwm = LoadLibraryA(c"dwmapi.dll".as_ptr() as *const u8);
                if dwm.is_null() {
                    return None;
                }
                GetProcAddress(dwm, c"DwmSetWindowAttribute".as_ptr() as *const u8)
                    .map(|p| p as usize)
            });
            if let Some(addr) = proc_addr {
                let func: DwmSetAttr = std::mem::transmute(addr);
                let pref: u32 = 2;
                func(
                    hwnd,
                    33,
                    &pref as *const u32 as *const c_void,
                    size_of::<u32>() as u32,
                );
            }
        }
    }
    super::apply_themed_window_icon(hwnd, icon_theme);
    SETTINGS_STYLE_APPLIED.store(true, Ordering::Relaxed);
    true
}

#[cfg(not(target_os = "windows"))]
pub fn apply_settings_window_style(_title: &str, _icon_theme: crate::config::AppIconTheme) -> bool {
    true
}

#[cfg(target_os = "windows")]
pub fn is_window_open_and_visible(title: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let hwnd = resolve_window_hwnd(title);
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } != 0
}

#[cfg(not(target_os = "windows"))]
pub fn is_window_open_and_visible(_title: &str) -> bool {
    false
}

/// 强制将指定窗口带到所有窗口最前并激活焦点（解决托盘唤醒窗口沉底问题）
#[cfg(target_os = "windows")]
pub fn bring_window_to_front(title: &str) -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE,
        SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW,
    };

    let hwnd = resolve_window_hwnd(title);
    if hwnd.is_null() {
        return false;
    }

    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }

        let fg = GetForegroundWindow();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, null_mut())
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;

        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        SetForegroundWindow(hwnd);
        BringWindowToTop(hwnd);

        if attached {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
    true
}

#[cfg(not(target_os = "windows"))]
pub fn bring_window_to_front(_title: &str) -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeEdge {
    Right,
    Bottom,
    BottomRight,
}

#[cfg(target_os = "windows")]
fn run_nc_drag(title: &str, hit_test: u32) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, VK_LBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PostMessageW, SendMessageW, WM_LBUTTONUP, WM_NCLBUTTONDOWN,
    };
    let hwnd = resolve_window_hwnd(title);
    if !hwnd.is_null() {
        unsafe {
            if (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) == 0 {
                return;
            }
            ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, hit_test as _, 0);
            PostMessageW(hwnd, WM_LBUTTONUP, 0, 0);
        }
    }
}

/// 触发无边框窗口原生拖拽移动，并在拖拽结束后补发 WM_LBUTTONUP 防止 UI 框架卡住按下状态
#[cfg(target_os = "windows")]
pub fn start_window_drag(title: &str) {
    run_nc_drag(
        title,
        windows_sys::Win32::UI::WindowsAndMessaging::HTCAPTION,
    );
}

#[cfg(not(target_os = "windows"))]
pub fn start_window_drag(_title: &str) {}

/// 触发无边框窗口边缘/角点原生缩放
#[cfg(target_os = "windows")]
pub fn start_window_resize(title: &str, edge: ResizeEdge) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{HTBOTTOM, HTBOTTOMRIGHT, HTRIGHT};
    let ht = match edge {
        ResizeEdge::Right => HTRIGHT,
        ResizeEdge::Bottom => HTBOTTOM,
        ResizeEdge::BottomRight => HTBOTTOMRIGHT,
    };
    run_nc_drag(title, ht);
}

#[cfg(not(target_os = "windows"))]
pub fn start_window_resize(_title: &str, _edge: ResizeEdge) {}

#[cfg(target_os = "windows")]
static SAVED_NORMAL_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

pub fn is_window_maximized() -> bool {
    #[cfg(target_os = "windows")]
    {
        SAVED_NORMAL_RECT
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// 在工作区最大化与原尺寸之间切换（不遮挡 Windows 任务栏）
#[cfg(target_os = "windows")]
pub fn toggle_maximize_window(title: &str) {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
    };

    let hwnd = resolve_window_hwnd(title);
    if hwnd.is_null() {
        return;
    }

    let Ok(mut saved) = SAVED_NORMAL_RECT.lock() else {
        return;
    };

    unsafe {
        if let Some((x, y, w, h)) = saved.take() {
            SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        } else {
            let mut wr: RECT = zeroed();
            if GetWindowRect(hwnd, &mut wr) != 0 {
                *saved = Some((wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top));
            }
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                let rc = mi.rcWork;
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    rc.left,
                    rc.top,
                    (rc.right - rc.left).max(400),
                    (rc.bottom - rc.top).max(300),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn toggle_maximize_window(_title: &str) {}

pub fn reset_saved_window_rect() {
    #[cfg(target_os = "windows")]
    {
        CACHED_SETTINGS_HWND.store(0, Ordering::Relaxed);
        SETTINGS_STYLE_APPLIED.store(false, Ordering::Relaxed);
        if let Ok(mut saved) = SAVED_NORMAL_RECT.lock() {
            *saved = None;
        }
    }
}

/// 最小化指定窗口
#[cfg(target_os = "windows")]
pub fn minimize_window(title: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_MINIMIZE};
    let hwnd = resolve_window_hwnd(title);
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn minimize_window(_title: &str) {}
