//! Dedicated OpenCoder Env (`ior-desktop-ui`) and CLI registration provisioning.
//!
//! Creates and maintains a scenario-exclusive OpenCoder configuration Env at
//! `~/.opencoder/envs/ior-desktop-ui/` with `ior-desktop` registered in
//! `cli.json` (`enabled: true`, `inject_to: ["all"]`) and `chrome-headless`
//! disabled in `skills.json`, bound exclusively to `ior`'s dedicated voice-UI
//! workspace (`~/.local/share/fcitx5/ior/opencoder-ui/.opencoder/config.json`)
//! so global OpenCoder config and other coding repos remain completely untouched.

use std::fs;
use std::path::{Path, PathBuf};

/// Scenario-exclusive OpenCoder Env name (`~/.opencoder/envs/ior-desktop-ui`).
pub const DEDICATED_ENV_NAME: &str = "ior-desktop-ui";

const CLI_ENTRY_NAME: &str = "ior-desktop";

const IOR_DESKTOP_CLI_DOC: &str = "\
# `ior-desktop` — Linux Wayland 桌面 UI 与 Computer Use CLI\n\
\n\
当前会话运行在专属桌面 UI 控制环境（Env `ior-desktop-ui`）中。所有截屏看图、获取点击坐标、鼠标点击/拖拽滑动/滚轮、键盘输入、窗口管理均通过已注册的 `ior-desktop` CLI 完成。\n\
\n\
## 1. 如何截屏并获取可点击坐标（核心必读）\n\
- **一键截屏 + 多模态理解状态 + 获取精确点击坐标（首选）**：\n\
  `ior-desktop see \"<要查看的状态或要寻找的按钮/输入框>\"`\n\
  - 自动以 1:1 逻辑分辨率截屏（与点击坐标完全一致，例如 `1920x1280`），叠加 100px/200px 坐标网格与数字标尺，交给多模态视觉模型分析并直接返回当前 UI 状态与目标控件中心逻辑坐标 `(x, y)`。\n\
  - 局部放大查看小按钮/密集文本：`ior-desktop see --region x,y,w,h \"<问题>\"`\n\
  - 不加网格：`--no-grid`；保留截图文件：`--keep-image`；指定视觉模型：`--model <provider/model>`。\n\
- **仅截取 1:1 逻辑分辨率 PNG**：\n\
  `ior-desktop screenshot [--grid] [--region x,y,w,h] [--out /tmp/shot.png]`\n\
- **查看逻辑屏幕尺寸与坐标原点**：\n\
  `ior-desktop screen`（输出如 `desktop\\t1920x1280\\torigin=0,0`）\n\
\n\
## 2. 点击、拖拽滑动、滚轮与键盘输入（坐标与 `see`/`screen` 1:1 一致）\n\
- 单击 / 双击 / 右键 / 移动：\n\
  `ior-desktop click <x> <y>`（可选 `--button left|right|middle`、`--double`、`--count N`）\n\
  `ior-desktop double-click <x> <y>` / `ior-desktop right-click <x> <y>` / `ior-desktop move <x> <y>`\n\
- 拖拽 / 滑动手势：\n\
  `ior-desktop drag <x1> <y1> <x2> <y2> [--steps 20] [--duration-ms 300]`（别名 `swipe`）\n\
- 滚轮滚动（支持 `--at x y` 先定位到目标窗格再滚）：\n\
  `ior-desktop scroll <up|down|left|right> [steps] [--at x y]`\n\
- 快捷键与功能键：\n\
  `ior-desktop key <combo> [combo2 ...]`（如 `Return`、`Escape`、`Tab`、`BackSpace`、`ctrl+l`、`ctrl+t`、`ctrl+w`、`alt+Left`、`Page_Down`）\n\
- 输入中英文文本 / URL（默认走剪贴板粘贴，避开中文输入法预编辑拦截并自动适配终端 `ctrl+shift+v` / GUI `ctrl+v`）：\n\
  `ior-desktop type [--enter] <text>`（密码框等禁止粘贴场景加 `--keys`）\n\
- 剪贴板与等待：\n\
  `ior-desktop clipboard get` / `ior-desktop clipboard set <text>` / `ior-desktop wait <ms>`\n\
\n\
## 3. 打开应用 / 网页与前台窗口控制（禁止裸 `setsid`/`nohup` 与无头模式）\n\
- 打开网页并前置：`ior-desktop open-url --browser firefox <url>` / `ior-desktop open-url --browser chrome <url>`\n\
- 启动 GUI 应用并前置：`ior-desktop launch <app> [args...]`（经 `systemd-run --user --no-block --collect` 脱离监督器并置顶）\n\
- 枚举/切窗/控制：`ior-desktop windows`、`ior-desktop focus <name>`、`ior-desktop minimize|maximize|unmaximize|fullscreen|close <name>`\n\
\n\
## 4. 标准 Computer Use 执行闭环\n\
1. 先 `ior-desktop windows` / `ior-desktop focus <应用>` 确保目标窗口在前台可见；\n\
2. 不确定界面状态或坐标时，先调用 `ior-desktop see \"描述当前状态并给出<目标控件>的精确逻辑坐标\"`；\n\
3. 用返回的 `(x, y)` 执行 `ior-desktop click <x> <y>`、`type --enter`、`scroll`、`drag` 或 `key`；\n\
4. `ior-desktop wait 500` 后再次 `ior-desktop see` 或 `ior-desktop windows` 确认结果，用简洁中文汇报。";

const WORKSPACE_AGENTS_MD: &str = "\
# ior 桌面 UI 语音控制专属工作区（Env: `ior-desktop-ui`）\n\
\n\
你当前正运行在用户的实时 Linux 图形桌面 UI 环境中（非无头终端）。\n\
本工作区已绑定专属 OpenCoder Env `ior-desktop-ui`，并在 `Registered CLI` 中注册了 `ior-desktop`。\n\
\n\
- 严禁使用无头模式（如 `chrome-headless` / `--headless`）或裸 `setsid`/`nohup` 启动 GUI 应用。\n\
- 凡涉及看屏、找点击坐标、点击、滑动/拖拽、滚轮、输入文本、切换窗口或打开网页，一律使用已注册的 `ior-desktop` CLI（先 `ior-desktop see` 截屏定位坐标，再 `click`/`type`/`scroll`/`drag`/`key`，最后核验）。\n\
- 回复保持简洁中文，直接汇报实际完成的 UI 操作结果。\n";

/// Dedicated voice-UI workspace directory used when `[opencoder].workdir` is empty.
pub fn default_ui_workspace_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("ior")
                .join("opencoder-ui");
        }
        return PathBuf::from(".");
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg)
                .join("fcitx5")
                .join("ior")
                .join("opencoder-ui");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("fcitx5")
                .join("ior")
                .join("opencoder-ui");
        }
        PathBuf::from(".")
    }
}

/// Root directory where OpenCoder loads named Envs (`~/.opencoder/envs`).
pub fn opencoder_envs_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join(".opencoder").join("envs"))
}

/// Renders the `cli.json` payload registering `ior-desktop` with `enabled: true`
/// and `inject_to: ["all"]`.
pub fn render_cli_json() -> String {
    let escaped = json_escape(IOR_DESKTOP_CLI_DOC);
    format!(
        "{{\n  \"{CLI_ENTRY_NAME}\": {{\n    \"enabled\": true,\n    \"inject_to\": [\"all\"],\n    \"content\": \"{escaped}\"\n  }}\n}}\n"
    )
}

/// Renders the `skills.json` payload disabling `chrome-headless` inside this
/// dedicated UI-control Env.
pub fn render_skills_json() -> &'static str {
    "{\n  \"chrome-headless\": {\n    \"enabled\": false\n  }\n}\n"
}

/// Renders `.opencoder/config.json` binding the dedicated workspace exclusively
/// to `project.env = "ior-desktop-ui"`.
pub fn render_workspace_config_json() -> String {
    format!("{{\n  \"project\": {{\n    \"env\": \"{DEDICATED_ENV_NAME}\"\n  }}\n}}\n")
}

/// Ensures the scenario-exclusive OpenCoder Env (`ior-desktop-ui`) and its
/// dedicated workspace binding exist and carry the latest `ior-desktop` CLI
/// registration.
pub fn ensure_dedicated_env(workspace_dir: &Path) {
    let Some(envs_root) = opencoder_envs_root() else {
        return;
    };
    if let Err(err) = ensure_dedicated_env_at(&envs_root, workspace_dir) {
        eprintln!(
            "ior: opencoder: failed to provision dedicated Env '{DEDICATED_ENV_NAME}': {err}"
        );
    }
}

/// Pure, testable provisioning entry point accepting explicit `envs_root` and
/// `workspace_dir` paths.
pub fn ensure_dedicated_env_at(envs_root: &Path, workspace_dir: &Path) -> Result<(), String> {
    let env_dir = envs_root.join(DEDICATED_ENV_NAME);
    fs::create_dir_all(&env_dir).map_err(|e| format!("create {}: {e}", env_dir.display()))?;

    // Always sync `cli.json` so `ior-desktop` CLI docs stay up to date.
    write_if_changed(&env_dir.join("cli.json"), &render_cli_json())?;

    // Seed `config.json` and `skills.json` only if missing so user overrides persist.
    write_if_missing(&env_dir.join("config.json"), "{}\n")?;
    write_if_missing(&env_dir.join("skills.json"), render_skills_json())?;

    // Bind dedicated workspace exclusively to this Env (`project.env`).
    let ws_oc_dir = workspace_dir.join(".opencoder");
    fs::create_dir_all(&ws_oc_dir).map_err(|e| format!("create {}: {e}", ws_oc_dir.display()))?;
    write_if_missing(
        &ws_oc_dir.join("config.json"),
        &render_workspace_config_json(),
    )?;
    write_if_missing(&workspace_dir.join("AGENTS.md"), WORKSPACE_AGENTS_MD)?;
    Ok(())
}

fn write_if_missing(path: &Path, content: &str) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    write_atomic(path, content)
}

fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    write_atomic(path, content)
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("missing parent for {}", path.display()))?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("ior-env"),
        std::process::id()
    ));
    fs::write(&tmp, content).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename {} -> {}: {e}", tmp.display(), path.display())
    })
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 32);
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}
