//! Wayland C callback tables for `wl_session` (`wl_registry`, bootstrap
//! `wl_display_sync` negotiation, and `wl_output` geometry/scale tracking).

use std::ffi::{c_char, c_void, CStr};
use std::ptr;

use crate::wl_im_proto::{
    XdgOutputV1Listener, ZWLR_LAYER_SHELL_V1_INTERFACE, ZWP_INPUT_PANEL_V1_INTERFACE,
    ZXDG_OUTPUT_MANAGER_V1_INTERFACE, ZXDG_OUTPUT_V1_INTERFACE,
};
use crate::wl_im_v1;
use crate::wl_im_v2;
use crate::wl_proto::{
    self, wl_compositor_interface, wl_output_interface, wl_proxy_add_listener, wl_proxy_destroy,
    wl_proxy_get_version, wl_proxy_marshal_flags, wl_seat_interface, wl_shm_interface,
    WlCallbackListener, WlOutputListener, WlProxy, WlRegistryListener, WlSeatListener,
    WL_OUTPUT_MODE_CURRENT,
};
use crate::wl_session::{
    destroy_xdg_output_proxy, fallback_v2_to_v1, flush_display, negotiate_im_mode, WlImMode,
    WlOutputInfo, WlSession,
};
use crate::wl_vkey;

pub(crate) static REGISTRY_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_registry_global,
    global_remove: on_registry_remove,
};

pub(crate) static BOOTSTRAP_SYNC_LISTENER: WlCallbackListener = WlCallbackListener {
    done: on_bootstrap_sync_done,
};

static OUTPUT_LISTENER: WlOutputListener = WlOutputListener {
    geometry: on_output_geometry,
    mode: on_output_mode,
    done: on_output_done,
    scale: on_output_scale,
};

static SESSION_SEAT_LISTENER: WlSeatListener = WlSeatListener {
    capabilities: on_seat_capabilities,
    name: on_seat_name,
};

static XDG_OUTPUT_LISTENER: XdgOutputV1Listener = XdgOutputV1Listener {
    logical_position: on_xdg_output_logical_position,
    logical_size: on_xdg_output_logical_size,
    done: on_xdg_output_done,
    name: on_xdg_output_str,
    description: on_xdg_output_str,
};

unsafe fn attach_xdg_output(sess: &mut WlSession, idx: usize, data: *mut c_void) {
    let mgr = sess.globals.xdg_output_mgr;
    let Some(out) = sess.outputs.get_mut(idx) else {
        return;
    };
    if mgr.is_null() || out.proxy.is_null() || !out.xdg_output_v1.is_null() {
        return;
    }
    let xo = wl_proxy_marshal_flags(
        mgr,
        1,
        &ZXDG_OUTPUT_V1_INTERFACE,
        wl_proxy_get_version(mgr),
        0,
        ptr::null::<c_void>(),
        out.proxy,
    );
    if !xo.is_null() {
        let xl = (&XDG_OUTPUT_LISTENER as *const XdgOutputV1Listener).cast::<*const c_void>();
        wl_proxy_add_listener(xo, xl, data);
        out.xdg_output_v1 = xo;
    }
}

extern "C" fn on_registry_global(
    data: *mut c_void,
    registry: *mut WlProxy,
    name: u32,
    iface_ptr: *const c_char,
    version: u32,
) {
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    let Ok(iface) = unsafe { CStr::from_ptr(iface_ptr) }.to_str() else {
        return;
    };
    unsafe {
        match iface {
            "wl_compositor" if sess.globals.compositor.is_null() => {
                sess.globals.compositor = wl_proto::registry_bind(
                    registry,
                    name,
                    &wl_compositor_interface,
                    version.min(4),
                );
            }
            "wl_shm" if sess.globals.shm.is_null() => {
                sess.globals.shm =
                    wl_proto::registry_bind(registry, name, &wl_shm_interface, version.min(1));
            }
            "wl_seat" if sess.globals.seat.is_null() => {
                let seat =
                    wl_proto::registry_bind(registry, name, &wl_seat_interface, version.min(5));
                if !seat.is_null() {
                    let sl =
                        (&SESSION_SEAT_LISTENER as *const WlSeatListener).cast::<*const c_void>();
                    let _ = wl_proxy_add_listener(seat, sl, data);
                    sess.globals.seat = seat;
                    sess.metrics_dirty = true;
                }
            }
            "wl_output" => {
                let p =
                    wl_proto::registry_bind(registry, name, &wl_output_interface, version.min(3));
                if !p.is_null() {
                    let ol = (&OUTPUT_LISTENER as *const WlOutputListener).cast::<*const c_void>();
                    wl_proxy_add_listener(p, ol, data);
                    let idx = sess.outputs.len();
                    sess.outputs.push(WlOutputInfo {
                        proxy: p,
                        xdg_output_v1: ptr::null_mut(),
                        global_name: name,
                        width: 0,
                        height: 0,
                        logical_width: 0,
                        logical_height: 0,
                        scale: 1,
                    });
                    attach_xdg_output(sess, idx, data);
                    sess.metrics_dirty = true;
                }
            }
            "zxdg_output_manager_v1" if sess.globals.xdg_output_mgr.is_null() => {
                sess.globals.xdg_output_mgr = wl_proto::registry_bind(
                    registry,
                    name,
                    &ZXDG_OUTPUT_MANAGER_V1_INTERFACE,
                    version.min(3),
                );
                for idx in 0..sess.outputs.len() {
                    attach_xdg_output(sess, idx, data);
                }
            }
            "zwp_input_panel_v1" => {
                sess.globals.panel_v1_name = Some(name);
                if !sess.probe_only && sess.globals.input_panel_v1.is_null() {
                    sess.globals.input_panel_v1 =
                        wl_proto::registry_bind(registry, name, &ZWP_INPUT_PANEL_V1_INTERFACE, 1);
                }
            }
            "zwlr_layer_shell_v1" if sess.globals.layer_shell_v1.is_null() => {
                sess.globals.layer_shell_v1 = wl_proto::registry_bind(
                    registry,
                    name,
                    &ZWLR_LAYER_SHELL_V1_INTERFACE,
                    version.min(4),
                );
            }
            "zwp_input_method_v1" => sess.globals.im_v1_name = Some(name),
            "zwp_input_method_manager_v2" => sess.globals.im_v2_mgr_name = Some(name),
            "zwp_virtual_keyboard_manager_v1" => sess.globals.vkey_mgr_name = Some(name),
            _ => {}
        }
    }
}

extern "C" fn on_registry_remove(data: *mut c_void, _: *mut WlProxy, name: u32) {
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    let before = sess.outputs.len();
    sess.outputs.retain(|o| {
        if o.global_name == name && !o.proxy.is_null() {
            destroy_xdg_output_proxy(o.xdg_output_v1);
            unsafe { wl_proxy_destroy(o.proxy) };
            false
        } else {
            true
        }
    });
    if sess.outputs.len() != before {
        sess.metrics_dirty = true;
    }
}

extern "C" fn on_bootstrap_sync_done(data: *mut c_void, cb: *mut WlProxy, _: u32) {
    unsafe { wl_proxy_destroy(cb) };
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    if sess.sync_cb == cb {
        sess.sync_cb = ptr::null_mut();
    }
    if sess.negotiated {
        return;
    }
    sess.negotiated = true;
    let mode = negotiate_im_mode(
        sess.globals.im_v2_mgr_name.is_some(),
        sess.globals.im_v1_name.is_some(),
        !sess.globals.seat.is_null(),
    );
    if sess.probe_only {
        sess.mode = mode;
        flush_display(sess);
        return;
    }
    unsafe {
        match mode {
            WlImMode::V2 => {
                let mgr_name = sess.globals.im_v2_mgr_name.unwrap_or(0);
                let bound =
                    wl_im_v2::bind_manager(&mut sess.im_v2, sess.display, sess.registry, mgr_name)
                        && wl_im_v2::attach_seat(&mut sess.im_v2, sess.globals.seat);
                if bound {
                    if let Some(vk_name) = sess.globals.vkey_mgr_name {
                        if wl_vkey::bind_manager(&mut sess.vkey, sess.registry, vk_name) {
                            let _ = wl_vkey::ensure_created(&mut sess.vkey, sess.globals.seat);
                        }
                    }
                    sess.mode = WlImMode::V2;
                } else {
                    let _ = fallback_v2_to_v1(sess);
                }
            }
            WlImMode::V1 => {
                if let Some(name) = sess.globals.im_v1_name {
                    if wl_im_v1::bind_im_v1(&mut sess.im_v1, sess.registry, name) {
                        sess.mode = WlImMode::V1;
                    }
                }
            }
            WlImMode::None => sess.mode = WlImMode::None,
        }
    }
    flush_display(sess);
}

extern "C" fn on_output_geometry(
    _: *mut c_void,
    _: *mut WlProxy,
    _: i32,
    _: i32,
    _: i32,
    _: i32,
    _: i32,
    _: *const c_char,
    _: *const c_char,
    _: i32,
) {
}

extern "C" fn on_output_mode(
    data: *mut c_void,
    proxy: *mut WlProxy,
    flags: u32,
    w: i32,
    h: i32,
    _: i32,
) {
    if (flags & WL_OUTPUT_MODE_CURRENT) == 0 {
        return;
    }
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    if let Some(out) = sess.outputs.iter_mut().find(|o| o.proxy == proxy) {
        if out.width != w || out.height != h {
            out.width = w;
            out.height = h;
            sess.metrics_dirty = true;
        }
    }
}

extern "C" fn on_output_done(_: *mut c_void, _: *mut WlProxy) {}

extern "C" fn on_output_scale(data: *mut c_void, proxy: *mut WlProxy, factor: i32) {
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    if let Some(out) = sess.outputs.iter_mut().find(|o| o.proxy == proxy) {
        let next = factor.max(1);
        if out.scale != next {
            out.scale = next;
            sess.metrics_dirty = true;
        }
    }
}

extern "C" fn on_seat_capabilities(data: *mut c_void, _: *mut WlProxy, caps: u32) {
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    if sess.globals.seat_caps != caps {
        sess.globals.seat_caps = caps;
        sess.metrics_dirty = true;
    }
}

extern "C" fn on_seat_name(_: *mut c_void, _: *mut WlProxy, _: *const c_char) {}

extern "C" fn on_xdg_output_logical_position(_: *mut c_void, _: *mut WlProxy, _: i32, _: i32) {}

extern "C" fn on_xdg_output_logical_size(data: *mut c_void, proxy: *mut WlProxy, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let sess = unsafe { &mut *data.cast::<WlSession>() };
    if let Some(out) = sess.outputs.iter_mut().find(|o| o.xdg_output_v1 == proxy) {
        if out.logical_width != w || out.logical_height != h {
            out.logical_width = w;
            out.logical_height = h;
            sess.metrics_dirty = true;
        }
    }
}

extern "C" fn on_xdg_output_done(_: *mut c_void, _: *mut WlProxy) {}

extern "C" fn on_xdg_output_str(_: *mut c_void, _: *mut WlProxy, _: *const c_char) {}
