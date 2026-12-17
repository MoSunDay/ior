//! Raw Wayland client C-ABI bindings (`libwayland-client`) and wire-protocol
//! `wl_interface` descriptors for foreign-toplevel, virtual-pointer,
//! virtual-keyboard, and xdg-output.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;

pub const WL_MARSHAL_FLAG_DESTROY: u32 = 1;
pub const WL_POINTER_BUTTON_STATE_RELEASED: u32 = 0;
pub const WL_POINTER_BUTTON_STATE_PRESSED: u32 = 1;
pub const WL_POINTER_AXIS_VERTICAL_SCROLL: u32 = 0;
pub const WL_POINTER_AXIS_HORIZONTAL_SCROLL: u32 = 1;
pub const WL_POINTER_AXIS_SOURCE_WHEEL: u32 = 0;
pub const WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1: u32 = 1;
pub const WL_KEYBOARD_KEY_STATE_RELEASED: u32 = 0;
pub const WL_KEYBOARD_KEY_STATE_PRESSED: u32 = 1;
pub const WL_OUTPUT_MODE_CURRENT: u32 = 0x1;

pub const TOPLEVEL_STATE_MAXIMIZED: u32 = 0;
pub const TOPLEVEL_STATE_MINIMIZED: u32 = 1;
pub const TOPLEVEL_STATE_ACTIVATED: u32 = 2;
pub const TOPLEVEL_STATE_FULLSCREEN: u32 = 3;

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
    pub name: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
    pub description: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
}

#[repr(C)]
pub struct ZxdgOutputListener {
    pub logical_position: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32),
    pub logical_size: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32),
    pub done: extern "C" fn(*mut c_void, *mut WlProxy),
    pub name: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
    pub description: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
}

#[repr(C)]
pub struct ForeignToplevelMgrListener {
    pub toplevel: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlProxy),
    pub finished: extern "C" fn(*mut c_void, *mut WlProxy),
}

#[repr(C)]
pub struct ForeignToplevelHandleListener {
    pub title: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
    pub app_id: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
    pub output_enter: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlProxy),
    pub output_leave: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlProxy),
    pub state: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlArray),
    pub done: extern "C" fn(*mut c_void, *mut WlProxy),
    pub closed: extern "C" fn(*mut c_void, *mut WlProxy),
    pub parent: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlProxy),
}

#[link(name = "wayland-client")]
extern "C" {
    pub static wl_registry_interface: WlInterface;
    pub static wl_seat_interface: WlInterface;
    pub static wl_output_interface: WlInterface;

    pub fn wl_display_connect(name: *const c_char) -> *mut WlDisplay;
    pub fn wl_display_disconnect(display: *mut WlDisplay);
    pub fn wl_display_roundtrip(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_flush(display: *mut WlDisplay) -> c_int;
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

pub fn wl_fixed_from_int(v: i32) -> i32 {
    v * 256
}

const fn msg(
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

const fn null_msg(name: &'static CStr, sig: &'static CStr) -> WlMessage {
    msg(name, sig, NULL_TYPES_5.as_ptr())
}

static NULL_TYPES_5: [SyncPtr<WlInterface>; 5] = [
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
];

// --- zwlr_foreign_toplevel_manager_v1 / handle_v1 ---
static TOPLEVEL_OUT_TYPES: [SyncPtr<WlInterface>; 1] = [SyncPtr(unsafe { &wl_output_interface })];
static TOPLEVEL_SEAT_TYPES: [SyncPtr<WlInterface>; 1] = [SyncPtr(unsafe { &wl_seat_interface })];
static TOPLEVEL_HANDLE_TYPES: [SyncPtr<WlInterface>; 1] =
    [SyncPtr(&ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_INTERFACE)];

static TOPLEVEL_HANDLE_REQS: [WlMessage; 10] = [
    null_msg(c"set_maximized", c""),
    null_msg(c"unset_maximized", c""),
    null_msg(c"set_minimized", c""),
    null_msg(c"unset_minimized", c""),
    msg(c"activate", c"o", TOPLEVEL_SEAT_TYPES.as_ptr()),
    null_msg(c"close", c""),
    null_msg(c"set_rectangle", c"oiiii"),
    null_msg(c"destroy", c""),
    msg(c"set_fullscreen", c"2?o", TOPLEVEL_OUT_TYPES.as_ptr()),
    null_msg(c"unset_fullscreen", c"2"),
];
static TOPLEVEL_HANDLE_EVS: [WlMessage; 8] = [
    null_msg(c"title", c"s"),
    null_msg(c"app_id", c"s"),
    msg(c"output_enter", c"o", TOPLEVEL_OUT_TYPES.as_ptr()),
    msg(c"output_leave", c"o", TOPLEVEL_OUT_TYPES.as_ptr()),
    null_msg(c"state", c"a"),
    null_msg(c"done", c""),
    null_msg(c"closed", c""),
    msg(c"parent", c"3?o", TOPLEVEL_HANDLE_TYPES.as_ptr()),
];
pub static ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwlr_foreign_toplevel_handle_v1".as_ptr(),
    version: 3,
    method_count: 10,
    methods: TOPLEVEL_HANDLE_REQS.as_ptr(),
    event_count: 8,
    events: TOPLEVEL_HANDLE_EVS.as_ptr(),
};
static TOPLEVEL_MGR_REQS: [WlMessage; 1] = [null_msg(c"stop", c"")];
static TOPLEVEL_MGR_EVS: [WlMessage; 2] = [
    msg(c"toplevel", c"n", TOPLEVEL_HANDLE_TYPES.as_ptr()),
    null_msg(c"finished", c""),
];
pub static ZWLR_FOREIGN_TOPLEVEL_MANAGER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwlr_foreign_toplevel_manager_v1".as_ptr(),
    version: 3,
    method_count: 1,
    methods: TOPLEVEL_MGR_REQS.as_ptr(),
    event_count: 2,
    events: TOPLEVEL_MGR_EVS.as_ptr(),
};

// --- zwlr_virtual_pointer_manager_v1 / virtual_pointer_v1 ---
static VPTR_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(unsafe { &wl_seat_interface }),
    SyncPtr(&ZWLR_VIRTUAL_POINTER_V1_INTERFACE),
];
static VPTR_OUT_TYPES: [SyncPtr<WlInterface>; 3] = [
    SyncPtr(unsafe { &wl_seat_interface }),
    SyncPtr(unsafe { &wl_output_interface }),
    SyncPtr(&ZWLR_VIRTUAL_POINTER_V1_INTERFACE),
];
static VPTR_MGR_REQS: [WlMessage; 3] = [
    msg(c"create_virtual_pointer", c"?on", VPTR_TYPES.as_ptr()),
    null_msg(c"destroy", c""),
    msg(
        c"create_virtual_pointer_with_output",
        c"2?o?on",
        VPTR_OUT_TYPES.as_ptr(),
    ),
];
pub static ZWLR_VIRTUAL_POINTER_MANAGER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwlr_virtual_pointer_manager_v1".as_ptr(),
    version: 2,
    method_count: 3,
    methods: VPTR_MGR_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};
static VPTR_REQS: [WlMessage; 9] = [
    null_msg(c"motion", c"uff"),
    null_msg(c"motion_absolute", c"uuuuu"),
    null_msg(c"button", c"uuu"),
    null_msg(c"axis", c"uuf"),
    null_msg(c"frame", c""),
    null_msg(c"axis_source", c"u"),
    null_msg(c"axis_stop", c"uu"),
    null_msg(c"axis_discrete", c"uufi"),
    null_msg(c"destroy", c""),
];
pub static ZWLR_VIRTUAL_POINTER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwlr_virtual_pointer_v1".as_ptr(),
    version: 2,
    method_count: 9,
    methods: VPTR_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

// --- zwp_virtual_keyboard_manager_v1 / virtual_keyboard_v1 ---
static VKBD_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(unsafe { &wl_seat_interface }),
    SyncPtr(&ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE),
];
static VKBD_MGR_REQS: [WlMessage; 1] =
    [msg(c"create_virtual_keyboard", c"on", VKBD_TYPES.as_ptr())];
pub static ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_virtual_keyboard_manager_v1".as_ptr(),
    version: 1,
    method_count: 1,
    methods: VKBD_MGR_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};
static VKBD_REQS: [WlMessage; 4] = [
    null_msg(c"keymap", c"uhu"),
    null_msg(c"key", c"uuu"),
    null_msg(c"modifiers", c"uuuu"),
    null_msg(c"destroy", c""),
];
pub static ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_virtual_keyboard_v1".as_ptr(),
    version: 1,
    method_count: 4,
    methods: VKBD_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

// --- zxdg_output_manager_v1 / zxdg_output_v1 ---
static XDG_OUT_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(&ZXDG_OUTPUT_V1_INTERFACE),
    SyncPtr(unsafe { &wl_output_interface }),
];
static XDG_MGR_REQS: [WlMessage; 2] = [
    null_msg(c"destroy", c""),
    msg(c"get_xdg_output", c"no", XDG_OUT_TYPES.as_ptr()),
];
pub static ZXDG_OUTPUT_MANAGER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zxdg_output_manager_v1".as_ptr(),
    version: 3,
    method_count: 2,
    methods: XDG_MGR_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};
static XDG_OUT_REQS: [WlMessage; 1] = [null_msg(c"destroy", c"")];
static XDG_OUT_EVS: [WlMessage; 5] = [
    null_msg(c"logical_position", c"ii"),
    null_msg(c"logical_size", c"ii"),
    null_msg(c"done", c""),
    null_msg(c"name", c"2s"),
    null_msg(c"description", c"2s"),
];
pub static ZXDG_OUTPUT_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zxdg_output_v1".as_ptr(),
    version: 3,
    method_count: 1,
    methods: XDG_OUT_REQS.as_ptr(),
    event_count: 5,
    events: XDG_OUT_EVS.as_ptr(),
};

/// # Safety
/// `display` must be a valid non-null pointer returned by `wl_display_connect`.
pub(crate) unsafe fn display_get_registry(display: *mut WlDisplay) -> *mut WlProxy {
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

/// # Safety
/// `registry` and `iface` must be valid non-null Wayland C pointers.
pub(crate) unsafe fn registry_bind(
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
