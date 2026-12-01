use std::mem::zeroed;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{GetLastError, SetLastError, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetParent, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindow,
    SetParent, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, GW_HWNDPREV, HWND_NOTOPMOST,
    HWND_TOP, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use super::super::{is_system_light_taskbar, to_wide_z, window_dpi_scale, FRAME_STYLE_MASK};
use super::win_taskbar::TaskbarCtx;

pub(super) fn find_shell_tray() -> HWND {
    let cls = to_wide_z("Shell_TrayWnd");
    unsafe { FindWindowW(cls.as_ptr(), null_mut()) }
}

pub fn current_taskbar_scale() -> f32 {
    let tray = find_shell_tray();
    if tray.is_null() {
        1.0
    } else {
        window_dpi_scale(tray).max(1.0)
    }
}

/// 采样任务栏邻近区域底色，使抗锯齿文字与 Icon 无缝融入任务栏
pub(super) fn sample_taskbar_bg(hwnd: HWND, shell_tray: HWND) -> (u8, u8, u8) {
    let light = is_system_light_taskbar();
    let fallback = if light { (238, 244, 249) } else { (28, 28, 28) };
    if shell_tray.is_null() {
        return fallback;
    }

    let mut tray_rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(shell_tray, &mut tray_rect) } == 0 {
        return fallback;
    }
    let mut self_rect: RECT = unsafe { zeroed() };
    let has_self = !hwnd.is_null() && unsafe { GetWindowRect(hwnd, &mut self_rect) } != 0;

    let mid_y = tray_rect.top + (tray_rect.bottom - tray_rect.top) / 2;
    let mut candidates = vec![
        (tray_rect.left + 3, mid_y),
        (tray_rect.left + 3, tray_rect.top + 4),
    ];
    if has_self {
        candidates.insert(0, ((self_rect.right + 10).min(tray_rect.right - 4), mid_y));
        candidates.push(((self_rect.left - 8).max(tray_rect.left + 2), mid_y));
    }

    let screen_dc = unsafe { GetDC(null_mut()) };
    if screen_dc.is_null() {
        return fallback;
    }

    let mut chosen = None;
    for (sx, sy) in candidates {
        if sx < tray_rect.left
            || sx >= tray_rect.right
            || sy < tray_rect.top
            || sy >= tray_rect.bottom
        {
            continue;
        }
        if has_self && sx >= self_rect.left && sx < self_rect.right {
            continue;
        }
        let px = unsafe { GetPixel(screen_dc, sx, sy) };
        if px == u32::MAX {
            continue;
        }
        let (r, g, b) = (
            (px & 0xFF) as u8,
            ((px >> 8) & 0xFF) as u8,
            ((px >> 16) & 0xFF) as u8,
        );
        let lum = (r as u16 * 30 + g as u16 * 59 + b as u16 * 11) / 100;
        let sat = r.max(g).max(b) - r.min(g).min(b);
        let valid = if light {
            lum >= 155 && sat <= 48
        } else {
            lum <= 85 && sat <= 48
        };
        if valid {
            chosen = Some((r, g, b));
            break;
        }
    }
    unsafe { ReleaseDC(null_mut(), screen_dc) };
    chosen.unwrap_or(fallback)
}

fn has_overlapping_tray_above(hwnd: HWND, tray: HWND) -> bool {
    let mut self_rect: RECT = unsafe { zeroed() };
    let mut tray_rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut self_rect) } == 0
        || unsafe { GetWindowRect(tray, &mut tray_rect) } == 0
    {
        return false;
    }
    let intersects = self_rect.left < tray_rect.right
        && self_rect.right > tray_rect.left
        && self_rect.top < tray_rect.bottom
        && self_rect.bottom > tray_rect.top;
    if !intersects {
        return false;
    }
    let mut prev = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    while !prev.is_null() {
        if prev == tray {
            return true;
        }
        prev = unsafe { GetWindow(prev, GW_HWNDPREV) };
    }
    false
}

/// 跨进程将子窗口挂入 `Shell_TrayWnd` 并开启 `WS_EX_LAYERED` 独立表面；失败时回退至置顶坐标悬浮
fn try_attach_as_child(hwnd: HWND, tray: HWND) -> bool {
    unsafe {
        SetLastError(0);
        let prev = SetParent(hwnd, tray);
        let err = GetLastError();
        let old_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);

        if !prev.is_null() || err == 0 {
            // 必须先切为 WS_CHILD，GetParent() 才会返回父窗口而非 owner
            SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                (old_style & !FRAME_STYLE_MASK & !(WS_POPUP as isize))
                    | (WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS) as isize,
            );
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (ex & !(WS_EX_TOPMOST as isize))
                    | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED) as isize,
            );
        }

        if GetParent(hwnd) == tray {
            return true;
        }

        SetParent(hwnd, null_mut());
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            (old_style & !(FRAME_STYLE_MASK | WS_CHILD as isize))
                | (WS_POPUP | WS_VISIBLE) as isize,
        );
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED) as isize,
        );
        false
    }
}

pub(super) fn maintain_taskbar_attachment(
    hwnd: HWND,
    ctx: &mut TaskbarCtx,
    force_zorder: bool,
) -> bool {
    let cur_tray = ctx.shell_tray();
    if cur_tray.is_null() || unsafe { IsWindow(cur_tray) } == 0 {
        ctx.shell_tray_raw = find_shell_tray() as isize;
        ctx.attach_attempted_tray_raw = 0;
    }
    let tray = ctx.shell_tray();
    if tray.is_null() {
        return false;
    }

    let mut attached_as_child = unsafe { GetParent(hwnd) } == tray;
    let mut parent_changed = false;
    if !attached_as_child && ctx.attach_attempted_tray_raw != (tray as isize) {
        ctx.attach_attempted_tray_raw = tray as isize;
        attached_as_child = try_attach_as_child(hwnd, tray);
        parent_changed = true;
    }

    let mut tray_rect: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(tray, &mut tray_rect) } == 0 {
        return false;
    }
    let tray_w = (tray_rect.right - tray_rect.left).max(1);
    let tray_h = (tray_rect.bottom - tray_rect.top).max(1);
    let scale = window_dpi_scale(tray).max(1.0);

    let (bar_w, bar_h, cfg_offset_x) = ctx
        .shared
        .inner
        .lock()
        .map(|g| {
            let w = if g.width > 0 {
                g.width as i32
            } else {
                (250.0 * scale).round() as i32
            };
            let h = if g.height > 0 {
                (g.height as i32).min(tray_h)
            } else {
                (40.0 * scale).round() as i32
            };
            (w, h.max(1), g.cfg.taskbar_offset_x)
        })
        .unwrap_or((
            (250.0 * scale).round() as i32,
            (40.0 * scale).round() as i32,
            12,
        ));

    let x_px = if ctx.dragging {
        ctx.current_x_px.clamp(0, (tray_w - bar_w).max(0))
    } else {
        let clamped = (cfg_offset_x as f32 * scale)
            .round()
            .clamp(0.0, (tray_w - bar_w).max(0) as f32) as i32;
        ctx.current_x_px = clamped;
        clamped
    };
    let y_px = ((tray_h - bar_h) / 2).max(0);
    let (target_x, target_y, insert_after) = if attached_as_child {
        (x_px, y_px, HWND_TOP)
    } else {
        (tray_rect.left + x_px, tray_rect.top + y_px, HWND_TOPMOST)
    };

    let geom_changed = parent_changed
        || ctx.last_w != bar_w
        || ctx.last_h != bar_h
        || ctx.last_x != target_x
        || ctx.last_y != target_y;

    let covered = if attached_as_child {
        !unsafe { GetWindow(hwnd, GW_HWNDPREV) }.is_null()
    } else {
        has_overlapping_tray_above(hwnd, tray)
    };

    if geom_changed || covered || force_zorder {
        unsafe {
            if !attached_as_child && covered {
                SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
            SetWindowPos(
                hwnd,
                insert_after,
                target_x,
                target_y,
                bar_w,
                bar_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
        }
        ctx.last_w = bar_w;
        ctx.last_h = bar_h;
        ctx.last_x = target_x;
        ctx.last_y = target_y;
        if !ctx.layered_ulw {
            ctx.cached_bg = sample_taskbar_bg(hwnd, tray);
        }
        return true;
    }
    false
}
