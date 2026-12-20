//! Wayland `zwp_input_method_v1` frontend (Wayfire / Weston / KWin v1).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Heap-pins `ImV1State` via `Box<ImV1State>` so Wayland C listener user_data
//! pointers remain stable for the entire lifetime of the connection.

use std::collections::VecDeque;
use std::ffi::{c_void, CString};
use std::ptr;

use crate::controller_types::InputPurpose;
use crate::repeat_guard::{self, RepeatDecision, WaylandRepeatGuard};
use crate::wl_im_proto::{ImV1Listener, ZWP_INPUT_METHOD_V1_INTERFACE};
use crate::wl_im_v1_cb::IM_V1_LISTENER;
use crate::wl_proto::{
    self, wl_proxy_add_listener, wl_proxy_destroy, wl_proxy_get_version, wl_proxy_marshal_flags,
    WlArray, WlProxy, WL_KEYBOARD_KEY_STATE_PRESSED, WL_KEYBOARD_KEY_STATE_RELEASED,
    WL_MARSHAL_FLAG_DESTROY,
};
use crate::xkb::{self, XkbRuntime};

const DEFAULT_REPEAT_RATE: i32 = 25;
const DEFAULT_REPEAT_DELAY_MS: i32 = 400;

/// NUL-delimited XKB modifier map aligned 1:1 with `voice::hotkey::MOD_*` bits:
/// bit 0=Shift, 1=Lock, 2=Control, 3=Mod1, 4=Mod2, 5=Mod3, 6=Mod4, 7=Mod5.
pub const MODIFIERS_MAP_V1: &[u8] = b"Shift\0Lock\0Control\0Mod1\0Mod2\0Mod3\0Mod4\0Mod5\0";

/// Software key-repeat target while a repeatable key is physically held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldKeyV1 {
    pub serial: u32,
    pub time: u32,
    pub keycode: u32,
    pub sym: u32,
    pub mods: u32,
}

/// High-level events produced by `zwp_input_method_v1` callbacks for the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImV1Event {
    Activated,
    Deactivated,
    Reset,
    PurposeChanged(InputPurpose),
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

/// Owned `zwp_input_method_v1` protocol state (always heap-pinned in `Box`).
pub struct ImV1State {
    pub im_proxy: *mut WlProxy,
    pub context: *mut WlProxy,
    pub grab_kbd: *mut WlProxy,
    pub active: bool,
    pub serial: u32,
    pub purpose: InputPurpose,
    pub repeat_rate: i32,
    pub repeat_delay_ms: i32,
    pub held_key: Option<HeldKeyV1>,
    pub repeat_guard: WaylandRepeatGuard,
    pub xkb: Option<XkbRuntime>,
    pub events: VecDeque<ImV1Event>,
}

impl Drop for ImV1State {
    fn drop(&mut self) {
        destroy_im_v1(self);
    }
}

/// Allocates a heap-pinned idle `ImV1State` with a default US XKB fallback.
pub fn new_im_v1() -> Box<ImV1State> {
    Box::new(ImV1State {
        im_proxy: ptr::null_mut(),
        context: ptr::null_mut(),
        grab_kbd: ptr::null_mut(),
        active: false,
        serial: 0,
        purpose: InputPurpose::Normal,
        repeat_rate: DEFAULT_REPEAT_RATE,
        repeat_delay_ms: DEFAULT_REPEAT_DELAY_MS,
        held_key: None,
        repeat_guard: WaylandRepeatGuard::default(),
        xkb: xkb::new_us_xkb().ok(),
        events: VecDeque::new(),
    })
}

/// Binds `zwp_input_method_v1` from `registry` and attaches listeners to `st`.
///
/// # Safety
/// `registry` must be a valid `wl_registry` proxy; `st` must remain pinned in
/// place until [`destroy_im_v1`] is called.
pub unsafe fn bind_im_v1(st: &mut ImV1State, registry: *mut WlProxy, name: u32) -> bool {
    if registry.is_null() || !st.im_proxy.is_null() {
        return false;
    }
    let proxy = wl_proto::registry_bind(registry, name, &ZWP_INPUT_METHOD_V1_INTERFACE, 1);
    if proxy.is_null() {
        return false;
    }
    st.im_proxy = proxy;
    let data = (st as *mut ImV1State).cast::<c_void>();
    let listener = (&IM_V1_LISTENER as *const ImV1Listener).cast::<*const c_void>();
    wl_proxy_add_listener(proxy, listener, data) == 0
}

/// Pops all queued protocol events ready for session/controller processing.
pub fn drain_events(st: &mut ImV1State) -> Vec<ImV1Event> {
    st.events.drain(..).collect()
}

/// Sends `zwp_input_method_context_v1::commit_string(serial, text)` (opcode 1).
pub fn commit_string(st: &ImV1State, text: &str) -> bool {
    if st.context.is_null() || !st.active {
        return false;
    }
    let Ok(ctext) = CString::new(text) else {
        return false;
    };
    unsafe {
        wl_proxy_marshal_flags(
            st.context,
            1,
            ptr::null(),
            wl_proxy_get_version(st.context),
            0,
            st.serial,
            ctext.as_ptr(),
        );
    }
    true
}

/// Clears client inline preedit via `preedit_string(serial, "", "")` (opcode 2).
pub fn clear_preedit(st: &ImV1State) -> bool {
    if st.context.is_null() || !st.active {
        return false;
    }
    unsafe {
        wl_proxy_marshal_flags(
            st.context,
            2,
            ptr::null(),
            wl_proxy_get_version(st.context),
            0,
            st.serial,
            c"".as_ptr(),
            c"".as_ptr(),
        );
    }
    true
}

/// Forwards an unconsumed hardware key via `context::key` (opcode 10).
pub fn forward_key(st: &ImV1State, serial: u32, time: u32, keycode: u32, is_release: bool) -> bool {
    if st.context.is_null() || !st.active {
        return false;
    }
    let kstate = if is_release {
        WL_KEYBOARD_KEY_STATE_RELEASED
    } else {
        WL_KEYBOARD_KEY_STATE_PRESSED
    };
    unsafe {
        wl_proxy_marshal_flags(
            st.context,
            10,
            ptr::null(),
            wl_proxy_get_version(st.context),
            0,
            serial,
            time,
            keycode,
            kstate,
        );
    }
    true
}

/// Sends `zwp_input_method_context_v1::modifiers_map(map)` (opcode 7) so the
/// compositor decodes `keysym(..., mods)` bitmasks identically to `MOD_*`.
pub fn send_modifiers_map(st: &ImV1State) -> bool {
    if st.context.is_null() || !st.active {
        return false;
    }
    let mut buf = MODIFIERS_MAP_V1.to_vec();
    let mut arr = WlArray {
        size: buf.len(),
        alloc: buf.capacity(),
        data: buf.as_mut_ptr().cast::<c_void>(),
    };
    unsafe {
        wl_proxy_marshal_flags(
            st.context,
            7,
            ptr::null(),
            wl_proxy_get_version(st.context),
            0,
            &mut arr as *mut WlArray,
        );
    }
    true
}

/// Sends a synthetic XKB keysym via `context::keysym` (opcode 8).
pub fn send_keysym(st: &ImV1State, time: u32, sym: u32, is_release: bool, mods: u32) -> bool {
    if st.context.is_null() || !st.active {
        return false;
    }
    let kstate = if is_release {
        WL_KEYBOARD_KEY_STATE_RELEASED
    } else {
        WL_KEYBOARD_KEY_STATE_PRESSED
    };
    unsafe {
        wl_proxy_marshal_flags(
            st.context,
            8,
            ptr::null(),
            wl_proxy_get_version(st.context),
            0,
            st.serial,
            time,
            sym,
            kstate,
            mods,
        );
    }
    true
}

/// Evaluates one software key-repeat timer tick and returns optional repeat event
/// plus next one-shot interval (ms) when the key remains held.
pub fn on_repeat_tick(
    st: &mut ImV1State,
    now_usec: u64,
    has_pending_io: bool,
) -> (Option<ImV1Event>, Option<u64>) {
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
    let ev = ImV1Event::Key {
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

/// Computes repeat period in milliseconds from compositor `rate` (keys/sec).
pub fn repeat_period_ms(rate: i32) -> u64 {
    if rate <= 0 {
        return 0;
    }
    (1_000u64 / (rate as u64)).max(12)
}

/// Pure helper invoked by `grab_keyboard::key` (also directly unit-testable).
pub fn handle_grab_key(
    st: &mut ImV1State,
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
            st.held_key = Some(HeldKeyV1 {
                serial,
                time,
                keycode,
                sym,
                mods,
            });
            let delay = (st.repeat_delay_ms.max(100)) as u64;
            st.events.push_back(ImV1Event::ArmRepeatTimerMs(delay));
        }
    } else if st.held_key.is_some_and(|h| h.keycode == keycode) {
        st.held_key = None;
        repeat_guard::record_key_release(&mut st.repeat_guard, keycode);
        st.events.push_back(ImV1Event::DisarmRepeatTimer);
    }
    st.events.push_back(ImV1Event::Key {
        serial,
        time,
        keycode,
        sym,
        mods,
        is_release,
        is_repeat: false,
    });
}

/// Tears down all Wayland proxies owned by `st` safely.
pub fn destroy_im_v1(st: &mut ImV1State) {
    teardown_context(st);
    if !st.im_proxy.is_null() {
        unsafe { wl_proxy_destroy(st.im_proxy) };
        st.im_proxy = ptr::null_mut();
    }
}

pub(crate) fn teardown_context(st: &mut ImV1State) {
    st.active = false;
    st.held_key = None;
    st.purpose = InputPurpose::Normal;
    repeat_guard::reset_repeat_guard(&mut st.repeat_guard);
    if !st.grab_kbd.is_null() {
        unsafe {
            let ver = wl_proxy_get_version(st.grab_kbd);
            if ver >= 3 {
                wl_proxy_marshal_flags(st.grab_kbd, 0, ptr::null(), ver, WL_MARSHAL_FLAG_DESTROY);
            } else {
                wl_proxy_destroy(st.grab_kbd);
            }
        }
        st.grab_kbd = ptr::null_mut();
    }
    if !st.context.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                st.context,
                0,
                ptr::null(),
                wl_proxy_get_version(st.context),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        st.context = ptr::null_mut();
    }
}
