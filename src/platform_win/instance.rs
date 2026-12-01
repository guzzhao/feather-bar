use std::sync::Arc;

use cpui::Waker;

use super::PlatformActions;

const MUTEX_NAME: &str = "Local\\FeatherBarSingleInstance";
const EVENT_NAME: &str = "Local\\FeatherBarOpenSettings";

#[cfg(target_os = "windows")]
static OPEN_SETTINGS_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// 尝试成为当前会话的唯一实例。已有实例时返回 false。
#[cfg(target_os = "windows")]
pub fn claim_single_instance() -> bool {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS,
    };
    use windows_sys::Win32::System::Threading::CreateMutexW;

    // 句柄故意保留到进程退出，用内核对象表示单实例。
    static INSTANCE_MUTEX: AtomicIsize = AtomicIsize::new(0);

    unsafe {
        let name = super::to_wide_z(MUTEX_NAME);
        SetLastError(0);
        let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if handle.is_null() {
            // 创建失败时不阻止启动，避免完全无法使用。
            return true;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            return false;
        }
        INSTANCE_MUTEX.store(handle as isize, Ordering::SeqCst);
        true
    }
}

#[cfg(not(target_os = "windows"))]
pub fn claim_single_instance() -> bool {
    true
}

/// 首个实例创建“打开设置”事件；后续实例通过该事件请求打开设置页。
#[cfg(target_os = "windows")]
pub fn create_open_settings_event() {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Threading::CreateEventW;

    unsafe {
        let name = super::to_wide_z(EVENT_NAME);
        let handle = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
        if !handle.is_null() {
            OPEN_SETTINGS_EVENT.store(handle as isize, Ordering::SeqCst);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn create_open_settings_event() {}

/// 请求已运行实例打开设置页。返回是否成功发出请求。
#[cfg(target_os = "windows")]
pub fn signal_open_settings() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};

    unsafe {
        let name = super::to_wide_z(EVENT_NAME);
        let handle = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if handle.is_null() {
            return false;
        }
        let ok = SetEvent(handle) != 0;
        CloseHandle(handle);
        ok
    }
}

#[cfg(not(target_os = "windows"))]
pub fn signal_open_settings() -> bool {
    false
}

/// 在后台等待“打开设置”事件；收到后唤醒 UI 并设置动作标记。
#[cfg(target_os = "windows")]
pub fn spawn_open_settings_listener(actions: Arc<PlatformActions>, waker: Waker) {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};

    let handle = OPEN_SETTINGS_EVENT.load(Ordering::SeqCst);
    if handle == 0 {
        return;
    }

    std::thread::spawn(move || unsafe {
        loop {
            if WaitForSingleObject(handle as HANDLE, INFINITE) != WAIT_OBJECT_0 {
                break;
            }
            actions.open_settings.store(true, Ordering::Relaxed);
            waker.wake();
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn spawn_open_settings_listener(_actions: Arc<PlatformActions>, _waker: Waker) {}
