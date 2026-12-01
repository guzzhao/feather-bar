use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint, GetDC,
    ReleaseDC, SelectObject, StretchDIBits, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HDC, HGDIOBJ, PAINTSTRUCT,
    SRCCOPY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, SetLayeredWindowAttributes, UpdateLayeredWindow, LWA_ALPHA, ULW_ALPHA,
};

use super::win_taskbar::TaskbarCtx;

/// 复用的 GDI DIB 位图缓存：尺寸不变时零 CreateDIBSection/DeleteObject 分配
pub(super) struct CachedDib {
    mem_dc: isize,
    hbmp: isize,
    old_bmp: isize,
    bits: *mut u32,
    width: u32,
    height: u32,
}

unsafe impl Send for CachedDib {}

impl Default for CachedDib {
    fn default() -> Self {
        Self {
            mem_dc: 0,
            hbmp: 0,
            old_bmp: 0,
            bits: null_mut(),
            width: 0,
            height: 0,
        }
    }
}

impl CachedDib {
    fn release(&mut self) {
        unsafe {
            if self.mem_dc != 0 {
                if self.old_bmp != 0 {
                    SelectObject(self.mem_dc as HDC, self.old_bmp as HGDIOBJ);
                    self.old_bmp = 0;
                }
                if self.hbmp != 0 {
                    DeleteObject(self.hbmp as HGDIOBJ);
                    self.hbmp = 0;
                }
                DeleteDC(self.mem_dc as HDC);
                self.mem_dc = 0;
            } else if self.hbmp != 0 {
                DeleteObject(self.hbmp as HGDIOBJ);
                self.hbmp = 0;
            }
        }
        self.bits = null_mut();
        self.width = 0;
        self.height = 0;
    }

    fn ensure(&mut self, screen_dc: HDC, w: u32, h: u32) -> bool {
        if self.mem_dc != 0
            && self.hbmp != 0
            && !self.bits.is_null()
            && self.width == w
            && self.height == h
        {
            return true;
        }
        self.release();

        let bmi = make_topdown_bmi(w, h);
        unsafe {
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                return false;
            }
            let mut bits: *mut std::ffi::c_void = null_mut();
            let hbmp = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if hbmp.is_null() || bits.is_null() {
                if !hbmp.is_null() {
                    DeleteObject(hbmp as HGDIOBJ);
                }
                DeleteDC(mem_dc);
                return false;
            }
            let old_bmp = SelectObject(mem_dc, hbmp as HGDIOBJ);
            self.mem_dc = mem_dc as isize;
            self.hbmp = hbmp as isize;
            self.old_bmp = old_bmp as isize;
            self.bits = bits as *mut u32;
            self.width = w;
            self.height = h;
        }
        true
    }
}

impl Drop for CachedDib {
    fn drop(&mut self) {
        self.release();
    }
}

/// 在持锁读取像素的同时直接写入预乘缓冲（供复用 DIB 或后备缓冲区使用）
fn write_premultiplied_pixels(src: &[u32], dst: &mut [u32], text_opacity: u8, mouse_through: bool) {
    let opacity_scale = (((text_opacity.clamp(30, 100) as u32) * 255) / 100).min(255);
    // 透明区域保持 alpha=1 (不可见但可命中拖拽/右键)，鼠标穿透时 alpha=0
    let empty_px = if mouse_through { 0u32 } else { 0x0100_0000u32 };

    if opacity_scale == 255 {
        for (out_px, &src_px) in dst.iter_mut().zip(src) {
            *out_px = if (src_px >> 24) == 0 {
                empty_px
            } else {
                src_px
            };
        }
        return;
    }

    for (out_px, &src_px) in dst.iter_mut().zip(src) {
        let sa = (src_px >> 24) & 0xFF;
        let eff_a = (sa * opacity_scale) / 255;
        if eff_a == 0 {
            *out_px = empty_px;
        } else {
            let sr = ((src_px >> 16) & 0xFF) * opacity_scale / 255;
            let sg = ((src_px >> 8) & 0xFF) * opacity_scale / 255;
            let sb = (src_px & 0xFF) * opacity_scale / 255;
            *out_px = (eff_a << 24) | (sr << 16) | (sg << 8) | sb;
        }
    }
}

fn fill_dib_blended_bg(ctx: &mut TaskbarCtx) -> Option<(u32, u32)> {
    let guard = ctx.shared.inner.lock().ok()?;
    let (w, h) = (guard.width, guard.height);
    let count = (w as usize).checked_mul(h as usize)?;
    if w == 0 || h == 0 || guard.pixels.len() < count {
        return None;
    }

    ctx.dib_buf.resize(count, 0);
    let opacity_scale = (((guard.cfg.text_opacity.clamp(30, 100) as u32) * 255) / 100).min(255);
    let (bg_r, bg_g, bg_b) = (
        ctx.cached_bg.0 as u32,
        ctx.cached_bg.1 as u32,
        ctx.cached_bg.2 as u32,
    );

    for (out_px, &src_px) in ctx.dib_buf.iter_mut().zip(&guard.pixels[..count]) {
        let sa = (src_px >> 24) & 0xFF;
        let eff_a = (sa * opacity_scale) / 255;
        let sr = ((src_px >> 16) & 0xFF) * opacity_scale / 255;
        let sg = ((src_px >> 8) & 0xFF) * opacity_scale / 255;
        let sb = (src_px & 0xFF) * opacity_scale / 255;
        let inv_a = 255 - eff_a;
        let or = (sr + (bg_r * inv_a) / 255).min(255);
        let og = (sg + (bg_g * inv_a) / 255).min(255);
        let ob = (sb + (bg_b * inv_a) / 255).min(255);
        *out_px = 0xFF00_0000 | (or << 16) | (og << 8) | ob;
    }

    Some((w, h))
}

fn make_topdown_bmi(w: u32, h: u32) -> BITMAPINFO {
    let mut bmi: BITMAPINFO = unsafe { zeroed() };
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w as i32,
        biHeight: -(h as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { zeroed() }
    };
    bmi
}

/// 使用 UpdateLayeredWindow 提交逐像素 Alpha 透明位图，真正无背景色融入任务栏
pub(super) fn update_layered_bar(hwnd: HWND, ctx: &mut TaskbarCtx) -> bool {
    let (w, h, count) = {
        let Ok(guard) = ctx.shared.inner.lock() else {
            return false;
        };
        let (w, h) = (guard.width, guard.height);
        let Some(count) = (w as usize).checked_mul(h as usize) else {
            return false;
        };
        if w == 0 || h == 0 || guard.pixels.len() < count {
            return false;
        }
        (w, h, count)
    };

    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return false;
        }
        if !ctx.cached_dib.ensure(screen_dc, w, h) {
            ReleaseDC(null_mut(), screen_dc);
            return false;
        }

        let wrote = if let Ok(guard) = ctx.shared.inner.lock() {
            if guard.width == w && guard.height == h && guard.pixels.len() >= count {
                let dst = std::slice::from_raw_parts_mut(ctx.cached_dib.bits, count);
                write_premultiplied_pixels(
                    &guard.pixels[..count],
                    dst,
                    guard.cfg.text_opacity,
                    guard.cfg.mouse_through,
                );
                true
            } else {
                false
            }
        } else {
            false
        };
        if !wrote {
            ReleaseDC(null_mut(), screen_dc);
            return false;
        }

        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = UpdateLayeredWindow(
            hwnd,
            screen_dc,
            null_mut(),
            &size,
            ctx.cached_dib.mem_dc as HDC,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        );
        ReleaseDC(null_mut(), screen_dc);

        if ok != 0 {
            ctx.layered_ulw = true;
            true
        } else {
            ctx.layered_ulw = false;
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            false
        }
    }
}

pub(super) fn paint_taskbar_bar(hwnd: HWND, ctx: &mut TaskbarCtx) {
    let mut ps: PAINTSTRUCT = unsafe { zeroed() };
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    if hdc.is_null() {
        return;
    }
    if ctx.layered_ulw {
        unsafe { EndPaint(hwnd, &ps) };
        return;
    }

    if let Some((w, h)) = fill_dib_blended_bg(ctx) {
        let mut rect: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut rect) };
        let dst_w = (rect.right - rect.left).max(1);
        let dst_h = (rect.bottom - rect.top).max(1);
        let bmi = make_topdown_bmi(w, h);

        unsafe {
            StretchDIBits(
                hdc,
                0,
                0,
                dst_w,
                dst_h,
                0,
                0,
                w as i32,
                h as i32,
                ctx.dib_buf.as_ptr() as *const _,
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    unsafe { EndPaint(hwnd, &ps) };
}
