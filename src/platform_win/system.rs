#[cfg(target_os = "windows")]
use super::{to_wide_z, ContextMenuCmd};
#[cfg(target_os = "windows")]
use crate::config::AppConfig;

/// 弹出原生 Win32 右键菜单
#[cfg(target_os = "windows")]
pub(crate) fn show_context_menu_for_hwnd(
    hwnd: windows_sys::Win32::Foundation::HWND,
    cfg: &AppConfig,
) -> Option<ContextMenuCmd> {
    use std::mem::zeroed;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, PostMessageW, SetForegroundWindow,
        TrackPopupMenu, MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
        TPM_NONOTIFY, TPM_RETURNCMD, WM_NULL,
    };

    if hwnd.is_null() {
        return None;
    }

    const ID_SETTINGS: usize = 2;
    const ID_LOCK: usize = 3;
    const ID_THROUGH: usize = 4;
    const ID_QUIT: usize = 5;

    unsafe {
        let menu = CreatePopupMenu();
        let append = |id: usize, text: &str, checked: bool| {
            let wide = to_wide_z(text);
            let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
            AppendMenuW(menu, flags, id, wide.as_ptr());
        };

        append(ID_SETTINGS, "打开设置", false);
        AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
        append(ID_LOCK, "锁定位置", cfg.lock_position);
        append(ID_THROUGH, "鼠标穿透", false);
        AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
        append(ID_QUIT, "退出", false);

        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null_mut(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match cmd as usize {
            ID_SETTINGS => Some(ContextMenuCmd::OpenSettings),
            ID_LOCK => Some(ContextMenuCmd::ToggleLock),
            ID_THROUGH => Some(ContextMenuCmd::EnableMouseThrough),
            ID_QUIT => Some(ContextMenuCmd::Quit),
            _ => None,
        }
    }
}

/// 写入或移除当前用户的 Windows 开机自启注册表项
#[cfg(target_os = "windows")]
pub fn set_auto_start(enabled: bool) {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_WRITE, REG_SZ,
    };

    let subkey = to_wide_z("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value_name = to_wide_z("FeatherBar");

    let mut hkey: HKEY = null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey) };
    if status != 0 || hkey.is_null() {
        return;
    }

    unsafe {
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                // --autostart 让开机启动保持静默，不弹出设置页。
                let wide = to_wide_z(&format!("\"{}\" --autostart", exe.display()));
                RegSetValueExW(
                    hkey,
                    value_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide.as_ptr() as *const u8,
                    (wide.len() * 2) as u32,
                );
            }
        } else {
            RegDeleteValueW(hkey, value_name.as_ptr());
        }
        RegCloseKey(hkey);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn set_auto_start(_enabled: bool) {}
