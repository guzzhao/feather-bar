use cpui::Bitmap;

use crate::config::AppIconTheme;

#[cfg(target_os = "windows")]
pub(crate) fn is_system_light_taskbar() -> bool {
    use std::mem::size_of;
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    };

    let subkey = super::to_wide_z("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val_name = super::to_wide_z("SystemUsesLightTheme");
    let mut hkey: HKEY = null_mut();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status != 0 || hkey.is_null() {
        return false;
    }
    let mut val: u32 = 0;
    let mut val_type: u32 = 0;
    let mut val_size: u32 = size_of::<u32>() as u32;
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            null_mut(),
            &mut val_type,
            &mut val as *mut u32 as *mut u8,
            &mut val_size,
        )
    };
    unsafe { RegCloseKey(hkey) };
    ok == 0 && val_type == REG_DWORD && val != 0
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn is_system_light_taskbar() -> bool {
    false
}

pub fn resolve_icon_rgb(theme: AppIconTheme) -> [u8; 3] {
    match theme {
        AppIconTheme::Black => [18, 18, 22],
        AppIconTheme::White => [255, 255, 255],
        AppIconTheme::Auto => {
            if is_system_light_taskbar() {
                [18, 18, 22]
            } else {
                [255, 255, 255]
            }
        }
    }
}

pub fn decode_app_icon_rgba(target_size: u32, tint_rgb: [u8; 3]) -> Option<(u32, Vec<u8>)> {
    const ICO: &[u8] = include_bytes!("../../assets/app.ico");
    if ICO.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let dir_off = 6 + i * 16;
        let entry = ICO.get(dir_off..dir_off + 16)?;
        let w = if entry[0] == 0 { 256 } else { entry[0] as u32 };
        let h = if entry[1] == 0 { 256 } else { entry[1] as u32 };
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let payload = ICO.get(offset..offset.checked_add(bytes_in_res)?)?;
        if w != h || payload.starts_with(b"\x89PNG") || payload.len() < 40 {
            continue;
        }
        let hdr_size = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
        let bit_count = u16::from_le_bytes([payload[14], payload[15]]);
        let compression = u32::from_le_bytes([payload[16], payload[17], payload[18], payload[19]]);
        if bit_count != 32 || compression != 0 || payload.len() < hdr_size + (w * h * 4) as usize {
            continue;
        }
        if w == target_size {
            best = Some((w, &payload[hdr_size..]));
            break;
        }
        let take = match best {
            None => true,
            Some((bw, _)) => {
                (bw < target_size && w > bw)
                    || (w >= target_size && (bw < target_size || w < bw))
            }
        };
        if take {
            best = Some((w, &payload[hdr_size..]));
        }
    }
    let (size, bgra) = best?;
    let side = size as usize;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in (0..side).rev() {
        let row = &bgra[y * side * 4..(y + 1) * side * 4];
        for px in row.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[tint_rgb[0], tint_rgb[1], tint_rgb[2], px[3]]);
        }
    }
    Some((size, rgba))
}

pub fn app_icon_bitmap(theme: AppIconTheme) -> Option<Bitmap> {
    let (size, rgba) = decode_app_icon_rgba(48, resolve_icon_rgb(theme))?;
    Bitmap::from_rgba(size, size, rgba)
}

#[cfg(target_os = "windows")]
mod win_icon {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use std::sync::Mutex;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, GetSystemMetrics, SendMessageW, SetClassLongPtrW,
        GCLP_HICON, GCLP_HICONSM, HICON, ICONINFO, ICON_BIG, ICON_SMALL, ICON_SMALL2, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    use super::{decode_app_icon_rgba, resolve_icon_rgb};
    use crate::config::AppIconTheme;

    pub(crate) struct OwnedIcon {
        raw: isize,
        owned: bool,
    }

    impl OwnedIcon {
        pub(crate) fn empty() -> Self {
            Self {
                raw: 0,
                owned: false,
            }
        }

        pub(crate) fn handle(&self) -> HICON {
            self.raw as HICON
        }

        pub(crate) fn create(cx: i32, cy: i32, theme: AppIconTheme) -> Self {
            let target = cx.max(cy).max(16) as u32;
            let rgb = resolve_icon_rgb(theme);
            if let Some((w, rgba)) = decode_app_icon_rgba(target, rgb) {
                if let Some(hicon) = create_hicon_from_rgba(w, w, &rgba) {
                    return Self {
                        raw: hicon as isize,
                        owned: true,
                    };
                }
            }
            Self {
                raw: super::super::load_app_icon(cx, cy) as isize,
                owned: false,
            }
        }
    }

    impl Drop for OwnedIcon {
        fn drop(&mut self) {
            if self.owned && self.raw != 0 {
                unsafe {
                    DestroyIcon(self.raw as HICON);
                }
            }
        }
    }

    fn create_hicon_from_rgba(w: u32, h: u32, rgba: &[u8]) -> Option<HICON> {
        let side_w = i32::try_from(w).ok()?;
        let side_h = i32::try_from(h).ok()?;
        let count = (w as usize).checked_mul(h as usize)?;
        if rgba.len() < count * 4 || side_w <= 0 || side_h <= 0 {
            return None;
        }

        let mut bmi: BITMAPINFO = unsafe { zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side_w,
            biHeight: -side_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..unsafe { zeroed() }
        };

        unsafe {
            let screen_dc = GetDC(null_mut());
            if screen_dc.is_null() {
                return None;
            }
            let mut bits: *mut std::ffi::c_void = null_mut();
            let hbm_color =
                CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            ReleaseDC(null_mut(), screen_dc);
            if hbm_color.is_null() || bits.is_null() {
                if !hbm_color.is_null() {
                    DeleteObject(hbm_color);
                }
                return None;
            }

            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, count * 4);
            for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(rgba.as_chunks::<4>().0) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }

            let hbm_mask = CreateBitmap(side_w, side_h, 1, 1, null_mut());
            if hbm_mask.is_null() {
                DeleteObject(hbm_color);
                return None;
            }

            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: hbm_mask,
                hbmColor: hbm_color,
            };
            let hicon = CreateIconIndirect(&info);
            DeleteObject(hbm_color);
            DeleteObject(hbm_mask);
            if hicon.is_null() {
                None
            } else {
                Some(hicon)
            }
        }
    }

    static WINDOW_ICONS: Mutex<Option<(AppIconTheme, OwnedIcon, OwnedIcon)>> = Mutex::new(None);

    pub(crate) fn apply_themed_window_icon(hwnd: HWND, theme: AppIconTheme) {
        if hwnd.is_null() {
            return;
        }
        let Ok(mut guard) = WINDOW_ICONS.lock() else {
            return;
        };
        let need_rebuild = guard.as_ref().is_none_or(|(t, _, _)| *t != theme);
        let (sm_handle, lg_handle) = if need_rebuild {
            let sm = unsafe {
                OwnedIcon::create(
                    GetSystemMetrics(SM_CXSMICON),
                    GetSystemMetrics(SM_CYSMICON),
                    theme,
                )
            };
            let lg = unsafe {
                OwnedIcon::create(
                    GetSystemMetrics(SM_CXICON),
                    GetSystemMetrics(SM_CYICON),
                    theme,
                )
            };
            let handles = (sm.handle(), lg.handle());
            *guard = Some((theme, sm, lg));
            handles
        } else if let Some((_, sm, lg)) = guard.as_ref() {
            (sm.handle(), lg.handle())
        } else {
            return;
        };
        drop(guard);
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as _, sm_handle as _);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL2 as _, sm_handle as _);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as _, lg_handle as _);
            SetClassLongPtrW(hwnd, GCLP_HICON, lg_handle as _);
            SetClassLongPtrW(hwnd, GCLP_HICONSM, sm_handle as _);
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) use win_icon::{apply_themed_window_icon, OwnedIcon};

pub fn refresh_app_window_icons(settings_title: &str, theme: AppIconTheme) {
    #[cfg(target_os = "windows")]
    {
        for title in ["FeatherBar", settings_title] {
            let hwnd = super::find_own_window_by_title(title);
            if !hwnd.is_null() {
                apply_themed_window_icon(hwnd, theme);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (settings_title, theme);
}
