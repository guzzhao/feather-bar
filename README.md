# FeatherBar

基于 Rust 与纯 CPU 渲染框架 [`cpui`](https://cpui.io/) 构建的 **Windows** 轻量级桌面悬浮监控工具，目标是实现 **日常 ~0% CPU 占用** 与 **极低内存开销**。

## 核心特性

- **基础系统监控**：直接调用 Windows 原生 API（`GetSystemTimes`、`GlobalMemoryStatusEx`、`GetIfTable2`），实时显示 CPU 使用率、内存占用、上传/下载总网速。
- **按需分应用实时流量（Windows ETW）**：
  - 订阅 `Microsoft-Windows-Kernel-Network` 实时事件统计各进程流量。
  - 支持 `OnDemand` 模式（默认）：仅在打开详情弹窗时开启，关闭后自动停止，保持日常 0% CPU。
- **Webhook 插件系统**：
  - 基于 `reqwest`（blocking + `rustls-tls`）低频定时拉取 HTTP JSON（如天气 API）。
  - 支持点号分隔路径提取（如 `current_weather.temperature`）与 `{value}` 模板渲染。
- **可定制桌面悬浮窗与设置页面**（参考 LiteMonitor 交互设计）：
  - 支持横排紧凑条 / 竖排侧边卡片切换。
  - 支持透明度（30%–100%）、圆角、始终置顶、锁定位置、鼠标穿透、靠边自动隐藏、告警阈值与 `config.toml` 持久化。

## 目录结构

```text
feather-bar/
├── Cargo.toml
└── src/
    ├── main.rs              # 入口、cpui 主循环、后台采样线程与多窗口调度
    ├── config.rs            # AppConfig 与 config.toml 读写
    ├── platform_win.rs      # Windows 窗口无边框/透明/置顶/鼠标穿透控制
    ├── collectors/
    │   ├── mod.rs           # CPU / 内存 / 总网速采样（Windows 原生 API）
    │   └── etw.rs           # 按需 ETW 分进程实时流量统计（Windows）
    ├── plugins/
    │   └── mod.rs           # Webhook 定时调度与 JSON 路径提取
    └── ui/
        ├── mod.rs
        ├── popup.rs         # 流量与系统详情弹窗
        └── settings.rs      # 4 标签页设置窗口
```

## 快速构建

```bash
# 开发检查
cargo check

# Release 构建（已开启 opt-level = "z"、LTO 与 strip）
cargo build --release
```

> **Windows 注意事项**：在 Windows 本机使用 MSVC 工具链执行 `cargo build --release` 即可；如需使用按需 ETW 分应用流量统计，部分系统环境下可能需要以管理员权限运行或具备 Performance Log Users 权限。

## 配置示例 (`config.toml`)

程序首次保存设置后会在工作目录生成 `config.toml`，包含布局、透明度、刷新间隔及插件配置：

```toml
layout_mode = "Horizontal"
always_on_top = true
lock_position = false
mouse_through = false
auto_hide_edge = true
opacity = 85
refresh_interval_ms = 1000
traffic_mode = "OnDemand"
top_process_count = 8

[[plugins]]
enabled = true
name = "天气"
url = "https://api.open-meteo.com/v1/forecast?latitude=31.23&longitude=121.47&current_weather=true"
interval_secs = 900
json_path = "current_weather.temperature"
format = "{value}°C"
# 可选：内置值处理规则（trim / collapse_spaces / keep_number）
# value_filters = ["trim", "collapse_spaces"]
# 可选：多条自定义正则替换，按顺序执行（如去掉正号）
# value_replacements = [{ pattern = "\\+(\\d)", replacement = "$1" }]
```
