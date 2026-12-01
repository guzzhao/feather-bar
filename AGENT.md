# AGENT.md

本文件为在本仓库（`feather-bar`）中协作开发的 AI Agent 提供架构约定与开发指南。

## 1. 核心设计约束

- **极低资源占用**：目标为日常 CPU 占用接近 0%、内存尽量控制在 10 MB 以内。
- **纯 CPU 渲染**：使用 `cpui = "0.1.2"`，禁止引入 WebView/Electron/重型 GPU 上下文（如 `wgpu`/`egui`）。
- **按需采样与唤醒**：
  - 后台采样线程通过 `cpui::Waker` 唤醒 UI，禁止在 UI 线程中轮询或阻塞。
  - 外部 HTTP API 插件调度使用低频轮询与缓存，测试按钮与调度器复用共享 `reqwest::blocking::Client`。
- **单文件行数限制**：`src/` 下每个源码文件不超过 **600 行**。

## 2. 模块职责与关键符号

| 模块 | 关键类型 / 函数 | 职责 |
| :--- | :--- | :--- |
| `src/main.rs` | `FeatherBarApp`, `main` | 后台采集/插件/Webhook 调度启动、版本号驱动刷新、多窗口路由 |
| `src/config/` | `AppConfig`, `LayoutMode`, `WebhookPluginConfig`, `WebhookServerConfig` | 配置定义、`config.toml` 加载/保存、范围规范化与布局行同步 |
| `src/collectors/mod.rs` | `SystemCollector`, `MetricsSnapshot`, `format_rate_compact` | Windows 原生 CPU、内存、网速与物理磁盘 I/O 采集 |
| `src/plugins/mod.rs` | `spawn_plugin_scheduler`, `fetch_plugin_once`, `shared_http_client` | 外部 HTTP API 定时拉取、JSON 路径提取与客户端复用 |
| `src/plugins/webhook_server/` | `WebhookServerController`, `WebhookServerStatus`, `parse_webhook_request` | 本地嵌入式 HTTP Webhook 接收服务、JSON/Hash 解析与组 TTL 过期清理 |
| `src/ui/bar/` | `BarRenderer`, `build_bar_entries` | 任务栏条项模板分段着色与离屏透明位图渲染 |
| `src/ui/settings/` | `SettingsState`, `SettingsTab`, `render_settings` | `Window::named("settings")` 无边框设置页面（含拖拽模拟预览） |
| `src/platform_win/` | `TaskbarBarController`, `TrayController`, `apply_settings_window_style` | 任务栏 `WS_CHILD` 挂载、`UpdateLayeredWindow` 提交、托盘与窗口控制 |

## 3. `cpui 0.1.2` 开发注意事项

- 布局容器使用链式调用：`ui.row().gap(10).children(|ui| { ... })`、`ui.column().gap(8).children(|ui| { ... })`。
- 多窗口通过 `Window::named("...")` 区分，并在 `App::ui` 中按 `ui.window()` 分支渲染；窗口关闭清理逻辑放在 `App::close_requested`。
- `cpui::Options` 当前未直接暴露透明/无边框/置顶属性，Windows 平台下需在窗口创建后由 `platform_win::apply_settings_window_style` 与 `hide_host_main_window` 补充 Win32 样式。

## 4. 验证命令

```bash
# 语法与类型检查
cargo check

# 单元测试与 Clippy 检查
cargo test
cargo clippy --all-targets -- -D warnings

# Release 构建验证（Cargo.toml 已配置 opt-level = "z" + lto + strip）
cargo build --release
```

本项目仅面向 **Windows 10/11**（无需兼容 Linux）；在非 Windows 宿主环境进行语法检查时，保留 `#[cfg(target_os = "windows")]` 条件编译隔离 Win32 FFI 调用即可。
