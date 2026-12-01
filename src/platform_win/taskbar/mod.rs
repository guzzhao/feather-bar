#[cfg(target_os = "windows")]
mod attach;
#[cfg(target_os = "windows")]
mod render;
#[cfg(target_os = "windows")]
mod win_taskbar;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpui::Waker;

use super::PlatformActions;
use crate::config::AppConfig;

/// 纯 Win32 `WS_CHILD` 任务栏子窗口控制器：挂载到 `Shell_TrayWnd` 左侧空白区域
pub struct TaskbarBarController {
    #[cfg(target_os = "windows")]
    shared: Arc<win_taskbar::TaskbarSharedState>,
    #[cfg(target_os = "windows")]
    hwnd_raw: Arc<std::sync::atomic::AtomicIsize>,
}

impl TaskbarBarController {
    pub fn spawn(initial_cfg: &AppConfig, actions: Arc<PlatformActions>, waker: Waker) -> Self {
        #[cfg(target_os = "windows")]
        {
            let shared = Arc::new(win_taskbar::TaskbarSharedState::new(initial_cfg));
            let hwnd_raw = Arc::new(std::sync::atomic::AtomicIsize::new(0));
            let shared_clone = Arc::clone(&shared);
            let hwnd_clone = Arc::clone(&hwnd_raw);
            std::thread::spawn(move || {
                win_taskbar::run_taskbar_loop(shared_clone, hwnd_clone, actions, waker);
            });
            Self { shared, hwnd_raw }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (initial_cfg, actions, waker);
            Self {}
        }
    }

    pub fn taskbar_scale(&self) -> f32 {
        #[cfg(target_os = "windows")]
        {
            attach::current_taskbar_scale()
        }
        #[cfg(not(target_os = "windows"))]
        {
            1.0
        }
    }

    pub fn update_pixels(&self, pixels: &[u32], width: u32, height: u32, cfg: &AppConfig) {
        #[cfg(target_os = "windows")]
        {
            if let Ok(mut guard) = self.shared.inner.lock() {
                guard.pixels.clear();
                guard
                    .pixels
                    .extend_from_slice(&pixels[..(width as usize * height as usize)]);
                guard.width = width;
                guard.height = height;
                guard.cfg = cfg.clone();
            }
            self.post_update();
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (pixels, width, height, cfg);
    }

    pub fn sync_config(&self, cfg: &AppConfig) {
        #[cfg(target_os = "windows")]
        {
            if let Ok(mut guard) = self.shared.inner.lock() {
                guard.cfg = cfg.clone();
            }
            self.post_update();
        }
        #[cfg(not(target_os = "windows"))]
        let _ = cfg;
    }

    #[cfg(target_os = "windows")]
    fn post_update(&self) {
        let hwnd_val = self.hwnd_raw.load(Ordering::SeqCst);
        if hwnd_val != 0 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd_val as _,
                    win_taskbar::WM_TASKBAR_UPDATE,
                    0,
                    0,
                );
            }
        }
    }
}

impl Drop for TaskbarBarController {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        {
            let hwnd_val = self.hwnd_raw.swap(0, Ordering::SeqCst);
            if hwnd_val != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        hwnd_val as _,
                        win_taskbar::WM_TASKBAR_DESTROY,
                        0,
                        0,
                    );
                }
            }
        }
    }
}
