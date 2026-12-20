//! Wayland `zwp_input_method_v2` frontend (Sway / Hyprland / River / Niri / wlroots).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Implements double-buffered pending/current state (`done` increments `serial`),
//! non-blocking `wl_display_sync` atomic serial-race commit retry (in `wl_im_v2_cb`),
//! `grab_keyboard` + `repeat_guard` software repeat, and exposes `im_proxy` for
//! `zwp_input_popup_surface_v2` attachment.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;

use crate::controller_types::InputPurpose;
use crate::repeat_guard::{self, RepeatDecision, WaylandRepeatGuard};
use crate::wl_im_proto::{
    ImV2Listener, ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE, ZWP_INPUT_METHOD_V2_INTERFACE,
};
use crate::wl_im_v1::repeat_period_ms;
use crate::wl_im_v2_cb::{attach_grab_v2, dispatch_next_commit, IM_V2_LISTENER};
use crate::wl_proto::{
    self, wl_proxy_add_listener, wl_proxy_destroy, wl_proxy_get_version, wl_proxy_marshal_flags,
    WlDisplay, WlProxy, WL_KEYBOARD_KEY_STATE_RELEASED, WL_MARSHAL_FLAG_DESTROY,
};
use crate::xkb::{self, XkbRuntime};

pub use crate::wl_im_v2_cb::{
    evaluate_sync_done, should_retry_commit, split_utf8_chunk, InFlightCommit, SyncDoneAction,
    MAX_COMMIT_CHUNK_BYTES, MAX_COMMIT_RETRIES,
};

const DEFAULT_REPEAT_RATE: i32 = 25;
const DEFAULT_REPEAT_DELAY_MS: i32 = 400;

/// Software key-repeat target while a repeatable key is physically held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldKeyV2 {
    pub serial: u32,
    pub time: u32,
    pub keycode: u32,
    pub sym: u32,
    pub mods: u32,
}

/// Pending double-buffered state staged between `done` events.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PendingImV2 {
    pub active: bool,
    pub purpose: InputPurpose,
    pub text_change_cause: u32,
}

/// High-level events produced by `zwp_input_method_v2` callbacks for `wl_session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImV2Event {
    Activated,
    Deactivated,
    Unavailable,
    StateCommitted {
        serial: u32,
    },
    PurposeChanged(InputPurpose),
    Modifiers {
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    KeymapUpdated,
    Key {
        serial: u32,
        time: u32,
        keycode: u32,
        sym: u32,
        mods: u32,
        is_release: bool,
        is_repeat: bool,
    },
    ArmRepeatTimerMs(u64),
    DisarmRepeatTimer,
}

/// Owned `zwp_input_method_v2` protocol state (always heap-pinned in `Box`).
pub struct ImV2State {
    pub display: *mut WlDisplay,
    pub manager: *mut WlProxy,
    pub im_proxy: *mut WlProxy,
    pub grab_kbd: *mut WlProxy,
    pub pending: PendingImV2,
    pub active: bool,
    pub unavailable: bool,
    pub serial: u32,
    pub purpose: InputPurpose,
    pub repeat_rate: i32,
    pub repeat_delay_ms: i32,
    pub held_key: Option<HeldKeyV2>,
    pub repeat_guard: WaylandRepeatGuard,
    pub xkb: Option<XkbRuntime>,
    pub commit_queue: VecDeque<String>,
    pub in_flight: Option<InFlightCommit>,
    pub events: VecDeque<ImV2Event>,
}

impl Drop for ImV2State {
    fn drop(&mut self) {
        destroy_im_v2(self);
    }
}

/// Allocates a heap-pinned idle `ImV2State` with a default US XKB fallback.
pub fn new_im_v2() -> Box<ImV2State> {
    Box::new(ImV2State {
        display: ptr::null_mut(),
        manager: ptr::null_mut(),
        im_proxy: ptr::null_mut(),
        grab_kbd: ptr::null_mut(),
        pending: PendingImV2::default(),
        active: false,
        unavailable: false,
        serial: 0,
        purpose: InputPurpose::Normal,
        repeat_rate: DEFAULT_REPEAT_RATE,
        repeat_delay_ms: DEFAULT_REPEAT_DELAY_MS,
        held_key: None,
        repeat_guard: WaylandRepeatGuard::default(),
        xkb: xkb::new_us_xkb().ok(),
        commit_queue: VecDeque::new(),
        in_flight: None,
        events: VecDeque::new(),
    })
}

/// Binds `zwp_input_method_manager_v2` from `registry`.
///
/// # Safety
/// `display` and `registry` must be valid Wayland C pointers.
pub unsafe fn bind_manager(
    st: &mut ImV2State,
    display: *mut WlDisplay,
    registry: *mut WlProxy,
    name: u32,
) -> bool {
    if display.is_null() || registry.is_null() || !st.manager.is_null() {
        return false;
    }
    let proxy = wl_proto::registry_bind(registry, name, &ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE, 1);
    if proxy.is_null() {
        return false;
    }
    st.display = display;
    st.manager = proxy;
    true
}

/// Calls `zwp_input_method_manager_v2::get_input_method(seat)` (opcode 0) and
/// attaches `IM_V2_LISTENER`.
///
/// # Safety
/// `seat` must be a valid `wl_seat` proxy; `st` must remain pinned in `Box`.
pub unsafe fn attach_seat(st: &mut ImV2State, seat: *mut WlProxy) -> bool {
    if st.manager.is_null() || seat.is_null() || !st.im_proxy.is_null() {
        return false;
    }
    let proxy = wl_proxy_marshal_flags(
        st.manager,
        0,
        &ZWP_INPUT_METHOD_V2_INTERFACE,
        wl_proxy_get_version(st.manager),
        0,
        seat,
        ptr::null::<c_void>(),
    );
    if proxy.is_null() {
        return false;
    }
    st.im_proxy = proxy;
    let data = (st as *mut ImV2State).cast::<c_void>();
    let listener = (&IM_V2_LISTENER as *const ImV2Listener).cast::<*const c_void>();
    wl_proxy_add_listener(proxy, listener, data) == 0
}

/// Returns the active `zwp_input_method_v2` proxy for `zwp_input_popup_surface_v2`.
pub fn im_v2_proxy(st: &ImV2State) -> *mut WlProxy {
    st.im_proxy
}

/// Pops all queued protocol events ready for `wl_session`.
pub fn drain_events(st: &mut ImV2State) -> Vec<ImV2Event> {
    st.events.drain(..).collect()
}

/// Enqueues `text` (split into UTF-8 safe chunks) and dispatches asynchronously.
pub fn commit_string(st: &mut ImV2State, text: &str) -> bool {
    if !st.active || st.im_proxy.is_null() || text.is_empty() {
        return false;
    }
    let mut rest = text;
    while !rest.is_empty() {
        let (chunk, tail) = split_utf8_chunk(rest, MAX_COMMIT_CHUNK_BYTES);
        st.commit_queue.push_back(chunk.to_string());
        rest = tail;
    }
    dispatch_next_commit(st);
    true
}

/// Clears client inline preedit via `set_preedit_string("", 0, 0)` + `commit(serial)`.
pub fn clear_preedit(st: &ImV2State) -> bool {
    if !st.active || st.im_proxy.is_null() {
        return false;
    }
    unsafe {
        let ver = wl_proxy_get_version(st.im_proxy);
        wl_proxy_marshal_flags(
            st.im_proxy,
            1,
            ptr::null(),
            ver,
            0,
            c"".as_ptr(),
            0i32,
            0i32,
        );
        wl_proxy_marshal_flags(st.im_proxy, 3, ptr::null(), ver, 0, st.serial);
    }
    true
}

/// Applies one `zwp_input_method_v2::done` atomic transition (pure + grab management).
pub fn apply_done(st: &mut ImV2State) {
    st.serial = st.serial.wrapping_add(1);
    let was_active = st.active;
    let prev_purpose = st.purpose;
    st.active = st.pending.active;
    st.purpose = if st.active {
        st.pending.purpose
    } else {
        InputPurpose::Normal
    };

    if !was_active && st.active {
        attach_grab_v2(st);
        st.events.push_back(ImV2Event::Activated);
        if st.purpose != InputPurpose::Normal {
            st.events.push_back(ImV2Event::PurposeChanged(st.purpose));
        }
    } else if was_active && !st.active {
        release_grab_and_commits(st);
        st.events.push_back(ImV2Event::DisarmRepeatTimer);
        st.events.push_back(ImV2Event::Deactivated);
    } else if st.active {
        if st.purpose != prev_purpose {
            st.events.push_back(ImV2Event::PurposeChanged(st.purpose));
        }
        st.events
            .push_back(ImV2Event::StateCommitted { serial: st.serial });
    }
}

/// Evaluates one software key-repeat timer tick for `input-method-v2`.
pub fn on_repeat_tick(
    st: &mut ImV2State,
    now_usec: u64,
    has_pending_io: bool,
) -> (Option<ImV2Event>, Option<u64>) {
    let Some(held) = st.held_key else {
        return (None, None);
    };
    if !st.active || st.repeat_rate <= 0 {
        st.held_key = None;
        return (None, None);
    }
    let next_ms = repeat_period_ms(st.repeat_rate);
    let decision = repeat_guard::evaluate_wayland_repeat(
        &mut st.repeat_guard,
        held.keycode,
        now_usec,
        has_pending_io,
    );
    if decision == RepeatDecision::DropStale {
        return (None, Some(next_ms.max(20)));
    }
    let ev = ImV2Event::Key {
        serial: held.serial,
        time: held.time,
        keycode: held.keycode,
        sym: held.sym,
        mods: held.mods,
        is_release: false,
        is_repeat: true,
    };
    (Some(ev), Some(next_ms))
}

/// Pure helper invoked by `grab_v2::key` (also directly unit-testable).
pub fn handle_grab_key(
    st: &mut ImV2State,
    serial: u32,
    time: u32,
    keycode: u32,
    key_state: u32,
    now_usec: u64,
) {
    let is_release = key_state == WL_KEYBOARD_KEY_STATE_RELEASED;
    let (sym, mods) = st
        .xkb
        .as_ref()
        .map_or((0, 0), |rt| xkb::key_to_sym_and_mods(rt, keycode));
    if !is_release {
        let can_repeat = st.repeat_rate > 0
            && st
                .xkb
                .as_ref()
                .is_some_and(|rt| xkb::key_repeats(rt, keycode));
        if can_repeat {
            repeat_guard::record_key_press_start(&mut st.repeat_guard, keycode, now_usec);
            st.held_key = Some(HeldKeyV2 {
                serial,
                time,
                keycode,
                sym,
                mods,
            });
            let delay = (st.repeat_delay_ms.max(100)) as u64;
            st.events.push_back(ImV2Event::ArmRepeatTimerMs(delay));
        }
    } else if st.held_key.is_some_and(|h| h.keycode == keycode) {
        st.held_key = None;
        repeat_guard::record_key_release(&mut st.repeat_guard, keycode);
        st.events.push_back(ImV2Event::DisarmRepeatTimer);
    }
    st.events.push_back(ImV2Event::Key {
        serial,
        time,
        keycode,
        sym,
        mods,
        is_release,
        is_repeat: false,
    });
}

/// Tears down all owned `input-method-v2` proxies safely.
pub fn destroy_im_v2(st: &mut ImV2State) {
    release_grab_and_commits(st);
    st.active = false;
    if !st.im_proxy.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                st.im_proxy,
                6,
                ptr::null(),
                wl_proxy_get_version(st.im_proxy),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        st.im_proxy = ptr::null_mut();
    }
    if !st.manager.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                st.manager,
                1,
                ptr::null(),
                wl_proxy_get_version(st.manager),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        st.manager = ptr::null_mut();
    }
}

pub(crate) fn release_grab_and_commits(st: &mut ImV2State) {
    st.held_key = None;
    repeat_guard::reset_repeat_guard(&mut st.repeat_guard);
    st.commit_queue.clear();
    if let Some(inflight) = st.in_flight.take() {
        if !inflight.sync_cb.is_null() {
            unsafe { wl_proxy_destroy(inflight.sync_cb) };
        }
    }
    if !st.grab_kbd.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                st.grab_kbd,
                0,
                ptr::null(),
                wl_proxy_get_version(st.grab_kbd),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        st.grab_kbd = ptr::null_mut();
    }
}
