//! Dedicated OpenCoder Env (`ior-desktop-ui`) provisioning: isolates
//! `config.json` (Node03 `Qwen4-35B-A3B-FP8` provider + primary/`act`/`plan`
//! model), `cli.json` (`ior-desktop` with `enabled: true`, `inject_to: ["all"]`),
//! and `skills.json` (`chrome-headless: false`), bound exclusively to `ior`'s
//! dedicated voice-UI workspace (`~/.local/share/fcitx5/ior/opencoder-ui/.opencoder/config.json`)
//! so global OpenCoder config and other coding repos remain completely untouched.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Scenario-exclusive OpenCoder Env name (`~/.opencoder/envs/ior-desktop-ui`).
pub const DEDICATED_ENV_NAME: &str = "ior-desktop-ui";

/// Default provider key registered inside the dedicated UI Env `config.json`.
pub const DEFAULT_ENV_PROVIDER: &str = "node03-qwen4";

/// Default OpenAI-compatible base URL for Node03's ORLM Qwen4 server.
pub const DEFAULT_ENV_BASE_URL: &str = "http://node03:9001/v1";

/// Default model ID served by Node03's ORLM Qwen4 server.
pub const DEFAULT_ENV_MODEL: &str = "Qwen4-35B-A3B-FP8";

/// Default context window limit reported by Node03's ORLM Qwen4 server.
pub const DEFAULT_ENV_CONTEXT_LIMIT: u32 = 312_000;

/// Non-secret placeholder API key required by OpenCoder for unauthenticated LAN endpoints.
const DEFAULT_LAN_API_KEY: &str = "orlm";

const CLI_ENTRY_NAME: &str = "ior-desktop";

/// Plain-data specification for provisioning `ior`'s dedicated OpenCoder Env.
#[derive(Clone, PartialEq, Eq)]
pub struct DedicatedEnvSpec {
    pub env_name: String,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub api_key_env: String,
    pub context_limit: u32,
}

impl fmt::Debug for DedicatedEnvSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key_state = if self.api_key.trim().is_empty() {
            "<unset>"
        } else {
            "<set>"
        };
        f.debug_struct("DedicatedEnvSpec")
            .field("env_name", &self.env_name)
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &key_state)
            .field("api_key_env", &self.api_key_env)
            .field("context_limit", &self.context_limit)
            .finish()
    }
}

/// Default Env specification targeting Node03's Qwen4 (`Qwen4-35B-A3B-FP8`).
pub fn default_env_spec() -> DedicatedEnvSpec {
    DedicatedEnvSpec {
        env_name: DEDICATED_ENV_NAME.to_string(),
        provider: DEFAULT_ENV_PROVIDER.to_string(),
        base_url: DEFAULT_ENV_BASE_URL.to_string(),
        model: DEFAULT_ENV_MODEL.to_string(),
        api_key: String::new(),
        api_key_env: String::new(),
        context_limit: DEFAULT_ENV_CONTEXT_LIMIT,
    }
}

const IOR_DESKTOP_CLI_DOC: &str = "\
# `ior-desktop` — 纯 Rust 原生参考 Cua (`cua-driver`) 实现的 Linux Wayland Computer Use CLI\n\
\n\
当前会话运行在专属桌面 UI 控制环境（Env `ior-desktop-ui`）中。所有桌面状态读取、原生 AT-SPI2 无障碍控件直达、截屏与 Set-of-Marks 定位、鼠标点击/拖拽滑动/滚轮、快捷键/文本输入、单会话批量动作与 Cua JSON 工具调用均通过纯 Rust 编译的 `ior-desktop` CLI 完成（全部支持 `--json` 输出，零 Python 依赖）。\n\
\n\
## 1. 环境自检、桌面状态、工具自省与 Cua JSON 调用\n\
- 统一桌面状态快照（屏幕尺寸、当前前台窗口、全部窗口、系统托盘应用 `tray`、可选截图与 AT-SPI 控件）：\n\
  `ior-desktop state --json [--screenshot] [--grid] [--som] [--a11y]`\n\
- 环境诊断与工具自省：\n\
  `ior-desktop doctor --json` / `ior-desktop list-tools --json` / `ior-desktop describe <tool> --json`\n\
- Cua 风格 JSON 工具调用（直接传入 Cua 工具名与 JSON 参数）：\n\
  `ior-desktop call <tool> '<json>'`（如 `ior-desktop call get_screen_size '{}'`、`ior-desktop call left_click '{\"x\":960,\"y\":482}'`、`ior-desktop call hotkey '{\"keys\":[\"ctrl\",\"l\"]}'`）\n\
- 逻辑屏幕坐标系：`ior-desktop screen --json`（例如 `1920x1280`，与截屏像素和点击坐标严格 1:1）\n\
\n\
## 2. Linux AT-SPI2 无障碍树与后台直达（优先用于原生 GUI 按钮/输入框，毫秒级不抢鼠标）\n\
- 枚举交互控件并缓存引用 `e1..eN`：`ior-desktop a11y tree --interactive-only [--window <q>] --json`\n\
- 按名称/角色检索控件：`ior-desktop a11y find \"<关键词>\" [--role <r>] --json`\n\
- 后台直接触发控件（不抢鼠标指针/焦点）：`ior-desktop act <ref> [--action click] --json`\n\
- 后台直接写入文本框：`ior-desktop a11y set-text <ref> \"<文本>\" --json`\n\
- 按引用点击（screen 坐标走点击，Wayland 浮动窗自动路由 AT-SPI `act`）：`ior-desktop click --ref <ref> --json`\n\
\n\
## 3. 截屏、Set-of-Marks 标号与多模态视觉定位（用于网页、Canvas、游戏或复杂视觉界面）\n\
- **一键截屏 + 多模态理解当前状态 + 获取精确点击坐标（首选）**：\n\
  `ior-desktop see [--som] [--region x,y,w,h] [--json] \"<问题或目标控件>\"`\n\
  - 自动以 1:1 逻辑分辨率截屏并叠加 100px/200px 坐标网格标尺（`--som` 同步叠加可信 AT-SPI 标号框 `[eN]`），返回当前 UI 状态及可直接用于点击的精确逻辑坐标 `(x, y)`。\n\
  - 局部放大：`--region x,y,w,h`；保留图片：`--keep-image`；指定视觉模型：`--model <provider/model>`。\n\
- **仅保存 1:1 逻辑截图**（注意：`see` 会自动截屏，无需在 `see` 前额外调用 `screenshot`）：`ior-desktop screenshot [--grid] [--som] [--region x,y,w,h] [--out path] [--json]`\n\
\n\
## 4. 鼠标点击、拖拽滑动、滚轮、快捷键与单会话批量动作 `batch`\n\
- 单击 / 右键 / 双击 / 中键 / 三击 / 移动：\n\
  `ior-desktop click <x> <y>`、`right-click <x> <y>`、`double-click <x> <y>`、`middle-click <x> <y>`、`triple-click <x> <y>`、`move <x> <y>`\n\
- 拖拽 / 滑动与多点路径拖拽：\n\
  `ior-desktop drag <x1> <y1> <x2> <y2> [--steps 20] [--duration-ms 300]`（别名 `swipe`）\n\
  `ior-desktop drag-path <x1,y1> <x2,y2> [x3,y3 ...] [--steps 12] [--duration-ms 350]`\n\
- 滚轮滚动：`ior-desktop scroll <up|down|left|right> [steps] [--at x y]`\n\
- 快捷键与按键：`ior-desktop key <combo> ...`（别名 `hotkey`，如 `ctrl+l`、`ctrl+shift+t`、`alt+Left`、`Return`、`Page_Down`）\n\
- 输入中英文文本 / URL（默认走剪贴板粘贴避开中文输入法拦截，自动适配终端 `ctrl+shift+v` / GUI `ctrl+v`）：\n\
  `ior-desktop type [--enter] [--keys|--paste] <text>`；剪贴板：`clipboard get|set <text>`；等待：`wait <ms>`\n\
- **单会话持久化批量动作 `batch`（多步操作首选，原生支持跨步 `mouse_down`/`mouse_up` 与 `key_down`/`key_up`）**：\n\
  `ior-desktop batch --json '[{\"action\":\"click\",\"x\":400,\"y\":125},{\"action\":\"type\",\"text\":\"hello\",\"enter\":true},{\"action\":\"wait\",\"ms\":400}]'`\n\
  支持动作：`focus`/`act`/`move`/`click`/`right_click`/`double_click`/`middle_click`/`triple_click`/`mouse_down`/`mouse_up`/`drag`/`drag_path`/`scroll`/`key`/`hotkey`/`key_down`/`key_up`/`type`/`wait`。\n\
\n\
## 5. 打开应用 / 网页与前台窗口控制（严禁裸 `setsid`/`nohup` 与无头模式）\n\
- 打开网页并前置：`ior-desktop open-url --browser firefox <url>` / `open-url --browser chrome <url>`\n\
- 启动 GUI 应用并前置（若应用已打开或驻留在系统托盘，如微信/Telegram/飞书，会自动毫秒级唤醒前置，无需重复等待）：`ior-desktop launch <app> [args...]`（经 `systemd-run --user` 脱离监督器并开启 AT-SPI）\n\
- 系统托盘应用列表与一键唤醒：`ior-desktop tray [--json]`、`ior-desktop tray activate <query> [--json]`（如 `ior-desktop tray activate 微信` / `wechat`）\n\
- 窗口管理：`ior-desktop windows [--json]`、`focus <q>`（无可见窗口时自动唤醒匹配的系统托盘图标）、`minimize|maximize|unmaximize|fullscreen|close <q>`\n\
\n\
## 6. 标准 Computer Use 执行策略\n\
1. 先 `ior-desktop state --json`（或 `windows`/`focus`）确认前台窗口；\n\
2. 原生按钮/表单优先 `ior-desktop a11y find \"...\" --json` → `ior-desktop act <ref>`（毫秒级后台直达）；网页/画布/不确定位置时调 `ior-desktop see [--som] \"...\"` 获取精确 `(x, y)`；\n\
3. 连续多步交互优先合并为一条 `ior-desktop batch --json '[...]'` 降低延迟；\n\
4. 执行后用 `ior-desktop state --json` 或 `ior-desktop see` 核验结果，用简洁中文汇报。";

const WORKSPACE_AGENTS_MD: &str = "\
# ior 桌面 UI 语音控制专属工作区（Env: `ior-desktop-ui`）\n\
\n\
你当前正运行在用户的实时 Linux 图形桌面 UI 环境中（非无头终端）。\n\
本工作区已绑定专属 OpenCoder Env `ior-desktop-ui`，并在 `Registered CLI` 中注册了参考 Cua 实现的 `ior-desktop` Computer Use CLI。\n\
\n\
- 严禁使用无头模式（如 `chrome-headless` / `--headless`）或裸 `setsid`/`nohup` 启动 GUI 应用。\n\
- 观察优先用 `ior-desktop state --json`、`ior-desktop a11y find/tree --json`（原生控件毫秒级后台直达 `act`/`set-text`）或 `ior-desktop see [--som]`（多模态 1:1 逻辑坐标定位）。\n\
- 执行多步点击/输入/快捷键/按住拖拽/滚轮时优先用 `ior-desktop batch --json '[...]'` 或单命令，最后用 `state`/`see` 核验并简洁中文汇报。\n";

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

/// Renders `AGENTS.md` for the dedicated voice-UI workspace bound to `env_name`.
pub fn render_workspace_agents_md(env_name: &str) -> String {
    let name = safe_env_name(env_name);
    if name == DEDICATED_ENV_NAME {
        WORKSPACE_AGENTS_MD.to_string()
    } else {
        WORKSPACE_AGENTS_MD.replace(DEDICATED_ENV_NAME, name)
    }
}

/// Renders `~/.opencoder/envs/<env>/config.json` isolating the runtime model,
/// `modes.act`/`modes.plan` overrides, `context_limit`, and provider endpoint.
/// Returns `None` when `base_url` or `model` is empty (opting into manual Env
/// `config.json` management).
pub fn render_env_config_json(spec: &DedicatedEnvSpec) -> Option<String> {
    let provider = spec.provider.trim();
    let base_url = spec.base_url.trim();
    let model = spec.model.trim();
    if provider.is_empty() || base_url.is_empty() || model.is_empty() {
        return None;
    }
    let model_ref = format!("{provider}/{model}");
    let api_key = resolve_env_api_key(spec);
    let p_esc = json_escape(provider);
    let ref_esc = json_escape(&model_ref);
    let url_esc = json_escape(base_url);
    let model_esc = json_escape(model);
    let key_esc = json_escape(&api_key);
    let ctx_line = if spec.context_limit > 0 {
        format!("  \"context_limit\": {},\n", spec.context_limit)
    } else {
        String::new()
    };
    Some(format!(
        "{{\n\
         \x20\x20\"model\": \"{ref_esc}\",\n\
         \x20\x20\"modes\": {{\n\
         \x20\x20\x20\x20\"act\": {{\n\
         \x20\x20\x20\x20\x20\x20\"model\": \"{ref_esc}\"\n\
         \x20\x20\x20\x20}},\n\
         \x20\x20\x20\x20\"plan\": {{\n\
         \x20\x20\x20\x20\x20\x20\"model\": \"{ref_esc}\"\n\
         \x20\x20\x20\x20}}\n\
         \x20\x20}},\n\
         {ctx_line}\
         \x20\x20\"providers\": {{\n\
         \x20\x20\x20\x20\"{p_esc}\": {{\n\
         \x20\x20\x20\x20\x20\x20\"api_key\": \"{key_esc}\",\n\
         \x20\x20\x20\x20\x20\x20\"base_url\": \"{url_esc}\",\n\
         \x20\x20\x20\x20\x20\x20\"headers\": [],\n\
         \x20\x20\x20\x20\x20\x20\"model\": \"{model_esc}\",\n\
         \x20\x20\x20\x20\x20\x20\"protocol\": \"chat_completions\"\n\
         \x20\x20\x20\x20}}\n\
         \x20\x20}}\n\
         }}\n"
    ))
}

/// Renders `.opencoder/config.json` binding the dedicated workspace exclusively
/// to `project.env = "ior-desktop-ui"`.
pub fn render_workspace_config_json() -> String {
    render_workspace_config_json_for(DEDICATED_ENV_NAME)
}

/// Renders `.opencoder/config.json` binding the workspace to `env_name`.
pub fn render_workspace_config_json_for(env_name: &str) -> String {
    let escaped = json_escape(safe_env_name(env_name));
    format!("{{\n  \"project\": {{\n    \"env\": \"{escaped}\"\n  }}\n}}\n")
}

/// Ensures the default dedicated OpenCoder Env (`ior-desktop-ui`, Node03 Qwen4)
/// and workspace binding exist and stay synchronized.
pub fn ensure_dedicated_env(workspace_dir: &Path) {
    ensure_dedicated_env_with_spec(workspace_dir, &default_env_spec());
}

/// Ensures the configured dedicated OpenCoder Env and workspace binding exist
/// and stay synchronized (`config.json` + `cli.json` + `skills.json`).
pub fn ensure_dedicated_env_with_spec(workspace_dir: &Path, spec: &DedicatedEnvSpec) {
    let Some(envs_root) = opencoder_envs_root() else {
        return;
    };
    if let Err(err) = ensure_dedicated_env_with_spec_at(&envs_root, workspace_dir, spec) {
        let name = safe_env_name(&spec.env_name);
        eprintln!("ior: opencoder: failed to provision dedicated Env '{name}': {err}");
    }
}

/// Pure, testable provisioning entry point using the default Node03 Qwen4 spec.
pub fn ensure_dedicated_env_at(envs_root: &Path, workspace_dir: &Path) -> Result<(), String> {
    ensure_dedicated_env_with_spec_at(envs_root, workspace_dir, &default_env_spec())
}

/// Pure, testable provisioning entry point accepting explicit `envs_root`,
/// `workspace_dir`, and [`DedicatedEnvSpec`].
pub fn ensure_dedicated_env_with_spec_at(
    envs_root: &Path,
    workspace_dir: &Path,
    spec: &DedicatedEnvSpec,
) -> Result<(), String> {
    let env_name = safe_env_name(&spec.env_name);
    let env_dir = envs_root.join(env_name);
    fs::create_dir_all(&env_dir).map_err(|e| format!("create {}: {e}", env_dir.display()))?;

    // Sync `cli.json` so `ior-desktop` CLI docs stay up to date.
    write_if_changed(&env_dir.join("cli.json"), &render_cli_json(), false)?;

    // Sync `config.json` (0600) when a managed model/base_url is configured;
    // otherwise seed `{}` only if missing so manual user overrides persist.
    let cfg_path = env_dir.join("config.json");
    match render_env_config_json(spec) {
        Some(rendered) => write_if_changed(&cfg_path, &rendered, true)?,
        None => write_if_missing(&cfg_path, "{}\n", true)?,
    }

    // Seed `skills.json` only if missing so user skill toggles persist.
    write_if_missing(&env_dir.join("skills.json"), render_skills_json(), false)?;

    // Bind dedicated workspace exclusively to this Env (`project.env`).
    let ws_oc_dir = workspace_dir.join(".opencoder");
    fs::create_dir_all(&ws_oc_dir).map_err(|e| format!("create {}: {e}", ws_oc_dir.display()))?;
    write_if_changed(
        &ws_oc_dir.join("config.json"),
        &render_workspace_config_json_for(env_name),
        false,
    )?;
    write_if_changed(
        &workspace_dir.join("AGENTS.md"),
        &render_workspace_agents_md(env_name),
        false,
    )?;
    Ok(())
}

/// Extracts the host portion of an `http://` or `https://` URL.
pub fn extract_url_host(url: &str) -> Option<String> {
    let rest = url
        .trim()
        .strip_prefix("http://")
        .or_else(|| url.trim().strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        bracketed.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    let clean = host.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

/// True for loopback, single-label LAN hostnames (e.g. `node03`), `.local`/`.lan`/
/// `.internal`, and RFC1918 private IPv4 addresses that should bypass HTTP/SOCKS proxies.
pub fn should_bypass_proxy_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    if h == "localhost"
        || h == "::1"
        || !h.contains('.')
        || h.ends_with(".local")
        || h.ends_with(".lan")
        || h.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = h.parse::<Ipv4Addr>() {
        return ip.is_loopback() || ip.is_private() || ip.is_link_local();
    }
    false
}

/// Appends `host` into a comma-separated `NO_PROXY` list without duplicates.
pub fn merge_no_proxy(existing: Option<&str>, host: &str) -> String {
    let mut entries: Vec<String> = existing
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if entries.is_empty() {
        entries.extend(["localhost", "127.0.0.1", "::1"].map(String::from));
    }
    if !entries.iter().any(|e| e.eq_ignore_ascii_case(host)) {
        entries.push(host.to_string());
    }
    entries.join(",")
}

/// Ensures `NO_PROXY`/`no_proxy` bypasses system HTTP/SOCKS proxies for LAN
/// model endpoints (e.g. `http://node03:9001/v1`) when spawning `opencoder`.
pub fn apply_lan_no_proxy(cmd: &mut Command, base_url: &str) {
    let Some(host) = extract_url_host(base_url) else {
        return;
    };
    if !should_bypass_proxy_host(&host) {
        return;
    }
    let existing = std::env::var("NO_PROXY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("no_proxy")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    let merged = merge_no_proxy(existing.as_deref(), &host);
    cmd.env("NO_PROXY", &merged);
    cmd.env("no_proxy", &merged);
}

fn safe_env_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    let ok = !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        trimmed
    } else {
        DEDICATED_ENV_NAME
    }
}

fn resolve_env_api_key(spec: &DedicatedEnvSpec) -> String {
    let direct = spec.api_key.trim();
    if !direct.is_empty() {
        return direct.to_string();
    }
    let env_var = spec.api_key_env.trim();
    if !env_var.is_empty() {
        return format!("{{{env_var}}}");
    }
    DEFAULT_LAN_API_KEY.to_string()
}

fn write_if_missing(path: &Path, content: &str, private: bool) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    write_atomic(path, content, private)
}

fn write_if_changed(path: &Path, content: &str, private: bool) -> Result<(), String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(());
        }
    }
    write_atomic(path, content, private)
}

fn write_atomic(path: &Path, content: &str, private: bool) -> Result<(), String> {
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
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&tmp)
        .map_err(|e| format!("open {}: {e}", tmp.display()))?;
    if let Err(e) = file.write_all(content.as_bytes()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", tmp.display()));
    }
    drop(file);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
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
