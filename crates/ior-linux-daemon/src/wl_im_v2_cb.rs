//! Wayland C callback tables and atomic `wl_display_sync` commit-retry engine
//! for `zwp_input_method_v2`.

use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr;

use crate::controller_types::InputPurpose;
use crate::repeat_guard;
use crate::sys_ffi::close;
use crate::wl_im_proto::{
    self, ImV2GrabListener, ImV2Listener, ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE,
};
use crate::wl_im_v2::{
    apply_done, handle_grab_key, release_grab_and_commits, ImV2Event, ImV2State,
};
use crate::wl_proto::{
    self, wl_display_flush, wl_proxy_add_listener, wl_proxy_destroy, wl_proxy_get_version,
    wl_proxy_marshal_flags, WlCallbackListener, WlProxy, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
};
use crate::xkb;

pub const MAX_COMMIT_CHUNK_BYTES: usize = 3072;
pub const MAX_COMMIT_RETRIES: u32 = 3;

/// One in-flight UTF-8 commit chunk awaiting its atomic `wl_display_sync` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InFlightCommit {
    pub sync_cb: *mut WlProxy,
    pub chunk: String,
    pub serial_at_send: u32,
    pub retries: u32,
    pub retry_eligible: bool,
}

/// Outcome returned by pure [`evaluate_sync_done`] when a `wl_callback::done` fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncDoneAction {
    Retry { chunk: String, next_retries: u32 },
    DispatchNext,
    Idle,
}

pub(crate) static IM_V2_LISTENER: ImV2Listener = ImV2Listener {
    activate: on_im_activate,
    deactivate: on_im_deactivate,
    surrounding_text: on_im_surrounding,
    text_change_cause: on_im_text_change_cause,
    content_type: on_im_content_type,
    done: on_im_done,
    unavailable: on_im_unavailable,
};

static IM_V2_GRAB_LISTENER: ImV2GrabListener = ImV2GrabListener {
    keymap: on_grab_keymap,
    key: on_grab_key,
    modifiers: on_grab_modifiers,
    repeat_info: on_grab_repeat_info,
};

static SYNC_CB_LISTENER: WlCallbackListener = WlCallbackListener { done: on_sync_done };

/// Splits `text` into a UTF-8 safe prefix `<= max_bytes` and the remaining tail.
pub fn split_utf8_chunk(text: &str, max_bytes: usize) -> (&str, &str) {
    if text.len() <= max_bytes || max_bytes == 0 {
        return (text, "");
    }
    let mut cut = max_bytes;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    if cut == 0 {
        cut = text.chars().next().map_or(0, char::len_utf8);
    }
    text.split_at(cut)
}

/// Pure retry predicate ported from `wayland_commit.cpp::shouldRetryWaylandCommit`.
pub fn should_retry_commit(
    retry_eligible: bool,
    active: bool,
    serial_at_send: u32,
    current_serial: u32,
    retries: u32,
) -> bool {
    retry_eligible && active && current_serial != serial_at_send && retries < MAX_COMMIT_RETRIES
}

/// Pure state transition evaluated when an in-flight `wl_display_sync` completes.
pub fn evaluate_sync_done(st: &mut ImV2State, done: InFlightCommit) -> SyncDoneAction {
    if should_retry_commit(
        done.retry_eligible,
        st.active,
        done.serial_at_send,
        st.serial,
        done.retries,
    ) {
        SyncDoneAction::Retry {
            chunk: done.chunk,
            next_retries: done.retries + 1,
        }
    } else if st.active && !st.commit_queue.is_empty() {
        SyncDoneAction::DispatchNext
    } else {
        SyncDoneAction::Idle
    }
}

pub(crate) fn attach_grab_v2(st: &mut ImV2State) {
    if st.im_proxy.is_null() || !st.grab_kbd.is_null() {
        return;
    }
    unsafe {
        let grab = wl_proxy_marshal_flags(
            st.im_proxy,
            5,
            &ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE,
            wl_proxy_get_version(st.im_proxy),
            0,
            ptr::null::<c_void>(),
        );
        if !grab.is_null() {
            st.grab_kbd = grab;
            let data = (st as *mut ImV2State).cast::<c_void>();
            let l = (&IM_V2_GRAB_LISTENER as *const ImV2GrabListener).cast::<*const c_void>();
            wl_proxy_add_listener(grab, l, data);
        }
    }
}

pub(crate) fn dispatch_next_commit(st: &mut ImV2State) {
    while st.in_flight.is_none() && st.active && !st.im_proxy.is_null() {
        let Some(chunk) = st.commit_queue.pop_front() else {
            return;
        };
        if !chunk.is_empty() {
            send_chunk_with_sync(st, chunk, 0);
            return;
        }
    }
}

fn send_chunk_with_sync(st: &mut ImV2State, chunk: String, retries: u32) {
    let Ok(ctext) = CString::new(chunk.as_str()) else {
        dispatch_next_commit(st);
        return;
    };
    let pre_flush_ok = !st.display.is_null() && unsafe { wl_display_flush(st.display) >= 0 };
    let serial_at_send = st.serial;
    unsafe {
        let ver = wl_proxy_get_version(st.im_proxy);
        wl_proxy_marshal_flags(st.im_proxy, 0, ptr::null(), ver, 0, ctext.as_ptr());
        wl_proxy_marshal_flags(st.im_proxy, 3, ptr::null(), ver, 0, serial_at_send);
    }
    if st.display.is_null() {
        dispatch_next_commit(st);
        return;
    }
    let cb = unsafe { wl_proto::display_sync(st.display) };
    if cb.is_null() {
        dispatch_next_commit(st);
        return;
    }
    st.in_flight = Some(InFlightCommit {
        sync_cb: cb,
        chunk,
        serial_at_send,
        retries,
        retry_eligible: false,
    });
    unsafe {
        let data = (st as *mut ImV2State).cast::<c_void>();
        let listener = (&SYNC_CB_LISTENER as *const WlCallbackListener).cast::<*const c_void>();
        wl_proxy_add_listener(cb, listener, data);
    }
    let post_flush_ok = unsafe { wl_display_flush(st.display) >= 0 };
    if let Some(inflight) = st.in_flight.as_mut() {
        if inflight.sync_cb == cb {
            inflight.retry_eligible = pre_flush_ok && post_flush_ok;
        }
    }
}

extern "C" fn on_im_activate(data: *mut c_void, _: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    st.pending.active = true;
}

extern "C" fn on_im_deactivate(data: *mut c_void, _: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    st.pending.active = false;
    st.pending.purpose = InputPurpose::Normal;
}

extern "C" fn on_im_surrounding(_: *mut c_void, _: *mut WlProxy, _: *const c_char, _: u32, _: u32) {
}

extern "C" fn on_im_text_change_cause(data: *mut c_void, _: *mut WlProxy, cause: u32) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    st.pending.text_change_cause = cause;
}

extern "C" fn on_im_content_type(data: *mut c_void, _: *mut WlProxy, hint: u32, purpose: u32) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    st.pending.purpose = wl_im_proto::content_type_v2_to_purpose(hint, purpose);
}

extern "C" fn on_im_done(data: *mut c_void, _: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    apply_done(st);
}

extern "C" fn on_im_unavailable(data: *mut c_void, _: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    release_grab_and_commits(st);
    st.active = false;
    st.pending.active = false;
    st.unavailable = true;
    st.events.push_back(ImV2Event::DisarmRepeatTimer);
    st.events.push_back(ImV2Event::Unavailable);
}

extern "C" fn on_grab_keymap(
    data: *mut c_void,
    _: *mut WlProxy,
    format: u32,
    fd: c_int,
    size: u32,
) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    if format == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 {
        if let Some(rt) = st.xkb.as_mut() {
            if xkb::load_keymap_from_fd(rt, fd, size).is_ok() {
                st.events.push_back(ImV2Event::KeymapUpdated);
            }
        }
    }
    if fd >= 0 {
        unsafe { close(fd) };
    }
}

extern "C" fn on_grab_key(
    data: *mut c_void,
    _: *mut WlProxy,
    serial: u32,
    time: u32,
    key: u32,
    key_state: u32,
) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    handle_grab_key(
        st,
        serial,
        time,
        key,
        key_state,
        repeat_guard::monotonic_now_usec(),
    );
}

extern "C" fn on_grab_modifiers(
    data: *mut c_void,
    _: *mut WlProxy,
    _serial: u32,
    depressed: u32,
    latched: u32,
    locked: u32,
    group: u32,
) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    if let Some(rt) = st.xkb.as_mut() {
        xkb::update_mask(rt, depressed, latched, locked, group);
    }
    st.events.push_back(ImV2Event::Modifiers {
        depressed,
        latched,
        locked,
        group,
    });
}

extern "C" fn on_grab_repeat_info(data: *mut c_void, _: *mut WlProxy, rate: i32, delay: i32) {
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    st.repeat_rate = rate;
    st.repeat_delay_ms = delay;
}

extern "C" fn on_sync_done(data: *mut c_void, cb: *mut WlProxy, _cb_data: u32) {
    unsafe { wl_proxy_destroy(cb) };
    if data.is_null() {
        return;
    }
    let st = unsafe { &mut *data.cast::<ImV2State>() };
    if !st.in_flight.as_ref().is_some_and(|f| f.sync_cb == cb) {
        return;
    }
    let Some(done) = st.in_flight.take() else {
        return;
    };
    match evaluate_sync_done(st, done) {
        SyncDoneAction::Retry {
            chunk,
            next_retries,
        } => send_chunk_with_sync(st, chunk, next_retries),
        SyncDoneAction::DispatchNext => dispatch_next_commit(st),
        SyncDoneAction::Idle => {}
    }
}
