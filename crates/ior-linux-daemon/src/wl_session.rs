//! Unified Wayland session connector with non-blocking registry negotiation
//! (`zwp_input_method_manager_v2` / `zwp_input_method_v1` auto-selection).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Never calls blocking `wl_display_roundtrip`; uses an asynchronous
//! `wl_display_sync` callback (`wl_session_cb`) to finalize registry negotiation
//! once initial globals arrive, and flushes outbound requests with `wl_display_flush`.

use std::ffi::c_void;
use std::os::fd::RawFd;
use std::ptr;

use crate::controller_types::{ControllerEffect, IcId};
use crate::wl_im_v1::{self, ImV1State};
use crate::wl_im_v2::{self, ImV2State};
use crate::wl_proto::{
    self, wl_display_connect, wl_display_disconnect, wl_display_flush, wl_display_get_fd,
    wl_proxy_add_listener, wl_proxy_destroy, wl_proxy_get_version, wl_proxy_marshal_flags,
    WlCallbackListener, WlDisplay, WlProxy, WlRegistryListener, WL_MARSHAL_FLAG_DESTROY,
};
use crate::wl_session_cb::{BOOTSTRAP_SYNC_LISTENER, REGISTRY_LISTENER};
use crate::wl_vkey::{self, VirtualKeyboard};

/// Active Wayland input-method protocol selected by registry negotiation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WlImMode {
    None,
    V1,
    V2,
}

/// Discovered `wl_output` geometry & HiDPI scale factor (for CUI anchoring).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WlOutputInfo {
    pub proxy: *mut WlProxy,
    pub xdg_output_v1: *mut WlProxy,
    pub global_name: u32,
    pub width: i32,
    pub height: i32,
    pub logical_width: i32,
    pub logical_height: i32,
    pub scale: i32,
}

/// Bound shared Wayland globals exposed to CUI overlays (`03-1`) and IM frontends.
pub struct WlGlobals {
    pub compositor: *mut WlProxy,
    pub shm: *mut WlProxy,
    pub seat: *mut WlProxy,
    pub seat_caps: u32,
    pub input_panel_v1: *mut WlProxy,
    pub layer_shell_v1: *mut WlProxy,
    pub xdg_output_mgr: *mut WlProxy,
    pub im_v1_name: Option<u32>,
    pub panel_v1_name: Option<u32>,
    pub im_v2_mgr_name: Option<u32>,
    pub vkey_mgr_name: Option<u32>,
}

/// Action emitted by [`crate::wl_session_route`] for the outer daemon loop / tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionOut {
    Committed(String),
    ClearedInlinePreedit,
    ForwardedKey {
        keycode: u32,
        sym: u32,
        is_release: bool,
    },
    ArmRepeatMs(u64),
    DisarmRepeat,
    Effect(ControllerEffect),
}

/// Owned Wayland session (always heap-pinned in `Box<WlSession>`).
pub struct WlSession {
    pub display: *mut WlDisplay,
    pub registry: *mut WlProxy,
    pub sync_cb: *mut WlProxy,
    pub globals: WlGlobals,
    pub outputs: Vec<WlOutputInfo>,
    pub mode: WlImMode,
    pub im_v1: Box<ImV1State>,
    pub im_v2: Box<ImV2State>,
    pub vkey: VirtualKeyboard,
    pub active_ic: Option<IcId>,
    pub negotiated: bool,
    pub probe_only: bool,
    pub metrics_dirty: bool,
}

impl Drop for WlSession {
    fn drop(&mut self) {
        destroy_session(self);
    }
}

/// Pure protocol negotiation rule: prefers `v2` when manager + seat exist,
/// else falls back to `v1` (Wayfire / Weston / KWin).
pub fn negotiate_im_mode(has_v2_mgr: bool, has_v1: bool, has_seat: bool) -> WlImMode {
    if has_v2_mgr && has_seat {
        WlImMode::V2
    } else if has_v1 {
        WlImMode::V1
    } else {
        WlImMode::None
    }
}

/// Allocates a headless mock `WlSession` (no display socket) for E2E unit tests.
pub fn new_mock_session(mode: WlImMode) -> Box<WlSession> {
    Box::new(WlSession {
        display: ptr::null_mut(),
        registry: ptr::null_mut(),
        sync_cb: ptr::null_mut(),
        globals: empty_globals(),
        outputs: vec![WlOutputInfo {
            proxy: ptr::null_mut(),
            xdg_output_v1: ptr::null_mut(),
            global_name: 1,
            width: 2880,
            height: 1920,
            logical_width: 0,
            logical_height: 0,
            scale: 2,
        }],
        mode,
        im_v1: wl_im_v1::new_im_v1(),
        im_v2: wl_im_v2::new_im_v2(),
        vkey: wl_vkey::new_virtual_keyboard(),
        active_ic: None,
        negotiated: mode != WlImMode::None,
        probe_only: false,
        metrics_dirty: true,
    })
}

/// Connects to `WAYLAND_DISPLAY` and starts non-blocking registry discovery.
pub fn connect_wayland() -> Result<Box<WlSession>, String> {
    connect_wayland_inner(false)
}

/// Non-intrusive Wayland probe for `--doctor` and tests: discovers compositor
/// globals, outputs, and SHM without binding `input-method` or disturbing any
/// running IME daemon.
pub fn connect_wayland_probe() -> Result<Box<WlSession>, String> {
    connect_wayland_inner(true)
}

fn connect_wayland_inner(probe_only: bool) -> Result<Box<WlSession>, String> {
    let display = unsafe { wl_display_connect(ptr::null()) };
    if display.is_null() {
        return Err("wl_display_connect failed (WAYLAND_DISPLAY unavailable)".to_string());
    }
    let mut sess = Box::new(WlSession {
        display,
        registry: ptr::null_mut(),
        sync_cb: ptr::null_mut(),
        globals: empty_globals(),
        outputs: Vec::new(),
        mode: WlImMode::None,
        im_v1: wl_im_v1::new_im_v1(),
        im_v2: wl_im_v2::new_im_v2(),
        vkey: wl_vkey::new_virtual_keyboard(),
        active_ic: None,
        negotiated: false,
        probe_only,
        metrics_dirty: true,
    });
    let data = (&mut *sess as *mut WlSession).cast::<c_void>();
    unsafe {
        let reg = wl_proto::display_get_registry(display);
        if reg.is_null() {
            return Err("wl_display_get_registry failed".to_string());
        }
        sess.registry = reg;
        let rl = (&REGISTRY_LISTENER as *const WlRegistryListener).cast::<*const c_void>();
        wl_proxy_add_listener(reg, rl, data);

        let cb = wl_proto::display_sync(display);
        if !cb.is_null() {
            sess.sync_cb = cb;
            let cl =
                (&BOOTSTRAP_SYNC_LISTENER as *const WlCallbackListener).cast::<*const c_void>();
            wl_proxy_add_listener(cb, cl, data);
        }
        let _ = wl_display_flush(display);
    }
    Ok(sess)
}

/// Returns the non-blocking Wayland display file descriptor for `sys_loop`.
pub fn display_fd(sess: &WlSession) -> Option<RawFd> {
    if sess.display.is_null() {
        None
    } else {
        Some(unsafe { wl_display_get_fd(sess.display) })
    }
}

/// Flushes queued outbound Wayland requests without blocking.
pub fn flush_display(sess: &WlSession) {
    if !sess.display.is_null() {
        unsafe {
            let _ = wl_display_flush(sess.display);
        }
    }
}

/// Non-blocking epoll dispatch step for `sess.display`; returns `false` on fatal error.
pub fn dispatch_wayland_fd(sess: &mut WlSession) -> bool {
    if sess.display.is_null() {
        return true;
    }
    unsafe { wl_proto::dispatch_nonblocking(sess.display) }
}

/// Consumes `sess.metrics_dirty`, returning `true` only when `wl_output`
/// geometry/scale or `wl_seat::capabilities` changed since the last sync.
pub fn sync_metrics_if_dirty(sess: &mut WlSession) -> bool {
    if sess.metrics_dirty {
        sess.metrics_dirty = false;
        true
    } else {
        false
    }
}

/// Computes exact (possibly fractional) HiDPI scale from physical `wl_output`
/// mode and `zxdg_output_v1::logical_size`, handling rotated outputs cleanly.
/// Returns `0.0` when `logical_size` has not been received yet.
pub fn output_exact_scale(out: &WlOutputInfo) -> f64 {
    let phys_long = out.width.max(out.height);
    let log_long = out.logical_width.max(out.logical_height);
    if phys_long > 0 && log_long > 0 {
        (f64::from(phys_long) / f64::from(log_long)).clamp(0.5, 4.0)
    } else {
        0.0
    }
}

/// Returns logical `(width, height, scale)` of the primary output (fallback 1920x1080@1).
pub fn primary_output_metrics(sess: &WlSession) -> (i32, i32, i32) {
    sess.outputs
        .first()
        .map(|o| {
            let s = o.scale.max(1);
            let w = if o.logical_width > 0 {
                o.logical_width
            } else if o.width > 0 {
                o.width / s
            } else {
                1920
            };
            let h = if o.logical_height > 0 {
                o.logical_height
            } else if o.height > 0 {
                o.height / s
            } else {
                1080
            };
            (w, h, s)
        })
        .unwrap_or((1920, 1080, 1))
}

/// Activates fallback from `v2` to `v1` when compositor reports `unavailable`.
pub fn fallback_v2_to_v1(sess: &mut WlSession) -> bool {
    let Some(name) = sess.globals.im_v1_name else {
        sess.mode = WlImMode::None;
        return false;
    };
    if !sess.registry.is_null()
        && unsafe { wl_im_v1::bind_im_v1(&mut sess.im_v1, sess.registry, name) }
    {
        sess.mode = WlImMode::V1;
        flush_display(sess);
        return true;
    }
    if sess.registry.is_null() {
        sess.mode = WlImMode::V1;
        return true;
    }
    sess.mode = WlImMode::None;
    false
}

/// Destroys all owned proxies and disconnects `wl_display` cleanly.
pub fn destroy_session(sess: &mut WlSession) {
    wl_im_v1::destroy_im_v1(&mut sess.im_v1);
    wl_im_v2::destroy_im_v2(&mut sess.im_v2);
    wl_vkey::destroy_virtual_keyboard(&mut sess.vkey);
    destroy_proxy(&mut sess.sync_cb);
    for out in sess.outputs.drain(..) {
        destroy_xdg_output_proxy(out.xdg_output_v1);
        if !out.proxy.is_null() {
            unsafe { wl_proxy_destroy(out.proxy) };
        }
    }
    if !sess.globals.xdg_output_mgr.is_null() {
        destroy_xdg_output_proxy(sess.globals.xdg_output_mgr);
        sess.globals.xdg_output_mgr = ptr::null_mut();
    }
    destroy_proxy(&mut sess.globals.input_panel_v1);
    destroy_proxy(&mut sess.globals.layer_shell_v1);
    destroy_proxy(&mut sess.globals.seat);
    destroy_proxy(&mut sess.globals.shm);
    destroy_proxy(&mut sess.globals.compositor);
    destroy_proxy(&mut sess.registry);
    if !sess.display.is_null() {
        unsafe { wl_display_disconnect(sess.display) };
        sess.display = ptr::null_mut();
    }
}

fn empty_globals() -> WlGlobals {
    WlGlobals {
        compositor: ptr::null_mut(),
        shm: ptr::null_mut(),
        seat: ptr::null_mut(),
        seat_caps: 0,
        input_panel_v1: ptr::null_mut(),
        layer_shell_v1: ptr::null_mut(),
        xdg_output_mgr: ptr::null_mut(),
        im_v1_name: None,
        panel_v1_name: None,
        im_v2_mgr_name: None,
        vkey_mgr_name: None,
    }
}

pub(crate) fn destroy_xdg_output_proxy(proxy: *mut WlProxy) {
    if !proxy.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                proxy,
                0,
                ptr::null(),
                wl_proxy_get_version(proxy),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
    }
}

fn destroy_proxy(slot: &mut *mut WlProxy) {
    if !slot.is_null() {
        unsafe { wl_proxy_destroy(*slot) };
        *slot = ptr::null_mut();
    }
}
