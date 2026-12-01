use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use cpui::{Color, IconName, Ui};

use super::section_header;
use crate::config::{AppConfig, AppIconTheme};

const TEXT_COLOR_PRESETS: [Color; 7] = [
    Color::hex(0x18181B),
    Color::hex(0xFFFFFF),
    Color::hex(0x334155),
    Color::hex(0x0284C7),
    Color::hex(0x16A34A),
    Color::hex(0xF59E0B),
    Color::hex(0xEF4444),
];

const CURATED_FONTS: [(&str, &str); 6] = [
    ("", "跟随系统默认"),
    ("Cascadia Mono", "Cascadia Mono"),
    ("Consolas", "Consolas"),
    ("JetBrains Mono", "JetBrains Mono"),
    ("Microsoft YaHei UI", "微软雅黑 UI"),
    ("Segoe UI", "Segoe UI"),
];

const FONT_IDLE: u8 = 0;
const FONT_LOADING: u8 = 1;
const FONT_LOADED: u8 = 2;

static FONT_LOAD_STATE: AtomicU8 = AtomicU8::new(FONT_IDLE);
static SYSTEM_FONTS_CACHE: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

fn trigger_load_system_fonts(waker: &cpui::Waker) {
    if FONT_LOAD_STATE
        .compare_exchange(FONT_IDLE, FONT_LOADING, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let w = waker.clone();
    std::thread::spawn(move || {
        let names: Vec<String> = cpui_render::installed_fonts()
            .iter()
            .map(|f| f.name.clone())
            .collect();
        if let Ok(mut guard) = SYSTEM_FONTS_CACHE.get_or_init(|| Mutex::new(Vec::new())).lock() {
            *guard = names;
        }
        FONT_LOAD_STATE.store(FONT_LOADED, Ordering::SeqCst);
        w.wake();
    });
}

fn cached_system_fonts() -> Vec<String> {
    if FONT_LOAD_STATE.load(Ordering::Acquire) != FONT_LOADED {
        return Vec::new();
    }
    SYSTEM_FONTS_CACHE
        .get()
        .and_then(|m| m.lock().ok().map(|g| g.clone()))
        .unwrap_or_default()
}

pub(super) fn clear_system_fonts_cache() {
    if FONT_LOAD_STATE.load(Ordering::Acquire) == FONT_LOADED {
        if let Some(m) = SYSTEM_FONTS_CACHE.get() {
            if let Ok(mut guard) = m.lock() {
                *guard = Vec::new();
            }
        }
        FONT_LOAD_STATE.store(FONT_IDLE, Ordering::Release);
    }
}

fn render_color_row(ui: &mut Ui<'_>, hex_str: &mut String, parsed_hex: u32) {
    let mut picker_color = Color::hex(parsed_hex);
    if ui
        .color_picker(&mut picker_color)
        .presets(&TEXT_COLOR_PRESETS)
        .changed()
    {
        let r = (picker_color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (picker_color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (picker_color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
        *hex_str = format!("#{r:02X}{g:02X}{b:02X}");
    }
}

pub(super) fn render_general_tab(ui: &mut Ui<'_>, cfg: &mut AppConfig) {
    ui.card().children(|ui| {
        section_header(ui, IconName::PanelBottom, "任务栏停靠与交互");

        ui.form().children(|ui| {
            ui.field("左边距偏移")
                .description("未锁定时可直接在任务栏监控条上按住左键拖拽微调")
                .children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.slider(&mut cfg.taskbar_offset_x, 0..=800)
                            .step(4)
                            .w_fill();
                        ui.badge(format!("{} px", cfg.taskbar_offset_x));
                    });
                });

            ui.field("交互控制").children(|ui| {
                ui.column().gap(8).children(|ui| {
                    ui.switch(&mut cfg.lock_position, "锁定任务栏位置（防止误拖拽）");
                    ui.switch(
                        &mut cfg.mouse_through,
                        "鼠标穿透（点击穿透到底层任务栏）",
                    );
                    if cfg.mouse_through {
                        ui.text("恢复操作：再次运行 feather-bar.exe 即可打开设置")
                            .text_sm()
                            .muted();
                    }
                });
            });
        });
    });

    ui.card().children(|ui| {
        section_header(ui, IconName::Palette, "字体、色彩与系统集成");

        let mut font_options: Vec<(String, String)> = CURATED_FONTS
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let sys_fonts = cached_system_fonts();
        for sys_name in &sys_fonts {
            if !font_options.iter().any(|(k, _)| k.eq_ignore_ascii_case(sys_name)) {
                font_options.push((sys_name.clone(), sys_name.clone()));
            }
        }
        if !cfg.font_family.trim().is_empty()
            && !font_options.iter().any(|(k, _)| k == &cfg.font_family)
        {
            let cur = cfg.font_family.trim().to_string();
            font_options.insert(1, (cur.clone(), cur));
        }

        ui.form().children(|ui| {
            ui.field("任务栏字体")
                .description("默认使用 Microsoft YaHei UI；选择空值则跟随系统默认等宽字体")
                .children(|ui| {
                    ui.row().gap(8).items_center().children(|ui| {
                        ui.select(&mut cfg.font_family, &font_options).w(240);
                        match FONT_LOAD_STATE.load(Ordering::Acquire) {
                            FONT_IDLE => {
                                if ui.button("加载系统字体").outline().small().clicked() {
                                    trigger_load_system_fonts(&ui.waker());
                                }
                            }
                            FONT_LOADING => {
                                ui.badge("扫描中...");
                            }
                            _ => {}
                        }
                    });
                });

            ui.field("字体大小")
                .description("调整任务栏文字与图标的渲染尺寸")
                .children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.slider(&mut cfg.font_size, 9.0..=18.0)
                            .step(0.5)
                            .w_fill();
                        ui.badge(format!("{:.1} px", cfg.font_size));
                    });
                });

            ui.field("标签与图标颜色")
                .description("用于图标、CPU/内存等标签前缀及分隔符")
                .children(|ui| {
                    let parsed = cfg.parsed_label_color();
                    render_color_row(ui, &mut cfg.label_color, parsed);
                });

            ui.field("内容数值颜色")
                .description("深色任务栏建议纯白 (#FFFFFF)，浅色任务栏建议深黑 (#18181B)")
                .children(|ui| {
                    let parsed = cfg.parsed_text_color();
                    render_color_row(ui, &mut cfg.text_color, parsed);
                });

            ui.field("不透明度").children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.slider(&mut cfg.text_opacity, 30..=100).step(5).w_fill();
                    ui.badge(format!("{}%", cfg.text_opacity));
                });
            });

            ui.field("托盘与窗口图标")
                .description("可设置为黑色、白色或随系统任务栏深浅自动切换")
                .children(|ui| {
                    ui.tabs(
                        &mut cfg.app_icon_theme,
                        &[
                            (AppIconTheme::Auto, "跟随系统"),
                            (AppIconTheme::Black, "黑色"),
                            (AppIconTheme::White, "白色"),
                        ],
                    );
                });

            ui.field("系统选项").children(|ui| {
                ui.grid_cols(2).gap(8).children(|ui| {
                    ui.switch(&mut cfg.show_tray_icon, "显示系统托盘图标");
                    ui.switch(&mut cfg.auto_start, "开机自动启动");
                });
            });
        });
    });
}
