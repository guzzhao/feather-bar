use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

mod app_icon;
mod instance;
mod system;
mod taskbar;
mod tray;
mod window_ops;

pub use app_icon::{app_icon_bitmap, refresh_app_window_icons};
#[cfg(target_os = "windows")]
pub(crate) use app_icon::{apply_themed_window_icon, is_system_light_taskbar, OwnedIcon};
pub use instance::{
    claim_single_instance, create_open_settings_event, signal_open_settings,
    spawn_open_settings_listener,
};
#[cfg(target_os = "windows")]
pub(crate) use system::show_context_menu_for_hwnd;
pub use system::set_auto_start;
pub use taskbar::TaskbarBarController;
pub use tray::TrayController;
pub use window_ops::{
    apply_settings_window_style, bring_window_to_front, hide_host_main_window,
    is_window_maximized, is_window_open_and_visible, minimize_window, reset_saved_window_rect,
    start_window_drag, start_window_resize, toggle_maximize_window, ResizeEdge,
};

/// 原生右键菜单命令
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuCmd {
    OpenSettings,
    ToggleLock,
    EnableMouseThrough,
    Quit,
}

/// 托盘或任务栏条触发的全局动作
#[derive(Default)]
pub struct PlatformActions {
    pub disable_mouse_through: AtomicBool,
    pub open_settings: AtomicBool,
    pub toggle_auto_start: AtomicBool,
    /// 供托盘菜单绘制勾选状态。
    pub auto_start: AtomicBool,
    pub quit_app: AtomicBool,
    pub pending_menu_cmd: Mutex<Option<ContextMenuCmd>>,
    pub new_taskbar_offset_x: Mutex<Option<i32>>,
}

#[cfg(target_os = "windows")]
pub(crate) fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
pub(crate) const FRAME_STYLE_MASK: isize = (windows_sys::Win32::UI::WindowsAndMessaging::WS_CAPTION
    | windows_sys::Win32::UI::WindowsAndMessaging::WS_THICKFRAME
    | windows_sys::Win32::UI::WindowsAndMessaging::WS_MINIMIZEBOX
    | windows_sys::Win32::UI::WindowsAndMessaging::WS_MAXIMIZEBOX
    | windows_sys::Win32::UI::WindowsAndMessaging::WS_SYSMENU
    | windows_sys::Win32::UI::WindowsAndMessaging::WS_BORDER
    | windows_sys::Win32::UI::WindowsAndMessaging::WS_DLGFRAME)
    as isize;

#[cfg(target_os = "windows")]
pub(crate) const FRAME_EX_STYLE_MASK: isize =
    (windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_DLGMODALFRAME
        | windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_WINDOWEDGE
        | windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_CLIENTEDGE
        | windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_STATICEDGE
        | windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_APPWINDOW) as isize;

#[cfg(target_os = "windows")]
pub(crate) fn find_own_window_by_title(title: &str) -> windows_sys::Win32::Foundation::HWND {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    struct SearchCtx {
        target_pid: u32,
        target_title: Vec<u16>,
        found: HWND,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut SearchCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != ctx.target_pid {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 && buf[..len as usize] == ctx.target_title[..] {
            ctx.found = hwnd;
            return 0;
        }
        1
    }

    let mut ctx = SearchCtx {
        target_pid: unsafe { GetCurrentProcessId() },
        target_title: title.encode_utf16().collect(),
        found: null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_proc), &mut ctx as *mut SearchCtx as LPARAM);
    }
    ctx.found
}

#[cfg(target_os = "windows")]
pub(crate) fn load_app_icon(
    cx: i32,
    cy: i32,
) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadIconW, LoadImageW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LR_DEFAULTSIZE,
        LR_SHARED,
    };

    unsafe {
        let hinst = GetModuleHandleW(null_mut());
        let flags = if cx <= 0 || cy <= 0 {
            LR_DEFAULTSIZE | LR_SHARED
        } else {
            LR_DEFAULTCOLOR | LR_SHARED
        };
        let icon = LoadImageW(
            hinst,
            std::ptr::without_provenance::<u16>(1),
            IMAGE_ICON,
            cx.max(0),
            cy.max(0),
            flags,
        );
        if !icon.is_null() {
            icon as _
        } else {
            LoadIconW(null_mut(), IDI_APPLICATION)
        }
    }
}

#[cfg(target_os = "windows")]
static MEMORY_TRIM_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 取消待执行的内存整理（例如设置窗口被重新打开时）
pub fn cancel_deferred_memory_trim() {
    #[cfg(target_os = "windows")]
    {
        MEMORY_TRIM_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 在窗口完成销毁后延迟整理堆与工作集，释放设置页关闭后的闲置物理内存
pub fn schedule_memory_trim(settings_title: &'static str) {
    #[cfg(target_os = "windows")]
    {
        let gen = MEMORY_TRIM_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(180));
            if MEMORY_TRIM_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen
                || is_window_open_and_visible(settings_title)
            {
                return;
            }
            unsafe {
                use windows_sys::Win32::Foundation::HANDLE;
                use windows_sys::Win32::System::Memory::{GetProcessHeaps, HeapCompact};
                use windows_sys::Win32::System::Threading::{
                    GetCurrentProcess, SetProcessWorkingSetSize,
                };

                let count = GetProcessHeaps(0, std::ptr::null_mut());
                if count > 0 {
                    let mut heaps: Vec<HANDLE> = vec![std::ptr::null_mut(); count as usize];
                    let actual = GetProcessHeaps(count, heaps.as_mut_ptr());
                    for &h in heaps.iter().take(actual as usize) {
                        if !h.is_null() {
                            HeapCompact(h, 0);
                        }
                    }
                }
                SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
            }
        });
    }
    #[cfg(not(target_os = "windows"))]
    let _ = settings_title;
}

#[cfg(target_os = "windows")]
pub(crate) fn window_dpi_scale(hwnd: windows_sys::Win32::Foundation::HWND) -> f32 {
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}
