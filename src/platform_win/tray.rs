use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

use cpui::Waker;

use super::PlatformActions;
use crate::config::AppIconTheme;

/// 系统托盘管理器（支持动态隐藏/显示、图标黑白切换，以及托盘右键菜单）
pub struct TrayController {
    visible: Arc<AtomicBool>,
    icon_theme: Arc<AtomicU8>,
    #[cfg(target_os = "windows")]
    hwnd_raw: Arc<std::sync::atomic::AtomicIsize>,
}

impl TrayController {
    pub fn spawn(
        initial_visible: bool,
        initial_theme: AppIconTheme,
        actions: Arc<PlatformActions>,
        waker: Waker,
    ) -> Self {
        let visible = Arc::new(AtomicBool::new(initial_visible));
        let icon_theme = Arc::new(AtomicU8::new(initial_theme.to_u8()));
        #[cfg(target_os = "windows")]
        let hwnd_raw = Arc::new(std::sync::atomic::AtomicIsize::new(0));

        #[cfg(target_os = "windows")]
        {
            let vis_clone = Arc::clone(&visible);
            let theme_clone = Arc::clone(&icon_theme);
            let hwnd_clone = Arc::clone(&hwnd_raw);
            std::thread::spawn(move || {
                win_tray::run_tray_loop(vis_clone, theme_clone, hwnd_clone, actions, waker);
            });
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (actions, waker);

        Self {
            visible,
            icon_theme,
            #[cfg(target_os = "windows")]
            hwnd_raw,
        }
    }

    pub fn set_visible(&self, show: bool) {
        let prev = self.visible.swap(show, Ordering::SeqCst);
        if prev == show {
            return;
        }
        #[cfg(target_os = "windows")]
        self.post_msg(win_tray::WM_TRAY_SYNC, if show { 1 } else { 0 });
    }

    pub fn set_icon_theme(&self, theme: AppIconTheme) {
        let code = theme.to_u8();
        let prev = self.icon_theme.swap(code, Ordering::SeqCst);
        if prev == code {
            return;
        }
        #[cfg(target_os = "windows")]
        self.post_msg(win_tray::WM_TRAY_SYNC_ICON, code as usize);
    }

    #[cfg(target_os = "windows")]
    fn post_msg(&self, msg: u32, wparam: usize) {
        let hwnd_val = self.hwnd_raw.load(Ordering::SeqCst);
        if hwnd_val != 0 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd_val as _,
                    msg,
                    wparam,
                    0,
                );
            }
        }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        {
            let hwnd_val = self.hwnd_raw.swap(0, Ordering::SeqCst);
            if hwnd_val != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        hwnd_val as _,
                        win_tray::WM_TRAY_DESTROY,
                        0,
                        0,
                    );
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win_tray {
    use super::super::{to_wide_z, OwnedIcon};
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use std::sync::atomic::AtomicIsize;
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
        DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
        PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
        TranslateMessage, HICON, MF_CHECKED, MF_STRING, MSG, SM_CXSMICON, SM_CYSMICON,
        TPM_BOTTOMALIGN,
        TPM_LEFTALIGN, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL,
        WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW,
    };

    const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
    pub const WM_TRAY_SYNC: u32 = WM_APP + 2;
    pub const WM_TRAY_DESTROY: u32 = WM_APP + 3;
    pub const WM_TRAY_SYNC_ICON: u32 = WM_APP + 4;
    const CMD_DISABLE_THROUGH: usize = 1001;
    const CMD_OPEN_SETTINGS: usize = 1002;
    const CMD_QUIT: usize = 1003;
    const CMD_TOGGLE_AUTOSTART: usize = 1004;

    struct TrayRuntime {
        visible: bool,
        theme: AppIconTheme,
        icon: OwnedIcon,
    }

    static TRAY_CTX: OnceLock<(Arc<PlatformActions>, Waker)> = OnceLock::new();
    static TRAY_RUNTIME: OnceLock<Mutex<TrayRuntime>> = OnceLock::new();

    fn build_nid(hwnd: HWND, hicon: HICON) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_CALLBACK;
        nid.hIcon = hicon;
        let tip = to_wide_z("FeatherBar");
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        nid
    }

    fn make_tray_icon(theme: AppIconTheme) -> OwnedIcon {
        let (cx, cy) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) };
        OwnedIcon::create(cx, cy, theme)
    }

    unsafe fn apply_tray_state(
        hwnd: HWND,
        new_vis: Option<bool>,
        new_theme: Option<AppIconTheme>,
        force_rebuild: bool,
    ) {
        let Some(rt_lock) = TRAY_RUNTIME.get() else {
            return;
        };
        let Ok(mut rt) = rt_lock.lock() else {
            return;
        };

        let prev_vis = rt.visible;
        if let Some(v) = new_vis {
            rt.visible = v;
        }
        let theme_changed = new_theme.is_some_and(|t| t != rt.theme);
        if let Some(t) = new_theme {
            rt.theme = t;
        }

        if rt.visible && (force_rebuild || theme_changed || rt.icon.handle().is_null()) {
            rt.icon = make_tray_icon(rt.theme);
        }

        let nid = build_nid(hwnd, rt.icon.handle());
        if let Some(v) = new_vis {
            if v {
                Shell_NotifyIconW(NIM_ADD, &nid);
            } else if prev_vis {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        } else if rt.visible {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY_SYNC => {
                apply_tray_state(hwnd, Some(wparam != 0), None, false);
                0
            }
            WM_TRAY_SYNC_ICON => {
                let theme = AppIconTheme::from_u8(wparam as u8);
                apply_tray_state(hwnd, None, Some(theme), true);
                0
            }
            WM_SETTINGCHANGE => {
                let is_auto = TRAY_RUNTIME
                    .get()
                    .and_then(|m| m.lock().ok())
                    .is_some_and(|rt| rt.theme == AppIconTheme::Auto);
                if is_auto {
                    apply_tray_state(hwnd, None, None, true);
                }
                0
            }
            WM_TRAY_DESTROY => {
                let nid = build_nid(hwnd, null_mut());
                Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                if let Some(rt_lock) = TRAY_RUNTIME.get() {
                    if let Ok(mut rt) = rt_lock.lock() {
                        rt.icon = OwnedIcon::empty();
                    }
                }
                PostQuitMessage(0);
                0
            }
            WM_TRAY_CALLBACK if matches!(lparam as u32, WM_LBUTTONUP | WM_LBUTTONDBLCLK) => {
                if let Some((actions, waker)) = TRAY_CTX.get() {
                    actions.open_settings.store(true, Ordering::Relaxed);
                    waker.wake();
                }
                0
            }
            WM_TRAY_CALLBACK if lparam as u32 == WM_RBUTTONUP => {
                let menu = CreatePopupMenu();
                let s1 = to_wide_z("取消鼠标穿透");
                let s2 = to_wide_z("开机启动");
                let s3 = to_wide_z("打开设置");
                let s4 = to_wide_z("退出 FeatherBar");
                let auto_start = TRAY_CTX
                    .get()
                    .is_some_and(|(actions, _)| actions.auto_start.load(Ordering::Relaxed));
                AppendMenuW(menu, MF_STRING, CMD_DISABLE_THROUGH, s1.as_ptr());
                AppendMenuW(
                    menu,
                    MF_STRING | if auto_start { MF_CHECKED } else { 0 },
                    CMD_TOGGLE_AUTOSTART,
                    s2.as_ptr(),
                );
                AppendMenuW(menu, MF_STRING, CMD_OPEN_SETTINGS, s3.as_ptr());
                AppendMenuW(menu, MF_STRING, CMD_QUIT, s4.as_ptr());

                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                TrackPopupMenu(
                    menu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    null_mut(),
                );
                PostMessageW(hwnd, WM_NULL, 0, 0);
                DestroyMenu(menu);
                0
            }
            WM_COMMAND => {
                if let Some((actions, waker)) = TRAY_CTX.get() {
                    match wparam & 0xFFFF {
                        CMD_DISABLE_THROUGH => {
                            actions.disable_mouse_through.store(true, Ordering::Relaxed)
                        }
                        CMD_TOGGLE_AUTOSTART => {
                            actions.toggle_auto_start.store(true, Ordering::Relaxed)
                        }
                        CMD_OPEN_SETTINGS => actions.open_settings.store(true, Ordering::Relaxed),
                        CMD_QUIT => actions.quit_app.store(true, Ordering::Relaxed),
                        _ => {}
                    }
                    waker.wake();
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn run_tray_loop(
        visible: Arc<AtomicBool>,
        icon_theme: Arc<AtomicU8>,
        hwnd_out: Arc<AtomicIsize>,
        actions: Arc<PlatformActions>,
        waker: Waker,
    ) {
        let _ = TRAY_CTX.set((actions, waker));
        let init_vis = visible.load(Ordering::SeqCst);
        let init_theme = AppIconTheme::from_u8(icon_theme.load(Ordering::SeqCst));
        let _ = TRAY_RUNTIME.set(Mutex::new(TrayRuntime {
            visible: init_vis,
            theme: init_theme,
            icon: OwnedIcon::empty(),
        }));

        unsafe {
            let hinst = GetModuleHandleW(null_mut());
            let class_name = to_wide_z("FeatherBarTrayClass");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: super::super::load_app_icon(0, 0),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null_mut(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinst,
                null_mut(),
            );
            if hwnd.is_null() {
                return;
            }
            hwnd_out.store(hwnd as isize, Ordering::SeqCst);

            if init_vis {
                apply_tray_state(hwnd, Some(true), Some(init_theme), true);
            }

            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
