//! Wayland C callback tables for `zwp_input_method_v1` / `context_v1` / `grab_keyboard`.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use crate::repeat_guard;
use crate::sys_ffi::close;
use crate::wl_im_proto::{self, ImContextV1Listener, ImV1Listener};
use crate::wl_im_v1::{
    handle_grab_key, send_modifiers_map, teardown_context, ImV1Event, ImV1State,
};
use crate::wl_proto::{
    wl_keyboard_interface, wl_proxy_add_listener, wl_proxy_get_version, wl_proxy_marshal_flags,
    WlArray, WlKeyboardListener, WlProxy, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
    WL_MARSHAL_FLAG_DESTROY,
};
use crate::xkb;

pub(crate) static IM_V1_LISTENER: ImV1Listener = ImV1Listener {
    activate: on_im_activate,
    deactivate: on_im_deactivate,
};

static IM_CTX_V1_LISTENER: ImContextV1Listener = ImContextV1Listener {
    surrounding_text: on_ctx_surrounding,
    reset: on_ctx_reset,
    content_type: on_ctx_content_type,
    invoke_action: on_ctx_invoke_action,
    commit_state: on_ctx_commit_state,
    preferred_language: on_ctx_preferred_language,
};

static GRAB_KBD_LISTENER: WlKeyboardListener = WlKeyboardListener {
    keymap: on_kbd_keymap,
    enter: on_kbd_enter,
    leave: on_kbd_leave,
    key: on_kbd_key,
    modifiers: on_kbd_modifiers,
    repeat_info: on_kbd_repeat_info,
};

extern "C" fn on_im_activate(data: *mut c_void, _im: *mut WlProxy, ctx: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    teardown_context(st);
    if ctx.is_null() {
        return;
    }
    st.context = ctx;
    st.active = true;
    st.serial = 0;
    unsafe {
        let ctx_l = (&IM_CTX_V1_LISTENER as *const ImContextV1Listener).cast::<*const c_void>();
        wl_proxy_add_listener(ctx, ctx_l, data);
        let _ = send_modifiers_map(st);
        let kbd = wl_proxy_marshal_flags(
            ctx,
            9,
            &wl_keyboard_interface,
            wl_proxy_get_version(ctx),
            0,
            ptr::null::<c_void>(),
        );
        if !kbd.is_null() {
            st.grab_kbd = kbd;
            let kbd_l = (&GRAB_KBD_LISTENER as *const WlKeyboardListener).cast::<*const c_void>();
            wl_proxy_add_listener(kbd, kbd_l, data);
        }
    }
    st.events.push_back(ImV1Event::Activated);
}

extern "C" fn on_im_deactivate(data: *mut c_void, _im: *mut WlProxy, ctx: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    if ctx == st.context {
        teardown_context(st);
        st.events.push_back(ImV1Event::DisarmRepeatTimer);
        st.events.push_back(ImV1Event::Deactivated);
    } else if !ctx.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                ctx,
                0,
                ptr::null(),
                wl_proxy_get_version(ctx),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
    }
}

extern "C" fn on_ctx_surrounding(
    _: *mut c_void,
    _: *mut WlProxy,
    _: *const c_char,
    _: u32,
    _: u32,
) {
}

extern "C" fn on_ctx_reset(data: *mut c_void, _: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    st.events.push_back(ImV1Event::Reset);
}

extern "C" fn on_ctx_content_type(data: *mut c_void, _: *mut WlProxy, hint: u32, purpose: u32) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    let mapped = wl_im_proto::content_type_v1_to_purpose(hint, purpose);
    st.purpose = mapped;
    st.events.push_back(ImV1Event::PurposeChanged(mapped));
}

extern "C" fn on_ctx_invoke_action(_: *mut c_void, _: *mut WlProxy, _: u32, _: u32) {}

extern "C" fn on_ctx_commit_state(data: *mut c_void, _: *mut WlProxy, serial: u32) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    st.serial = serial;
}

extern "C" fn on_ctx_preferred_language(_: *mut c_void, _: *mut WlProxy, _: *const c_char) {}

extern "C" fn on_kbd_keymap(data: *mut c_void, _: *mut WlProxy, format: u32, fd: c_int, size: u32) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    if format == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 {
        if let Some(rt) = st.xkb.as_mut() {
            let _ = xkb::load_keymap_from_fd(rt, fd, size);
        }
    }
    if fd >= 0 {
        unsafe { close(fd) };
    }
}

extern "C" fn on_kbd_enter(
    _: *mut c_void,
    _: *mut WlProxy,
    _: u32,
    _: *mut WlProxy,
    _: *mut WlArray,
) {
}

extern "C" fn on_kbd_leave(_: *mut c_void, _: *mut WlProxy, _: u32, _: *mut WlProxy) {}

extern "C" fn on_kbd_key(
    data: *mut c_void,
    _: *mut WlProxy,
    serial: u32,
    time: u32,
    key: u32,
    key_state: u32,
) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    handle_grab_key(
        st,
        serial,
        time,
        key,
        key_state,
        repeat_guard::monotonic_now_usec(),
    );
}

extern "C" fn on_kbd_modifiers(
    data: *mut c_void,
    _: *mut WlProxy,
    serial: u32,
    depressed: u32,
    latched: u32,
    locked: u32,
    group: u32,
) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    if let Some(rt) = st.xkb.as_mut() {
        xkb::update_mask(rt, depressed, latched, locked, group);
    }
    if !st.context.is_null() && st.active {
        unsafe {
            wl_proxy_marshal_flags(
                st.context,
                11,
                ptr::null(),
                wl_proxy_get_version(st.context),
                0,
                serial,
                depressed,
                latched,
                locked,
                group,
            );
        }
    }
}

extern "C" fn on_kbd_repeat_info(data: *mut c_void, _: *mut WlProxy, rate: i32, delay: i32) {
    let st = unsafe { &mut *data.cast::<ImV1State>() };
    st.repeat_rate = rate;
    st.repeat_delay_ms = delay;
}
