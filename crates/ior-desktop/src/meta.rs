//! Cua-aligned diagnostics, tool catalog introspection, and unified desktop
//! state snapshot (`doctor`, `list-tools`, `describe`, `state`).

use std::path::Path;

use crate::a11y;
use crate::cairo_grid::{
    capture_logical_screenshot, draw_som_boxes_on_png, make_temp_desktop_path,
};
use crate::input_parse::has_flag;
use crate::json::{json_obj, obj_get, obj_str, parse_json, to_json, JsonVal};
use crate::tray::{query_tray, tray_item_to_json};

#[cfg(not(target_os = "linux"))]
use crate::platform_stub::{
    detect_wayland_display, probe_wayland_caps, query_screen, query_windows, window_to_json,
    WaylandCaps,
};
#[cfg(target_os = "linux")]
use crate::{
    wl_display::{detect_wayland_display, probe_wayland_caps, WaylandCaps},
    wl_screen::query_screen,
    wl_windows::{query_windows, window_to_json},
};

pub struct ToolDescriptor {
    pub name: &'static str,
    pub category: &'static str,
    pub summary: &'static str,
    pub usage: &'static str,
    pub example: &'static str,
}

pub const TOOLS: &[ToolDescriptor] = &[
    ToolDescriptor { name: "doctor", category: "diagnostics", summary: "Check Wayland protocols, screenshot/clipboard tools, native AT-SPI2, and OpenCoder Env", usage: "ior-desktop doctor [--json]", example: "ior-desktop doctor --json" },
    ToolDescriptor { name: "state", category: "perception", summary: "Unified desktop snapshot: logical screen, active/open windows, optional screenshot/a11y", usage: "ior-desktop state [--json] [--screenshot] [--grid] [--som] [--a11y]", example: "ior-desktop state --json --a11y" },
    ToolDescriptor { name: "list-tools", category: "introspection", summary: "List all available Computer Use CLI tools", usage: "ior-desktop list-tools [--json]", example: "ior-desktop list-tools --json" },
    ToolDescriptor { name: "describe", category: "introspection", summary: "Describe arguments and examples for a specific tool", usage: "ior-desktop describe <tool> [--json]", example: "ior-desktop describe batch --json" },
    ToolDescriptor { name: "call", category: "orchestration", summary: "Invoke any Cua Computer Use tool via JSON payload", usage: "ior-desktop call <tool> '<json>'", example: "ior-desktop call left_click '{\"x\":960,\"y\":482}'" },
    ToolDescriptor { name: "screen", category: "perception", summary: "Query logical desktop bounds, origin, and per-output scale", usage: "ior-desktop screen [--json]", example: "ior-desktop screen --json" },
    ToolDescriptor { name: "windows", category: "window", summary: "List open Wayland/XWayland toplevel windows and state flags", usage: "ior-desktop windows [--json]", example: "ior-desktop windows --json" },
    ToolDescriptor { name: "tray", category: "window", summary: "List or activate Linux system tray (StatusNotifierItem) apps such as WeChat/Telegram", usage: "ior-desktop tray [list | activate <query>] [--json]", example: "ior-desktop tray activate wechat --json" },
    ToolDescriptor { name: "focus", category: "window", summary: "Unminimize/activate matching window or wake tray-minimized app to foreground UI", usage: "ior-desktop focus <query>", example: "ior-desktop focus wechat" },
    ToolDescriptor { name: "minimize", category: "window", summary: "Minimize matching window", usage: "ior-desktop minimize <query>", example: "ior-desktop minimize firefox" },
    ToolDescriptor { name: "maximize", category: "window", summary: "Maximize and activate matching window", usage: "ior-desktop maximize <query>", example: "ior-desktop maximize firefox" },
    ToolDescriptor { name: "unmaximize", category: "window", summary: "Restore maximized window", usage: "ior-desktop unmaximize <query>", example: "ior-desktop unmaximize firefox" },
    ToolDescriptor { name: "fullscreen", category: "window", summary: "Toggle/set fullscreen on matching window", usage: "ior-desktop fullscreen <query>", example: "ior-desktop fullscreen firefox" },
    ToolDescriptor { name: "close", category: "window", summary: "Close matching window", usage: "ior-desktop close <query>", example: "ior-desktop close firefox" },
    ToolDescriptor { name: "launch", category: "app", summary: "Launch GUI app detached under systemd --user and focus it", usage: "ior-desktop launch [--wait <q>|--no-wait] <cmd> [args...]", example: "ior-desktop launch wechat" },
    ToolDescriptor { name: "open-url", category: "app", summary: "Open URL in live visible desktop browser and focus it", usage: "ior-desktop open-url [--browser firefox|chrome] <url>", example: "ior-desktop open-url --browser firefox https://github.com" },
    ToolDescriptor { name: "screenshot", category: "perception", summary: "Capture 1:1 logical PNG with optional coordinate grid or SoM boxes", usage: "ior-desktop screenshot [--grid] [--som] [--region x,y,w,h] [--out path] [--json]", example: "ior-desktop screenshot --grid --som" },
    ToolDescriptor { name: "see", category: "perception", summary: "Capture annotated screenshot and analyze UI state/coordinates via multimodal VLM", usage: "ior-desktop see [--no-grid] [--som] [--region x,y,w,h] [--model m] [--json] [question]", example: "ior-desktop see \"找到搜索框坐标\"" },
    ToolDescriptor { name: "a11y", category: "accessibility", summary: "Query Linux AT-SPI2 UI tree natively (zero Python), find elements, or invoke actions/text", usage: "ior-desktop a11y <tree|find|act|set-text> [args...]", example: "ior-desktop a11y tree --interactive-only --json" },
    ToolDescriptor { name: "act", category: "accessibility", summary: "Invoke cached AT-SPI element ref eN in background (no cursor warp)", usage: "ior-desktop act <ref> [--action <name>] [--json]", example: "ior-desktop act e3" },
    ToolDescriptor { name: "move", category: "pointer", summary: "Move pointer to logical (x, y)", usage: "ior-desktop move <x> <y> [--json]", example: "ior-desktop move 960 640" },
    ToolDescriptor { name: "click", category: "pointer", summary: "Click logical (x, y) or cached --ref eN (left/right/middle, single/multi)", usage: "ior-desktop click [--button left|right|middle] [--double|--count N] [--ref eN | <x> <y>] [--json]", example: "ior-desktop click 960 482" },
    ToolDescriptor { name: "right-click", category: "pointer", summary: "Right-click at logical (x, y)", usage: "ior-desktop right-click <x> <y> [--json]", example: "ior-desktop right-click 960 482" },
    ToolDescriptor { name: "double-click", category: "pointer", summary: "Double-click at logical (x, y)", usage: "ior-desktop double-click <x> <y> [--json]", example: "ior-desktop double-click 960 482" },
    ToolDescriptor { name: "middle-click", category: "pointer", summary: "Middle-click at logical (x, y)", usage: "ior-desktop middle-click <x> <y> [--json]", example: "ior-desktop middle-click 960 482" },
    ToolDescriptor { name: "triple-click", category: "pointer", summary: "Triple-click at logical (x, y) to select line/paragraph", usage: "ior-desktop triple-click <x> <y> [--json]", example: "ior-desktop triple-click 960 482" },
    ToolDescriptor { name: "drag", category: "pointer", summary: "Smooth click-and-drag / swipe from (x1,y1) to (x2,y2)", usage: "ior-desktop drag <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS] [--json]", example: "ior-desktop drag 860 820 1060 820" },
    ToolDescriptor { name: "drag-path", category: "pointer", summary: "Multi-waypoint smooth drag through x1,y1 x2,y2 [x3,y3 ...]", usage: "ior-desktop drag-path <x1,y1> <x2,y2> [x3,y3 ...] [--steps N] [--duration-ms MS] [--json]", example: "ior-desktop drag-path 100,100 300,100 300,300" },
    ToolDescriptor { name: "scroll", category: "pointer", summary: "Scroll up/down/left/right with optional target pointer position", usage: "ior-desktop scroll <up|down|left|right> [steps] [--at x y] [--step-px N] [--json]", example: "ior-desktop scroll down 8 --at 960 640" },
    ToolDescriptor { name: "key", category: "keyboard", summary: "Send key or modifier chord(s) via Wayland virtual keyboard", usage: "ior-desktop key <combo> [combo2 ...] [--json]", example: "ior-desktop key ctrl+l" },
    ToolDescriptor { name: "hotkey", category: "keyboard", summary: "Alias for `key` matching Cua hotkey semantics", usage: "ior-desktop hotkey <combo> [combo2 ...] [--json]", example: "ior-desktop hotkey ctrl+shift+t" },
    ToolDescriptor { name: "type", category: "keyboard", summary: "Type Unicode/ASCII text (IME-safe paste by default, --keys for raw keystrokes)", usage: "ior-desktop type [--enter] [--paste|--keys] [--json] <text>", example: "ior-desktop type --enter \"hello 世界\"" },
    ToolDescriptor { name: "clipboard", category: "clipboard", summary: "Read or write Wayland clipboard text", usage: "ior-desktop clipboard <get|set <text>>", example: "ior-desktop clipboard get" },
    ToolDescriptor { name: "batch", category: "orchestration", summary: "Execute multi-step JSON action array in one persistent Wayland session (supports mouse_down/mouse_up/key_down/key_up)", usage: "ior-desktop batch [--json] <json-array|@file|->", example: "ior-desktop batch '[{\"action\":\"key_down\",\"key\":\"ctrl\"},{\"action\":\"key\",\"key\":\"a\"},{\"action\":\"key_up\",\"key\":\"ctrl\"}]'" },
    ToolDescriptor { name: "wait", category: "orchestration", summary: "Sleep bounded milliseconds between UI transitions", usage: "ior-desktop wait <ms>", example: "ior-desktop wait 500" },
];

pub fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn find_executable_on_path(bin: &str) -> bool {
    if bin.is_empty() {
        return false;
    }
    if bin.contains('/') {
        return is_executable(Path::new(bin));
    }
    let Ok(path_env) = std::env::var("PATH") else {
        return false;
    };
    std::env::split_paths(&path_env).any(|dir| is_executable(&dir.join(bin)))
}

fn tool_to_json(t: &ToolDescriptor) -> JsonVal {
    json_obj(vec![
        ("name", JsonVal::Str(t.name.into())),
        ("category", JsonVal::Str(t.category.into())),
        ("summary", JsonVal::Str(t.summary.into())),
        ("usage", JsonVal::Str(t.usage.into())),
        ("example", JsonVal::Str(t.example.into())),
    ])
}

pub fn cmd_doctor(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let wl_disp = detect_wayland_display().unwrap_or_default();
    let wl: WaylandCaps = probe_wayland_caps();
    let scr = query_screen();
    let has_screen = scr.is_some();
    let (sw, sh, ox, oy) = scr
        .as_ref()
        .map_or((0, 0, 0, 0), |s| (s.width, s.height, s.min_x, s.min_y));
    let has_grim = find_executable_on_path("grim");
    let has_wl_copy = find_executable_on_path("wl-copy");
    let has_wl_paste = find_executable_on_path("wl-paste");
    let has_opencoder = find_executable_on_path("opencoder");
    let has_atspi_native = a11y::is_native_atspi_available();
    let has_atspi_bus = a11y::detect_atspi_bus();
    let env_dir = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|h| format!("{h}/.opencoder/envs/ior-desktop-ui"))
        .unwrap_or_default();
    let env_cli_path = if env_dir.is_empty() {
        String::new()
    } else {
        format!("{env_dir}/cli.json")
    };
    let env_cfg_path = if env_dir.is_empty() {
        String::new()
    } else {
        format!("{env_dir}/config.json")
    };
    let env_skills_path = if env_dir.is_empty() {
        String::new()
    } else {
        format!("{env_dir}/skills.json")
    };
    let has_env_cli = !env_cli_path.is_empty() && Path::new(&env_cli_path).exists();
    let has_env_cfg = !env_cfg_path.is_empty() && Path::new(&env_cfg_path).exists();
    let has_env_skills = !env_skills_path.is_empty() && Path::new(&env_skills_path).exists();
    let (env_model, env_base_url) = if has_env_cfg {
        read_env_model_summary(&env_cfg_path)
    } else {
        (String::new(), String::new())
    };
    let ok = wl.connected
        && wl.seat
        && wl.foreign_toplevel
        && wl.virtual_pointer
        && wl.virtual_keyboard
        && has_screen
        && has_grim
        && has_wl_copy;

    if json_out {
        let payload = json_obj(vec![
            ("ok", JsonVal::Bool(ok)),
            ("runtime", JsonVal::Str("rust-native".into())),
            (
                "wayland",
                json_obj(vec![
                    ("display", JsonVal::Str(wl_disp)),
                    ("connected", JsonVal::Bool(wl.connected)),
                    ("seat", JsonVal::Bool(wl.seat)),
                    ("foreign_toplevel", JsonVal::Bool(wl.foreign_toplevel)),
                    (
                        "foreign_toplevel_ver",
                        JsonVal::Int(i64::from(wl.toplevel_ver)),
                    ),
                    ("virtual_pointer", JsonVal::Bool(wl.virtual_pointer)),
                    (
                        "virtual_pointer_ver",
                        JsonVal::Int(i64::from(wl.pointer_ver)),
                    ),
                    ("virtual_keyboard", JsonVal::Bool(wl.virtual_keyboard)),
                    (
                        "virtual_keyboard_ver",
                        JsonVal::Int(i64::from(wl.keyboard_ver)),
                    ),
                    ("xdg_output", JsonVal::Bool(wl.xdg_output)),
                    ("xdg_output_ver", JsonVal::Int(i64::from(wl.xdg_output_ver))),
                ]),
            ),
            (
                "screen",
                json_obj(vec![
                    ("ok", JsonVal::Bool(has_screen)),
                    ("width", JsonVal::Int(i64::from(sw))),
                    ("height", JsonVal::Int(i64::from(sh))),
                    ("origin_x", JsonVal::Int(i64::from(ox))),
                    ("origin_y", JsonVal::Int(i64::from(oy))),
                ]),
            ),
            (
                "tools",
                json_obj(vec![
                    ("grim", JsonVal::Bool(has_grim)),
                    ("wl_copy", JsonVal::Bool(has_wl_copy)),
                    ("wl_paste", JsonVal::Bool(has_wl_paste)),
                    ("opencoder", JsonVal::Bool(has_opencoder)),
                ]),
            ),
            (
                "accessibility",
                json_obj(vec![
                    ("atspi_native", JsonVal::Bool(has_atspi_native)),
                    ("atspi_bus", JsonVal::Bool(has_atspi_bus)),
                ]),
            ),
            (
                "opencoder_env",
                json_obj(vec![
                    ("name", JsonVal::Str("ior-desktop-ui".into())),
                    ("cli_registered", JsonVal::Bool(has_env_cli)),
                    ("cli_path", JsonVal::Str(env_cli_path)),
                    ("config_present", JsonVal::Bool(has_env_cfg)),
                    ("config_path", JsonVal::Str(env_cfg_path)),
                    ("skills_present", JsonVal::Bool(has_env_skills)),
                    ("model", JsonVal::Str(env_model)),
                    ("base_url", JsonVal::Str(env_base_url)),
                ]),
            ),
        ]);
        println!("{}", to_json(&payload));
        return i32::from(!ok);
    }

    println!(
        "status\t{}\truntime=rust-native",
        if ok { "ok" } else { "degraded" }
    );
    println!(
        "wayland\tdisplay={wl_disp}\tseat={}\ttoplevel=v{}\tpointer=v{}\tkeyboard=v{}\txdg_output=v{}",
        wl.seat, wl.toplevel_ver, wl.pointer_ver, wl.keyboard_ver, wl.xdg_output_ver
    );
    println!("screen\t{sw}x{sh}\torigin={ox},{oy}");
    println!("tools\tgrim={has_grim}\twl-copy={has_wl_copy}\twl-paste={has_wl_paste}\topencoder={has_opencoder}");
    println!("a11y\tnative={has_atspi_native}\tbus={has_atspi_bus}");
    println!(
        "opencoder_env\tior-desktop-ui\tcli_registered={has_env_cli}\tconfig_present={has_env_cfg}\tskills_present={has_env_skills}\tmodel={}\tbase_url={}",
        if env_model.is_empty() { "-" } else { &env_model },
        if env_base_url.is_empty() { "-" } else { &env_base_url }
    );
    i32::from(!ok)
}

fn read_env_model_summary(config_path: &str) -> (String, String) {
    let Ok(raw) = std::fs::read_to_string(config_path) else {
        return (String::new(), String::new());
    };
    let Ok(val) = parse_json(&raw) else {
        return (String::new(), String::new());
    };
    let model = obj_str(&val, "model").unwrap_or("").to_string();
    let base_url = model
        .split_once('/')
        .and_then(|(prov, _)| obj_get(&val, "providers").and_then(|p| obj_get(p, prov)))
        .and_then(|p| obj_str(p, "base_url"))
        .unwrap_or("")
        .to_string();
    (model, base_url)
}

pub fn cmd_list_tools(args: &[String]) -> i32 {
    if has_flag(args, "--json") {
        let arr: Vec<JsonVal> = TOOLS.iter().map(tool_to_json).collect();
        println!("{}", to_json(&JsonVal::Arr(arr)));
        return 0;
    }
    for t in TOOLS {
        println!("{:<14}\t{:<13}\t{}", t.name, t.category, t.summary);
    }
    0
}

pub fn cmd_describe(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let target = args
        .iter()
        .find(|a| *a != "--json")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if target.is_empty() {
        eprintln!("usage: ior-desktop describe <tool> [--json]");
        return 2;
    }
    for t in TOOLS {
        if target == t.name {
            if json_out {
                println!("{}", to_json(&tool_to_json(t)));
            } else {
                println!(
                    "name:     {}\ncategory: {}\nsummary:  {}\nusage:    {}\nexample:  {}",
                    t.name, t.category, t.summary, t.usage, t.example
                );
            }
            return 0;
        }
    }
    eprintln!("ior-desktop: unknown tool '{target}'");
    1
}

pub fn cmd_state(args: &[String]) -> i32 {
    let json_out = has_flag(args, "--json");
    let want_grid = has_flag(args, "--grid");
    let want_som = has_flag(args, "--som");
    let want_shot = has_flag(args, "--screenshot") || want_grid || want_som;
    let want_a11y = has_flag(args, "--a11y") || want_som;

    let scr = query_screen();
    let (has_scr, sw, sh, ox, oy) = scr.as_ref().map_or((false, 0, 0, 0, 0), |s| {
        (true, s.width, s.height, s.min_x, s.min_y)
    });
    let wins = query_windows().unwrap_or_default();
    let tray_items = query_tray();
    let active_win = wins.iter().find(|w| w.active);

    let mut shot_path = String::new();
    let (mut shot_ox, mut shot_oy, mut shot_w, mut shot_h) = (0, 0, 0, 0);
    let mut som_count = 0usize;
    if want_shot {
        let p = make_temp_desktop_path("ior-state", ".png");
        if let Ok(m) = capture_logical_screenshot(&p, want_grid, None) {
            shot_path = p;
            (shot_ox, shot_oy, shot_w, shot_h) = (m.origin_x, m.origin_y, m.width, m.height);
            if want_som {
                let boxes = a11y::query_som_boxes();
                som_count = boxes.len();
                draw_som_boxes_on_png(&shot_path, &boxes, shot_ox, shot_oy);
            }
        }
    }

    if json_out {
        let mut fields = vec![
            (
                "screen",
                json_obj(vec![
                    ("ok", JsonVal::Bool(has_scr)),
                    ("width", JsonVal::Int(i64::from(sw))),
                    ("height", JsonVal::Int(i64::from(sh))),
                    ("origin_x", JsonVal::Int(i64::from(ox))),
                    ("origin_y", JsonVal::Int(i64::from(oy))),
                ]),
            ),
            (
                "active_window",
                active_win.map_or(JsonVal::Null, |w| {
                    json_obj(vec![
                        ("app_id", JsonVal::Str(w.app_id.clone())),
                        ("title", JsonVal::Str(w.title.clone())),
                        ("flags", JsonVal::Str(w.flags.clone())),
                    ])
                }),
            ),
            (
                "windows",
                JsonVal::Arr(wins.iter().map(window_to_json).collect()),
            ),
            (
                "tray",
                JsonVal::Arr(tray_items.iter().map(tray_item_to_json).collect()),
            ),
        ];
        if !shot_path.is_empty() {
            fields.push((
                "screenshot",
                json_obj(vec![
                    ("path", JsonVal::Str(shot_path)),
                    ("width", JsonVal::Int(i64::from(shot_w))),
                    ("height", JsonVal::Int(i64::from(shot_h))),
                    ("origin_x", JsonVal::Int(i64::from(shot_ox))),
                    ("origin_y", JsonVal::Int(i64::from(shot_oy))),
                    ("grid", JsonVal::Bool(want_grid)),
                    ("som", JsonVal::Bool(want_som)),
                    ("som_boxes", JsonVal::Int(som_count as i64)),
                ]),
            ));
        }
        if want_a11y {
            fields.push(("elements", a11y::query_elements_json(40)));
        }
        println!("{}", to_json(&json_obj(fields)));
        return 0;
    }

    println!("screen\t{sw}x{sh}\torigin={ox},{oy}");
    if let Some(w) = active_win {
        println!("active\t{}\t{}", w.app_id, w.title);
    }
    for w in &wins {
        println!("window\t{}\t{}\t{}", w.app_id, w.flags, w.title);
    }
    for it in &tray_items {
        println!("tray\t{}\t{}\t{}", it.id, it.title, it.tooltip);
    }
    if !shot_path.is_empty() {
        println!(
            "screenshot\t{shot_path}\t{shot_w}x{shot_h}\tgrid={}\tsom={som_count}",
            if want_grid { "on" } else { "off" }
        );
    }
    if want_a11y {
        print!("{}", a11y::query_compact_summary(30));
    }
    0
}
