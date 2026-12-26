//! Core `libwayland-client` C-ABI bindings, listener tables, and non-blocking
//! display dispatch helpers (zero crates.io external dependencies).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::io;
use std::ptr;

use crate::sys_ffi::{poll, PollFd, EAGAIN, POLLIN};

pub const WL_MARSHAL_FLAG_DESTROY: u32 = 1;
pub const WL_SEAT_CAPABILITY_POINTER: u32 = 1;
pub const WL_SEAT_CAPABILITY_KEYBOARD: u32 = 2;
pub const WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1: u32 = 1;
pub const WL_KEYBOARD_KEY_STATE_RELEASED: u32 = 0;
pub const WL_KEYBOARD_KEY_STATE_PRESSED: u32 = 1;
pub const WL_POINTER_BUTTON_STATE_RELEASED: u32 = 0;
pub const WL_POINTER_BUTTON_STATE_PRESSED: u32 = 1;
pub const WL_OUTPUT_MODE_CURRENT: u32 = 0x1;
pub const WL_SHM_FORMAT_ARGB8888: u32 = 0;

// `wl_surface` request opcodes (from `wayland-client-protocol.h`).
pub const WL_SURFACE_DESTROY: u32 = 0;
pub const WL_SURFACE_ATTACH: u32 = 1;
pub const WL_SURFACE_DAMAGE: u32 = 2;
pub const WL_SURFACE_SET_OPAQUE_REGION: u32 = 4;
pub const WL_SURFACE_SET_INPUT_REGION: u32 = 5;
pub const WL_SURFACE_COMMIT: u32 = 6;
pub const WL_SURFACE_SET_BUFFER_SCALE: u32 = 8;
pub const WL_SURFACE_DAMAGE_BUFFER: u32 = 9;

#[repr(C)]
pub struct WlDisplay {
    _private: [u8; 0],
}

#[repr(C)]
pub struct WlProxy {
    _private: [u8; 0],
}

#[repr(C)]
pub struct WlArray {
    pub size: usize,
    pub alloc: usize,
    pub data: *mut c_void,
}

#[repr(transparent)]
pub struct SyncPtr<T>(pub *const T);
unsafe impl<T> Sync for SyncPtr<T> {}

#[repr(C)]
pub struct WlMessage {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub types: *const SyncPtr<WlInterface>,
}
unsafe impl Sync for WlMessage {}

#[repr(C)]
pub struct WlInterface {
    pub name: *const c_char,
    pub version: c_int,
    pub method_count: c_int,
    pub methods: *const WlMessage,
    pub event_count: c_int,
    pub events: *const WlMessage,
}
unsafe impl Sync for WlInterface {}

#[repr(C)]
pub struct WlRegistryListener {
    pub global: extern "C" fn(*mut c_void, *mut WlProxy, u32, *const c_char, u32),
    pub global_remove: extern "C" fn(*mut c_void, *mut WlProxy, u32),
}

#[repr(C)]
pub struct WlCallbackListener {
    pub done: extern "C" fn(*mut c_void, *mut WlProxy, u32),
}

#[repr(C)]
pub struct WlSeatListener {
    pub capabilities: extern "C" fn(*mut c_void, *mut WlProxy, u32),
    pub name: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
}

#[repr(C)]
pub struct WlKeyboardListener {
    pub keymap: extern "C" fn(*mut c_void, *mut WlProxy, u32, c_int, u32),
    pub enter: extern "C" fn(*mut c_void, *mut WlProxy, u32, *mut WlProxy, *mut WlArray),
    pub leave: extern "C" fn(*mut c_void, *mut WlProxy, u32, *mut WlProxy),
    pub key: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, u32, u32),
    pub modifiers: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, u32, u32, u32),
    pub repeat_info: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32),
}

#[repr(C)]
pub struct WlPointerListener {
    pub enter: extern "C" fn(*mut c_void, *mut WlProxy, u32, *mut WlProxy, i32, i32),
    pub leave: extern "C" fn(*mut c_void, *mut WlProxy, u32, *mut WlProxy),
    pub motion: extern "C" fn(*mut c_void, *mut WlProxy, u32, i32, i32),
    pub button: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, u32, u32),
    pub axis: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, i32),
    pub frame: extern "C" fn(*mut c_void, *mut WlProxy),
    pub axis_source: extern "C" fn(*mut c_void, *mut WlProxy, u32),
    pub axis_stop: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32),
    pub axis_discrete: extern "C" fn(*mut c_void, *mut WlProxy, u32, i32),
}

#[repr(C)]
pub struct WlOutputListener {
    pub geometry: extern "C" fn(
        *mut c_void,
        *mut WlProxy,
        i32,
        i32,
        i32,
        i32,
        i32,
        *const c_char,
        *const c_char,
        i32,
    ),
    pub mode: extern "C" fn(*mut c_void, *mut WlProxy, u32, i32, i32, i32),
    pub done: extern "C" fn(*mut c_void, *mut WlProxy),
    pub scale: extern "C" fn(*mut c_void, *mut WlProxy, i32),
}

#[repr(C)]
pub struct WlBufferListener {
    pub release: extern "C" fn(*mut c_void, *mut WlProxy),
}

#[link(name = "wayland-client")]
extern "C" {
    pub static wl_registry_interface: WlInterface;
    pub static wl_callback_interface: WlInterface;
    pub static wl_compositor_interface: WlInterface;
    pub static wl_shm_interface: WlInterface;
    pub static wl_shm_pool_interface: WlInterface;
    pub static wl_buffer_interface: WlInterface;
    pub static wl_surface_interface: WlInterface;
    pub static wl_region_interface: WlInterface;
    pub static wl_seat_interface: WlInterface;
    pub static wl_keyboard_interface: WlInterface;
    pub static wl_pointer_interface: WlInterface;
    pub static wl_output_interface: WlInterface;

    pub fn wl_display_connect(name: *const c_char) -> *mut WlDisplay;
    pub fn wl_display_disconnect(display: *mut WlDisplay);
    pub fn wl_display_get_fd(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_get_error(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_prepare_read(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_cancel_read(display: *mut WlDisplay);
    pub fn wl_display_read_events(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_dispatch_pending(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_flush(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_roundtrip(display: *mut WlDisplay) -> c_int;

    pub fn wl_proxy_add_listener(
        proxy: *mut WlProxy,
        implementation: *const *const c_void,
        data: *mut c_void,
    ) -> c_int;
    pub fn wl_proxy_get_version(proxy: *mut WlProxy) -> u32;
    pub fn wl_proxy_destroy(proxy: *mut WlProxy);
    pub fn wl_proxy_marshal_flags(
        proxy: *mut WlProxy,
        opcode: u32,
        interface: *const WlInterface,
        version: u32,
        flags: u32,
        ...
    ) -> *mut WlProxy;
}

pub const fn wl_msg(
    name: &'static CStr,
    sig: &'static CStr,
    types: *const SyncPtr<WlInterface>,
) -> WlMessage {
    WlMessage {
        name: name.as_ptr(),
        signature: sig.as_ptr(),
        types,
    }
}

pub static NULL_TYPES_5: [SyncPtr<WlInterface>; 5] = [
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
];

pub const fn null_msg(name: &'static CStr, sig: &'static CStr) -> WlMessage {
    wl_msg(name, sig, NULL_TYPES_5.as_ptr())
}

/// Converts Wayland 24.8 fixed-point coordinate to `f32`.
pub fn wl_fixed_to_f32(fixed: i32) -> f32 {
    (fixed as f64 / 256.0) as f32
}

/// Issues `wl_display::sync` (opcode 0) returning a `wl_callback` proxy.
///
/// # Safety
/// `display` must be a valid non-null `WlDisplay*`.
pub unsafe fn display_sync(display: *mut WlDisplay) -> *mut WlProxy {
    let p = display.cast::<WlProxy>();
    wl_proxy_marshal_flags(
        p,
        0,
        &wl_callback_interface,
        wl_proxy_get_version(p),
        0,
        ptr::null::<c_void>(),
    )
}

/// Issues `wl_display::get_registry` (opcode 1).
///
/// # Safety
/// `display` must be a valid non-null `WlDisplay*`.
pub unsafe fn display_get_registry(display: *mut WlDisplay) -> *mut WlProxy {
    let p = display.cast::<WlProxy>();
    wl_proxy_marshal_flags(
        p,
        1,
        &wl_registry_interface,
        wl_proxy_get_version(p),
        0,
        ptr::null::<c_void>(),
    )
}

/// Issues `wl_registry::bind` (opcode 0).
///
/// # Safety
/// `registry` and `iface` must be valid non-null Wayland C pointers.
pub unsafe fn registry_bind(
    registry: *mut WlProxy,
    name: u32,
    iface: *const WlInterface,
    version: u32,
) -> *mut WlProxy {
    wl_proxy_marshal_flags(
        registry,
        0,
        iface,
        version,
        0,
        name,
        (*iface).name,
        version,
        ptr::null::<c_void>(),
    )
}

/// Non-blocking epoll-driven dispatch cycle for a `wl_display`.
///
/// Drains pending events, reads new socket bytes without blocking, dispatches
/// callbacks, and flushes outbound requests. Returns `false` on fatal display
/// disconnect/protocol error.
///
/// # Safety
/// `display` must be a valid `WlDisplay*` or null.
pub unsafe fn dispatch_nonblocking(display: *mut WlDisplay) -> bool {
    const POLLERR: i16 = 0x008;
    const POLLHUP: i16 = 0x010;
    const POLLNVAL: i16 = 0x020;

    if display.is_null() || wl_display_get_error(display) != 0 {
        return false;
    }
    while wl_display_prepare_read(display) != 0 {
        if wl_display_dispatch_pending(display) < 0 {
            return false;
        }
    }
    if wl_display_flush(display) < 0 {
        let err = io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if err != EAGAIN {
            wl_display_cancel_read(display);
            return false;
        }
    }
    let fd = wl_display_get_fd(display);
    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let ready = poll(&mut pfd, 1, 0);
    if ready > 0 && (pfd.revents & POLLIN) != 0 {
        if wl_display_read_events(display) < 0 {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if err != EAGAIN {
                return false;
            }
        }
    } else if ready > 0 && (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
        wl_display_cancel_read(display);
        return false;
    } else {
        wl_display_cancel_read(display);
    }
    if wl_display_dispatch_pending(display) < 0 {
        return false;
    }
    let _ = wl_display_flush(display);
    wl_display_get_error(display) == 0
}
