//! Wayland display auto-detection, connection helpers, and compositor
//! protocol capability probing.

use std::ffi::{c_char, c_void, CStr, CString};
use std::os::unix::fs::FileTypeExt;
use std::ptr;

use crate::input_parse::current_uid;
use crate::wl_ffi::{
    self, WlDisplay, WlProxy, WlRegistryListener, ZWLR_FOREIGN_TOPLEVEL_MANAGER_V1_INTERFACE,
    ZWLR_VIRTUAL_POINTER_MANAGER_V1_INTERFACE, ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE,
    ZXDG_OUTPUT_MANAGER_V1_INTERFACE,
};

use crate::json::{json_obj, to_json, JsonVal};
use crate::wl_windows::query_windows;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub app_id: String,
    pub title: String,
    pub flags: String,
    pub active: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
}

pub fn window_to_json(w: &WindowInfo) -> JsonVal {
    json_obj(vec![
        ("app_id", JsonVal::Str(w.app_id.clone())),
        ("title", JsonVal::Str(w.title.clone())),
        ("flags", JsonVal::Str(w.flags.clone())),
        ("active", JsonVal::Bool(w.active)),
        ("minimized", JsonVal::Bool(w.minimized)),
        ("maximized", JsonVal::Bool(w.maximized)),
        ("fullscreen", JsonVal::Bool(w.fullscreen)),
    ])
}

pub fn active_app_id() -> String {
    query_windows()
        .and_then(|wins| wins.into_iter().find(|w| w.active).map(|w| w.app_id))
        .unwrap_or_default()
}

pub fn capture_windows_text() -> String {
    let mut out = String::new();
    if let Some(wins) = query_windows() {
        for w in wins {
            out.push_str(&format!("{}\t{}\t{}\n", w.app_id, w.flags, w.title));
        }
    }
    out
}

pub fn list_windows(json_out: bool) -> i32 {
    let Some(wins) = query_windows() else {
        eprintln!("ior-desktop: Wayland foreign-toplevel unavailable");
        return 1;
    };
    if json_out {
        println!(
            "{}",
            to_json(&JsonVal::Arr(wins.iter().map(window_to_json).collect()))
        );
    } else {
        for w in wins {
            println!("{}\t{}\t{}", w.app_id, w.flags, w.title);
        }
    }
    0
}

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

pub(crate) fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
    }
}

pub fn detect_wayland_display() -> Option<String> {
    if let Ok(v) = std::env::var("WAYLAND_DISPLAY") {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let rt = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("/run/user/{}", current_uid()));
    let entries = std::fs::read_dir(&rt).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("wayland-") && !name.contains(".lock") {
            if let Ok(meta) = entry.metadata() {
                if meta.file_type().is_socket() {
                    return Some(name);
                }
            }
        }
    }
    None
}

/// # Safety
/// Returns a raw `wl_display*` owned by caller (must be disconnected via `wl_display_disconnect`).
pub(crate) unsafe fn connect_display() -> *mut WlDisplay {
    match detect_wayland_display().and_then(|s| CString::new(s).ok()) {
        Some(cs) => wl_ffi::wl_display_connect(cs.as_ptr()),
        None => wl_ffi::wl_display_connect(ptr::null()),
    }
}

extern "C" fn on_caps_global(
    data: *mut c_void,
    _: *mut WlProxy,
    _: u32,
    iface: *const c_char,
    ver: u32,
) {
    if data.is_null() || iface.is_null() {
        return;
    }
    let caps = unsafe { &mut *(data as *mut WaylandCaps) };
    let nm = cstr_to_string(iface);
    if nm == "wl_seat" {
        caps.seat = true;
    } else if nm == cstr_to_string(ZWLR_FOREIGN_TOPLEVEL_MANAGER_V1_INTERFACE.name) {
        caps.foreign_toplevel = true;
        caps.toplevel_ver = ver;
    } else if nm == cstr_to_string(ZWLR_VIRTUAL_POINTER_MANAGER_V1_INTERFACE.name) {
        caps.virtual_pointer = true;
        caps.pointer_ver = ver;
    } else if nm == cstr_to_string(ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE.name) {
        caps.virtual_keyboard = true;
        caps.keyboard_ver = ver;
    } else if nm == cstr_to_string(ZXDG_OUTPUT_MANAGER_V1_INTERFACE.name) {
        caps.xdg_output = true;
        caps.xdg_output_ver = ver;
    }
}

extern "C" fn on_caps_remove(_: *mut c_void, _: *mut WlProxy, _: u32) {}

static CAPS_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_caps_global,
    global_remove: on_caps_remove,
};

pub fn probe_wayland_caps() -> WaylandCaps {
    let mut caps = Box::new(WaylandCaps::default());
    let display = unsafe { connect_display() };
    if display.is_null() {
        return *caps;
    }
    caps.connected = true;
    let caps_ptr: *mut WaylandCaps = &mut *caps;
    unsafe {
        let reg = wl_ffi::display_get_registry(display);
        wl_ffi::wl_proxy_add_listener(
            reg,
            (&CAPS_LISTENER as *const WlRegistryListener).cast(),
            caps_ptr.cast(),
        );
        wl_ffi::wl_display_roundtrip(display);
        wl_ffi::wl_proxy_destroy(reg);
        wl_ffi::wl_display_disconnect(display);
    }
    *caps
}
