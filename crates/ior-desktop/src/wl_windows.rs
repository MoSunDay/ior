//! Wayland `zwlr_foreign_toplevel_manager_v1` window listing and foreground
//! control (`focus`, `minimize`, `maximize`, `unmaximize`, `fullscreen`, `close`).

use std::ffi::{c_char, c_void};
use std::ptr;
use std::time::Duration;

pub use crate::wl_display::{
    active_app_id, capture_windows_text, list_windows, window_to_json, WindowInfo,
};
use crate::wl_display::{connect_display, cstr_to_string};
use crate::wl_ffi::{
    self, ForeignToplevelHandleListener, ForeignToplevelMgrListener, WlArray, WlDisplay, WlProxy,
    WlRegistryListener, TOPLEVEL_STATE_ACTIVATED, TOPLEVEL_STATE_FULLSCREEN,
    TOPLEVEL_STATE_MAXIMIZED, TOPLEVEL_STATE_MINIMIZED, ZWLR_FOREIGN_TOPLEVEL_MANAGER_V1_INTERFACE,
};

struct ToplevelNode {
    handle: *mut WlProxy,
    app_id: String,
    title: String,
    maximized: bool,
    minimized: bool,
    activated: bool,
    fullscreen: bool,
    closed: bool,
}

struct ToplevelSession {
    display: *mut WlDisplay,
    registry: *mut WlProxy,
    seat: *mut WlProxy,
    manager: *mut WlProxy,
    #[allow(clippy::vec_box)]
    // Wayland listeners hold raw pointers to each ToplevelNode across Vec::push.
    toplevels: Vec<Box<ToplevelNode>>,
}

extern "C" fn on_title(data: *mut c_void, _: *mut WlProxy, title: *const c_char) {
    if !data.is_null() {
        unsafe { (*(data as *mut ToplevelNode)).title = cstr_to_string(title) };
    }
}

extern "C" fn on_app_id(data: *mut c_void, _: *mut WlProxy, app_id: *const c_char) {
    if !data.is_null() {
        unsafe { (*(data as *mut ToplevelNode)).app_id = cstr_to_string(app_id) };
    }
}

extern "C" fn on_output_noop(_: *mut c_void, _: *mut WlProxy, _: *mut WlProxy) {}
extern "C" fn on_done_noop(_: *mut c_void, _: *mut WlProxy) {}

extern "C" fn on_state(data: *mut c_void, _: *mut WlProxy, states: *mut WlArray) {
    if data.is_null() {
        return;
    }
    let node = unsafe { &mut *(data as *mut ToplevelNode) };
    node.maximized = false;
    node.minimized = false;
    node.activated = false;
    node.fullscreen = false;
    if states.is_null() {
        return;
    }
    let arr = unsafe { &*states };
    let count = arr.size / std::mem::size_of::<u32>();
    if arr.data.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(arr.data as *const u32, count) };
    for &st in slice {
        match st {
            TOPLEVEL_STATE_MAXIMIZED => node.maximized = true,
            TOPLEVEL_STATE_MINIMIZED => node.minimized = true,
            TOPLEVEL_STATE_ACTIVATED => node.activated = true,
            TOPLEVEL_STATE_FULLSCREEN => node.fullscreen = true,
            _ => {}
        }
    }
}

extern "C" fn on_closed(data: *mut c_void, _: *mut WlProxy) {
    if !data.is_null() {
        unsafe { (*(data as *mut ToplevelNode)).closed = true };
    }
}

static HANDLE_LISTENER: ForeignToplevelHandleListener = ForeignToplevelHandleListener {
    title: on_title,
    app_id: on_app_id,
    output_enter: on_output_noop,
    output_leave: on_output_noop,
    state: on_state,
    done: on_done_noop,
    closed: on_closed,
    parent: on_output_noop,
};

extern "C" fn on_mgr_toplevel(data: *mut c_void, _: *mut WlProxy, handle: *mut WlProxy) {
    if data.is_null() || handle.is_null() {
        return;
    }
    let sess = unsafe { &mut *(data as *mut ToplevelSession) };
    let mut node = Box::new(ToplevelNode {
        handle,
        app_id: String::new(),
        title: String::new(),
        maximized: false,
        minimized: false,
        activated: false,
        fullscreen: false,
        closed: false,
    });
    let node_ptr: *mut ToplevelNode = &mut *node;
    unsafe {
        wl_ffi::wl_proxy_add_listener(
            handle,
            (&HANDLE_LISTENER as *const ForeignToplevelHandleListener).cast(),
            node_ptr.cast(),
        );
    }
    sess.toplevels.push(node);
}

static MGR_LISTENER: ForeignToplevelMgrListener = ForeignToplevelMgrListener {
    toplevel: on_mgr_toplevel,
    finished: on_done_noop,
};

extern "C" fn on_reg_global(
    data: *mut c_void,
    reg: *mut WlProxy,
    name: u32,
    iface: *const c_char,
    version: u32,
) {
    if data.is_null() || iface.is_null() {
        return;
    }
    let sess = unsafe { &mut *(data as *mut ToplevelSession) };
    let name_str = cstr_to_string(iface);
    unsafe {
        if name_str == "wl_seat" && sess.seat.is_null() {
            sess.seat = wl_ffi::registry_bind(reg, name, &wl_ffi::wl_seat_interface, 1);
        } else if name_str == "zwlr_foreign_toplevel_manager_v1" && sess.manager.is_null() {
            sess.manager = wl_ffi::registry_bind(
                reg,
                name,
                &ZWLR_FOREIGN_TOPLEVEL_MANAGER_V1_INTERFACE,
                version.min(3),
            );
            wl_ffi::wl_proxy_add_listener(
                sess.manager,
                (&MGR_LISTENER as *const ForeignToplevelMgrListener).cast(),
                data,
            );
        }
    }
}

extern "C" fn on_reg_remove(_: *mut c_void, _: *mut WlProxy, _: u32) {}

static REG_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_reg_global,
    global_remove: on_reg_remove,
};

fn open_session() -> Option<Box<ToplevelSession>> {
    let display = unsafe { connect_display() };
    if display.is_null() {
        return None;
    }
    let mut sess = Box::new(ToplevelSession {
        display,
        registry: ptr::null_mut(),
        seat: ptr::null_mut(),
        manager: ptr::null_mut(),
        toplevels: Vec::new(),
    });
    let sess_ptr: *mut ToplevelSession = &mut *sess;
    unsafe {
        sess.registry = wl_ffi::display_get_registry(display);
        wl_ffi::wl_proxy_add_listener(
            sess.registry,
            (&REG_LISTENER as *const WlRegistryListener).cast(),
            sess_ptr.cast(),
        );
        wl_ffi::wl_display_roundtrip(display);
        if !sess.manager.is_null() {
            wl_ffi::wl_display_roundtrip(display);
        }
    }
    if sess.manager.is_null() {
        close_session(sess);
        return None;
    }
    Some(sess)
}

unsafe fn marshal_void(proxy: *mut WlProxy, opcode: u32, flags: u32) {
    let ver = wl_ffi::wl_proxy_get_version(proxy);
    wl_ffi::wl_proxy_marshal_flags(proxy, opcode, ptr::null(), ver, flags);
}

#[allow(clippy::boxed_local)] // Boxed in `open_session` for Wayland listener pointer stability.
fn close_session(mut sess: Box<ToplevelSession>) {
    unsafe {
        for node in sess.toplevels.drain(..) {
            if !node.handle.is_null() {
                marshal_void(node.handle, 7, wl_ffi::WL_MARSHAL_FLAG_DESTROY);
            }
        }
        if !sess.manager.is_null() {
            marshal_void(sess.manager, 0, 0);
            wl_ffi::wl_proxy_destroy(sess.manager);
        }
        if !sess.seat.is_null() {
            wl_ffi::wl_proxy_destroy(sess.seat);
        }
        if !sess.registry.is_null() {
            wl_ffi::wl_proxy_destroy(sess.registry);
        }
        if !sess.display.is_null() {
            wl_ffi::wl_display_disconnect(sess.display);
        }
    }
}

fn format_flags(n: &ToplevelNode) -> String {
    let mut parts = Vec::new();
    if n.activated {
        parts.push("active");
    }
    if n.minimized {
        parts.push("minimized");
    }
    if n.maximized {
        parts.push("maximized");
    }
    if n.fullscreen {
        parts.push("fullscreen");
    }
    if parts.is_empty() {
        "normal".to_string()
    } else {
        parts.join(",")
    }
}

pub fn query_windows() -> Option<Vec<WindowInfo>> {
    let sess = open_session()?;
    let out = sess
        .toplevels
        .iter()
        .filter(|n| !n.closed)
        .map(|n| WindowInfo {
            app_id: n.app_id.clone(),
            title: n.title.clone(),
            flags: format_flags(n),
            active: n.activated,
            minimized: n.minimized,
            maximized: n.maximized,
            fullscreen: n.fullscreen,
        })
        .collect();
    close_session(sess);
    Some(out)
}

unsafe fn focus_node(sess: &ToplevelSession, node: &ToplevelNode) {
    let ver = wl_ffi::wl_proxy_get_version(node.handle);
    if node.minimized {
        wl_ffi::wl_proxy_marshal_flags(node.handle, 3, ptr::null(), ver, 0);
    }
    if !sess.seat.is_null() {
        wl_ffi::wl_proxy_marshal_flags(node.handle, 4, ptr::null(), ver, 0, sess.seat);
    }
}

fn matches_window(n: &ToplevelNode, query: &str) -> bool {
    if n.closed {
        return false;
    }
    let q = query.to_ascii_lowercase();
    n.app_id.to_ascii_lowercase().contains(&q) || n.title.to_ascii_lowercase().contains(&q)
}

pub fn apply_window_action(action: &str, query: &str) -> i32 {
    let Some(sess) = open_session() else {
        eprintln!("ior-desktop: Wayland foreign-toplevel unavailable");
        return 1;
    };
    let mut matched = 0usize;
    unsafe {
        for node in &sess.toplevels {
            if !matches_window(node, query) {
                continue;
            }
            matched += 1;
            match action {
                "focus" => focus_node(&sess, node),
                "minimize" => marshal_void(node.handle, 2, 0),
                "maximize" => {
                    focus_node(&sess, node);
                    marshal_void(node.handle, 0, 0);
                }
                "unmaximize" => marshal_void(node.handle, 1, 0),
                "fullscreen" => {
                    let ver = wl_ffi::wl_proxy_get_version(node.handle);
                    wl_ffi::wl_proxy_marshal_flags(
                        node.handle,
                        8,
                        ptr::null(),
                        ver,
                        0,
                        ptr::null::<c_void>(),
                    );
                }
                "close" => marshal_void(node.handle, 5, 0),
                _ => {}
            }
            println!("{action}\t{}\t{}", node.app_id, node.title);
        }
        if matched > 0 {
            wl_ffi::wl_display_flush(sess.display);
            wl_ffi::wl_display_roundtrip(sess.display);
        }
    }
    close_session(sess);
    if matched == 0 {
        if action == "focus" {
            if let Ok(it) = crate::tray::activate_tray_by_query(query) {
                println!("tray_activated\t{}\t{}", it.id, it.tooltip);
                return 0;
            }
        }
        eprintln!("ior-desktop: no window matching '{query}'");
        1
    } else {
        0
    }
}

pub fn wait_and_focus_any(queries: &[&str], max_wait_ms: u64) -> bool {
    let step = 200u64;
    let mut elapsed = 0u64;
    while elapsed <= max_wait_ms {
        if let Some(sess) = open_session() {
            let mut found = false;
            unsafe {
                for node in &sess.toplevels {
                    if queries
                        .iter()
                        .any(|q| !q.trim().is_empty() && matches_window(node, q))
                    {
                        focus_node(&sess, node);
                        println!("visible\t{}\t{}", node.app_id, node.title);
                        found = true;
                    }
                }
                if found {
                    wl_ffi::wl_display_flush(sess.display);
                    wl_ffi::wl_display_roundtrip(sess.display);
                }
            }
            close_session(sess);
            if found {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(step));
        elapsed += step;
    }
    false
}

pub fn wait_and_focus_window(query: &str, max_wait_ms: u64) -> bool {
    wait_and_focus_any(&[query], max_wait_ms)
}
