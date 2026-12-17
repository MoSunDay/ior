//! Non-Linux compilation stubs so `cargo test --workspace` compiles cleanly on macOS.

use crate::json::{json_obj, JsonVal};

#[derive(Debug, Clone, Default)]
pub struct WaylandCaps {
    pub connected: bool,
    pub seat: bool,
    pub foreign_toplevel: bool,
    pub virtual_pointer: bool,
    pub virtual_keyboard: bool,
    pub xdg_output: bool,
    pub toplevel_ver: u32,
    pub pointer_ver: u32,
    pub keyboard_ver: u32,
    pub xdg_output_ver: u32,
}

#[derive(Debug, Clone, Default)]
pub struct DesktopScreen {
    pub min_x: i32,
    pub min_y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Default)]
pub struct WindowInfo {
    pub app_id: String,
    pub title: String,
    pub flags: String,
    pub active: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

fn unsupported() -> i32 {
    eprintln!("ior-desktop: Wayland commands require Linux");
    1
}

pub fn detect_wayland_display() -> Option<String> {
    None
}
pub fn probe_wayland_caps() -> WaylandCaps {
    WaylandCaps::default()
}
pub fn query_screen() -> Option<DesktopScreen> {
    None
}
pub fn query_windows() -> Option<Vec<WindowInfo>> {
    None
}
pub fn window_to_json(w: &WindowInfo) -> JsonVal {
    json_obj(vec![
        ("app_id", JsonVal::Str(w.app_id.clone())),
        ("title", JsonVal::Str(w.title.clone())),
    ])
}
pub fn list_windows(_: bool) -> i32 {
    unsupported()
}
pub fn apply_window_action(_: &str, _: &str) -> i32 {
    unsupported()
}
pub fn wait_and_focus_window(_: &str, _: u64) -> bool {
    false
}
pub fn cmd_screen(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_move(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_click(_: &[String], _: u32, _: u32) -> i32 {
    unsupported()
}
pub fn cmd_drag(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_drag_path(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_scroll(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_key(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_type(_: &[String]) -> i32 {
    unsupported()
}
pub fn cmd_clipboard(_: &[String]) -> i32 {
    unsupported()
}
