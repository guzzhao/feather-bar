use std::time::Duration;

use crate::config::AppConfig;
use crate::platform_win;

/// 启动参数：首次启动保持静默；再次运行 exe 时请求已运行实例打开设置页。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub autostart: bool,
    pub settings: bool,
}

impl LaunchOptions {
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Self {
        let mut options = Self::default();
        for arg in args {
            match arg.as_str() {
                "--autostart" | "--silent" => options.autostart = true,
                "--settings" | "--open-settings" => options.settings = true,
                _ => {}
            }
        }
        options
    }

    /// 已有实例时是否请求它打开设置页：非开机自启的手动启动，或显式 --settings。
    fn wants_settings(self) -> bool {
        self.settings || !self.autostart
    }
}

/// 首个实例的启动数据。
pub struct LaunchRequest {
    pub config: AppConfig,
    pub open_settings: bool,
}

/// 处理单实例与启动参数；返回 None 表示已有实例正在运行，本进程应直接退出。
pub fn prepare() -> Option<LaunchRequest> {
    let options = LaunchOptions::parse(std::env::args().skip(1));

    if !platform_win::claim_single_instance() {
        if options.wants_settings() {
            // 首个实例可能正在创建事件，短暂重试后退出。
            for _ in 0..10 {
                if platform_win::signal_open_settings() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        return None;
    }

    platform_win::create_open_settings_event();
    let config = AppConfig::load();

    Some(LaunchRequest {
        // 首次启动不弹设置页；仅显式 --settings 时才直接打开。
        open_settings: options.settings,
        config,
    })
}

#[cfg(test)]
mod tests {
    use super::LaunchOptions;

    #[test]
    fn launch_flags_distinguish_autostart_and_manual_launch() {
        let manual = LaunchOptions::parse(std::iter::empty::<String>());
        assert!(!manual.autostart);
        assert!(!manual.settings);
        // 首次启动保持静默；但已有实例时再次运行应请求打开设置。
        assert!(manual.wants_settings());

        let autostart = LaunchOptions::parse([String::from("--autostart")]);
        assert!(autostart.autostart);
        assert!(!autostart.settings);
        assert!(!autostart.wants_settings());

        let forced = LaunchOptions::parse([String::from("--settings")]);
        assert!(forced.settings);
        assert!(forced.wants_settings());
    }
}
