//! Live graphical desktop UI environment detection and OpenCoder startup
//! `--prompt-file` builder.
//!
//! Ensures every `Ctrl+K` OpenCoder session starts with an explicit system
//! prompt declaring that it is operating directly inside the user's live
//! graphical desktop UI (not a headless CLI/server), together with detected
//! display/compositor metadata, available UI control utilities, and an initial
//! window snapshot.

use std::fmt::Write as _;
use std::process::Command;
#[cfg(target_os = "linux")]
use std::process::Stdio;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
const WINDOW_PROBE_TIMEOUT: Duration = Duration::from_millis(300);
#[cfg(target_os = "linux")]
const WINDOW_POLL_TICK: Duration = Duration::from_millis(10);
const MAX_SNAPSHOT_WINDOWS: usize = 24;

#[cfg(target_os = "linux")]
const LINUX_UI_TOOLS: &[&str] = &[
    "ior-desktop",
    "wl-copy",
    "wl-paste",
    "grim",
    "slurp",
    "xdotool",
    "ydotool",
    "wtype",
    "notify-send",
    "xdg-open",
    "m0-firefox-launch",
    "m0-chrome-launch",
    "m0-file-manager",
    "m0-settings",
];

#[cfg(target_os = "macos")]
const MACOS_UI_TOOLS: &[&str] = &["open", "osascript", "pbcopy", "pbpaste", "screencapture"];

/// Pure snapshot of the user's graphical desktop UI environment at session start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEnvSnapshot {
    pub os: &'static str,
    pub session_type: String,
    pub desktop: String,
    pub wayland_display: String,
    pub x11_display: String,
    pub screen_geometry: String,
    pub has_ior_desktop: bool,
    pub desktop_tools: Vec<String>,
    pub open_windows: Vec<String>,
}

/// Captures live graphical desktop metadata for the current process environment.
pub fn capture_live_env() -> DesktopEnvSnapshot {
    #[cfg(target_os = "linux")]
    {
        capture_linux_env()
    }
    #[cfg(target_os = "macos")]
    {
        capture_macos_env()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        DesktopEnvSnapshot {
            os: std::env::consts::OS,
            session_type: "desktop-gui".to_string(),
            desktop: String::new(),
            wayland_display: String::new(),
            x11_display: String::new(),
            screen_geometry: String::new(),
            has_ior_desktop: false,
            desktop_tools: Vec::new(),
            open_windows: Vec::new(),
        }
    }
}

/// Ensures Wayland/X11/D-Bus desktop variables are populated for `opencoder`
/// so GUI launches and `ior-desktop` always reach the user's active UI session.
pub fn ensure_desktop_env(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        let runtime_dir = non_empty_env("XDG_RUNTIME_DIR").or_else(probe_linux_runtime_dir);
        let mut wayland_present = non_empty_env("WAYLAND_DISPLAY").is_some();
        if let Some(rt) = &runtime_dir {
            if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
                cmd.env("XDG_RUNTIME_DIR", rt);
            }
            if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
                let bus = format!("{rt}/bus");
                if std::path::Path::new(&bus).exists() {
                    cmd.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={bus}"));
                }
            }
            if !wayland_present {
                if let Some(wl) = probe_wayland_socket(rt) {
                    cmd.env("WAYLAND_DISPLAY", wl);
                    cmd.env("MOZ_ENABLE_WAYLAND", "1");
                    wayland_present = true;
                }
            }
        }
        if wayland_present && std::env::var_os("XDG_SESSION_TYPE").is_none() {
            cmd.env("XDG_SESSION_TYPE", "wayland");
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cmd;
    }
}

/// Builds the startup `--prompt-file` system prompt telling OpenCoder it is
/// operating directly inside the user's live graphical desktop UI environment.
pub fn build_startup_system_prompt(env: &DesktopEnvSnapshot, user_extra: &str) -> String {
    let mut out = String::with_capacity(1800);
    out.push_str(
        "[实时图形桌面 UI 操作环境 / Live Graphical Desktop UI Environment]\n\
         你现在正运行在用户的实时图形桌面 UI 环境中（非无头终端 / 非纯 CLI 服务器），已激活专属 OpenCoder Env `ior-desktop-ui` 并注册了 `ior-desktop` CLI。\n\
         用户正在通过输入法 Ctrl+K 连续语音模式，直接让你操作当前屏幕上的图形桌面 UI（截屏看图、定位坐标、点击/拖拽滑动/滚轮、输入文本、打开/切换可见应用与浏览器网页等）。\n\n\
         [当前检测到的桌面 UI 环境]\n",
    );
    let _ = writeln!(out, "- 操作系统: {}", env.os);
    if !env.session_type.is_empty() || !env.desktop.is_empty() {
        let _ = match (env.session_type.is_empty(), env.desktop.is_empty()) {
            (false, false) => {
                writeln!(
                    out,
                    "- 图形会话: {} (桌面: {})",
                    env.session_type, env.desktop
                )
            }
            (false, true) => writeln!(out, "- 图形会话: {}", env.session_type),
            (true, false) => writeln!(out, "- 桌面环境: {}", env.desktop),
            (true, true) => Ok(()),
        };
    }
    if !env.wayland_display.is_empty() {
        let _ = writeln!(out, "- Wayland 显示: {}", env.wayland_display);
    }
    if !env.x11_display.is_empty() {
        let _ = writeln!(out, "- X11/XWayland 显示: {}", env.x11_display);
    }
    if !env.screen_geometry.is_empty() {
        let _ = writeln!(out, "- 逻辑屏幕坐标系: {}", env.screen_geometry);
    }
    if !env.desktop_tools.is_empty() {
        let _ = writeln!(out, "- 可用 UI 工具: {}", env.desktop_tools.join(", "));
    }
    if !env.open_windows.is_empty() {
        out.push_str(
            "- 会话启动时桌面可见窗口（操作或切窗前可随时运行 `ior-desktop windows` 查看实时窗口）:\n",
        );
        for line in &env.open_windows {
            let _ = writeln!(out, "  - {line}");
        }
    }

    out.push_str("\n[桌面 UI 操作核心规则]\n");
    out.push_str(
        "1. 实时可见 UI 优先、禁止无头替代：当用户要求打开浏览器、访问网页、启动或切换软件时，必须在用户当前可见的图形桌面 UI 中打开并呈现到前台，严禁使用无头模式（如 `chrome-headless` / `--headless`）或仅用 `curl` 代替，除非用户明确说明只要后台抓取数据。\n",
    );
    match env.os {
        "linux" => append_linux_rules(&mut out, env.has_ior_desktop),
        "macos" => append_macos_rules(&mut out),
        _ => {
            out.push_str("2. 启动 GUI 应用时确保脱离当前命令进程组，并将窗口激活到用户前台 UI。\n");
        }
    }
    out.push_str(
        "5. 语音容错与简洁回复：指令来自连续语音 ASR，可能含轻微同音错字（如「火狐/火胡」「GitHub/吉特哈布」），请结合桌面 UI 上下文自然理解并立即执行；完成后用简洁中文汇报实际 UI 结果。\n",
    );

    let extra = user_extra.trim();
    if !extra.is_empty() {
        out.push_str("\n[用户附加指令 / User Additional Instructions]\n");
        out.push_str(extra);
        out.push('\n');
    }
    out
}

fn append_linux_rules(out: &mut String, has_ior_desktop: bool) {
    out.push_str(
        "2. 严禁直接用裸 `setsid <app> &` 或 `nohup <app> &` 启动 GUI 应用：bash 工具监督器在命令退出时会回收全部后代进程，窗口会被立刻杀死！\n",
    );
    if has_ior_desktop {
        out.push_str(
            "3. 必须优先使用 `ior-desktop` 在用户前台 UI 中打开应用、操控窗口并执行完整 Computer Use 交互：\n\
               - 【打开应用/网页与窗口管理】（内部经 `systemd-run --user --no-block --collect` 脱离监督器，并经 Wayland 自动置顶）：\n\
                 * 打开网页：`ior-desktop open-url --browser firefox <url>` / `ior-desktop open-url --browser chrome <url>` / `ior-desktop open-url <url>`\n\
                 * 启动 GUI 应用并前置：`ior-desktop launch <app> [args...]`（如 `ior-desktop launch wechat`）\n\
                 * 查看/切窗/控制：`ior-desktop windows`、`ior-desktop focus <name>`、`ior-desktop minimize|maximize|unmaximize|fullscreen|close <name>`\n\
               - 【状态与自检】：`ior-desktop state --json [--a11y] [--som]`、`ior-desktop doctor --json`、`ior-desktop list-tools --json`、`ior-desktop describe <tool>`\n\
               - 【AT-SPI2 无障碍树与后台直达】（原生控件毫秒级直达、不抢鼠标）：`ior-desktop a11y tree --interactive-only --json`、`ior-desktop a11y find \"<词>\" --json`、`ior-desktop act <ref> --json`、`ior-desktop a11y set-text <ref> \"<文>\" --json`、`ior-desktop click --ref <ref>`\n\
               - 【视觉截图与多模态定位】（1:1 逻辑像素坐标，支持 `--som` Set-of-Marks 标号与网格标尺）：\n\
                 * 多模态看屏定位：`ior-desktop see [--som] [--region x,y,w,h] [--json] \"<问题或目标控件>\"`；仅截屏：`ior-desktop screenshot [--grid] [--som] [--json]`；屏幕：`ior-desktop screen --json`\n\
               - 【鼠标点击、拖拽滑动、滚轮、键盘与单会话批量动作 `batch`】：\n\
                 * 点击：`ior-desktop click|double-click|right-click|middle-click|triple-click <x> <y>`、`move <x> <y>`\n\
                 * 拖拽/滑动：`ior-desktop drag <x1> <y1> <x2> <y2>`（别名 `swipe`）、多点路径 `ior-desktop drag-path x1,y1 x2,y2 ...`\n\
                 * 滚轮：`ior-desktop scroll <up|down|left|right> [steps] [--at x y]`；按键：`ior-desktop key|hotkey <combo>`；输入：`ior-desktop type [--enter] [--paste|--keys] <text>`；剪贴板：`clipboard get|set`；等待：`wait <ms>`\n\
                 * 单会话批量动作（多步及 `mouse_down`/`mouse_up`/`key_down`/`key_up` 首选）：`ior-desktop batch --json '[...]'`\n\
               - 若 `ior-desktop` 不可用，则退回：`systemd-run --user --no-block --collect <app> [args...]`。\n\
             4. 观察→操作→验证闭环与前台可见性：需要点击页面元素、输入搜索词、滚动浏览或判断当前界面状态时，先用 `ior-desktop see \"...\"` 看图获取精确坐标，再执行 `click`/`type`/`scroll`/`drag`/`key`，关键步骤完成后再次 `ior-desktop see` 或 `ior-desktop windows` 确认前台 UI 结果后再回复。\n",
        );
    } else {
        out.push_str(
            "3. 启动 GUI 应用或打开网页必须使用 `systemd-run --user --no-block --collect <app> [args...]`（或 `systemd-run --user --no-block --collect xdg-open <url>`）以脱离 bash 监督器，避免窗口随命令退出被杀。\n\
             4. 若目标应用已打开，尽量将其窗口切换到当前前台 UI，确保用户肉眼可见。\n",
        );
    }
}

fn append_macos_rules(out: &mut String) {
    out.push_str(
        "2. 打开应用请使用 `open -a <AppName>`，打开网页请使用 `open <URL>`（或 `open -a Firefox <URL>` / `open -a \"Google Chrome\" <URL>`），让窗口直接呈现在前台 UI。\n\
         3. 需要切窗、前置或 UI 自动化时可使用 `osascript`，剪贴板使用 `pbcopy`/`pbpaste`。\n\
         4. 操作完成后确认目标窗口已处于前台可见状态，再简短中文汇报。\n",
    );
}

#[cfg(target_os = "linux")]
fn capture_linux_env() -> DesktopEnvSnapshot {
    let runtime_dir = non_empty_env("XDG_RUNTIME_DIR").or_else(probe_linux_runtime_dir);
    let wayland_display = non_empty_env("WAYLAND_DISPLAY")
        .or_else(|| runtime_dir.as_deref().and_then(probe_wayland_socket))
        .unwrap_or_default();
    let x11_display = non_empty_env("DISPLAY").unwrap_or_default();
    let session_type = non_empty_env("XDG_SESSION_TYPE").unwrap_or_else(|| {
        if !wayland_display.is_empty() {
            "wayland".to_string()
        } else if !x11_display.is_empty() {
            "x11".to_string()
        } else {
            "desktop-gui".to_string()
        }
    });
    let desktop = non_empty_env("XDG_CURRENT_DESKTOP")
        .or_else(|| non_empty_env("DESKTOP_SESSION"))
        .unwrap_or_default();
    let desktop_tools = detect_tools(LINUX_UI_TOOLS);
    let has_ior_desktop = desktop_tools.iter().any(|t| t == "ior-desktop");
    let open_windows = if has_ior_desktop && !cfg!(test) {
        probe_open_windows()
    } else {
        Vec::new()
    };
    let screen_geometry = if has_ior_desktop && !cfg!(test) {
        probe_screen_geometry()
    } else {
        String::new()
    };
    DesktopEnvSnapshot {
        os: "linux",
        session_type,
        desktop,
        wayland_display,
        x11_display,
        screen_geometry,
        has_ior_desktop,
        desktop_tools,
        open_windows,
    }
}

#[cfg(target_os = "macos")]
fn capture_macos_env() -> DesktopEnvSnapshot {
    DesktopEnvSnapshot {
        os: "macos",
        session_type: "macos-gui".to_string(),
        desktop: "Aqua".to_string(),
        wayland_display: String::new(),
        x11_display: String::new(),
        screen_geometry: String::new(),
        has_ior_desktop: false,
        desktop_tools: detect_tools(MACOS_UI_TOOLS),
        open_windows: Vec::new(),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn detect_tools(candidates: &[&str]) -> Vec<String> {
    candidates
        .iter()
        .filter(|tool| ::voice::capture::find_in_path(tool).is_some())
        .map(|tool| (*tool).to_string())
        .collect()
}

#[cfg(target_os = "linux")]
fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
fn probe_linux_runtime_dir() -> Option<String> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let uid = rest.split_whitespace().next()?;
            let dir = format!("/run/user/{uid}");
            if std::path::Path::new(&dir).is_dir() {
                return Some(dir);
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn probe_wayland_socket(runtime_dir: &str) -> Option<String> {
    let entries = std::fs::read_dir(runtime_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("wayland-") && !name.ends_with(".lock") {
            return Some(name);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn run_ior_desktop_probe(subcmd: &str) -> Option<String> {
    let mut cmd = Command::new("ior-desktop");
    cmd.arg(subcmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    ensure_desktop_env(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + WINDOW_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let output = child.wait_with_output().ok()?;
                return Some(String::from_utf8_lossy(&output.stdout).into_owned());
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(WINDOW_POLL_TICK);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_open_windows() -> Vec<String> {
    run_ior_desktop_probe("windows")
        .map(|s| parse_window_lines(&s))
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn probe_screen_geometry() -> String {
    run_ior_desktop_probe("screen")
        .and_then(|s| parse_screen_geometry(&s))
        .unwrap_or_default()
}

/// Extracts logical desktop bounds from `ior-desktop screen` output.
pub fn parse_screen_geometry(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let parts: Vec<&str> = line.trim().split('\t').collect();
        if parts.first() == Some(&"desktop") && parts.len() >= 3 {
            return Some(format!("{} ({})", parts[1], parts[2]));
        }
    }
    None
}

/// Parses tab-separated lines emitted by `ior-desktop windows`.
pub fn parse_window_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(MAX_SNAPSHOT_WINDOWS)
        .map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() >= 3 {
                format!("{} [{}] — {}", parts[0], parts[1], parts[2])
            } else {
                line.to_string()
            }
        })
        .collect()
}
