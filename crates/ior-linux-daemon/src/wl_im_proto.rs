//! Wayland IME and overlay protocol `wl_interface` descriptor tables:
//! - `zwp_input_method_v1` / `zwp_input_method_context_v1` (Wayfire/Weston/KWin)
//! - `zwp_input_panel_v1` / `zwp_input_panel_surface_v1`
//! - `zwp_input_method_manager_v2` / `zwp_input_method_v2` /
//!   `zwp_input_popup_surface_v2` / `zwp_input_method_keyboard_grab_v2`
//! - `zwp_virtual_keyboard_manager_v1` / `zwp_virtual_keyboard_v1`
//! - `zwlr_layer_shell_v1` / `zwlr_layer_surface_v1`
//! - `zxdg_output_manager_v1` / `zxdg_output_v1` (exact fractional output scale)

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use crate::controller_types::InputPurpose;
use crate::wl_proto::{
    null_msg, wl_keyboard_interface, wl_msg, wl_output_interface, wl_seat_interface,
    wl_surface_interface, SyncPtr, WlInterface, WlMessage, WlProxy,
};

pub const CONTENT_HINT_HIDDEN_TEXT: u32 = 0x40;
pub const CONTENT_PURPOSE_PASSWORD: u32 = 8;
pub const CONTENT_PURPOSE_V3_PIN: u32 = 9;

pub const LAYER_SHELL_OVERLAY: u32 = 3;
pub const LAYER_ANCHOR_TOP: u32 = 1;
pub const LAYER_ANCHOR_BOTTOM: u32 = 2;
pub const LAYER_ANCHOR_LEFT: u32 = 4;
pub const LAYER_KEYBOARD_NONE: u32 = 0;

/// Maps `text-input-v1` `(hint, purpose)` to [`InputPurpose`].
/// Note: in v1 `purpose == 9` is `date` (not PIN), so only `password` (8) or
/// `hidden_text` (`0x40`) triggers password bypass.
pub fn content_type_v1_to_purpose(hint: u32, purpose: u32) -> InputPurpose {
    if purpose == CONTENT_PURPOSE_PASSWORD || (hint & CONTENT_HINT_HIDDEN_TEXT) != 0 {
        InputPurpose::Password
    } else {
        InputPurpose::Normal
    }
}

/// Maps `text-input-v3` / `input-method-v2` `(hint, purpose)` to [`InputPurpose`].
pub fn content_type_v2_to_purpose(hint: u32, purpose: u32) -> InputPurpose {
    if purpose == CONTENT_PURPOSE_V3_PIN {
        InputPurpose::Pin
    } else if purpose == CONTENT_PURPOSE_PASSWORD || (hint & CONTENT_HINT_HIDDEN_TEXT) != 0 {
        InputPurpose::Password
    } else {
        InputPurpose::Normal
    }
}

// --- Listener C tables ---

#[repr(C)]
pub struct ImV1Listener {
    pub activate: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlProxy),
    pub deactivate: extern "C" fn(*mut c_void, *mut WlProxy, *mut WlProxy),
}

#[repr(C)]
pub struct ImContextV1Listener {
    pub surrounding_text: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char, u32, u32),
    pub reset: extern "C" fn(*mut c_void, *mut WlProxy),
    pub content_type: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32),
    pub invoke_action: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32),
    pub commit_state: extern "C" fn(*mut c_void, *mut WlProxy, u32),
    pub preferred_language: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
}

#[repr(C)]
pub struct ImV2Listener {
    pub activate: extern "C" fn(*mut c_void, *mut WlProxy),
    pub deactivate: extern "C" fn(*mut c_void, *mut WlProxy),
    pub surrounding_text: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char, u32, u32),
    pub text_change_cause: extern "C" fn(*mut c_void, *mut WlProxy, u32),
    pub content_type: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32),
    pub done: extern "C" fn(*mut c_void, *mut WlProxy),
    pub unavailable: extern "C" fn(*mut c_void, *mut WlProxy),
}

#[repr(C)]
pub struct ImV2GrabListener {
    pub keymap: extern "C" fn(*mut c_void, *mut WlProxy, u32, c_int, u32),
    pub key: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, u32, u32),
    pub modifiers: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, u32, u32, u32),
    pub repeat_info: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32),
}

#[repr(C)]
pub struct PopupV2Listener {
    pub text_input_rectangle: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32, i32, i32),
}

#[repr(C)]
pub struct LayerSurfaceListener {
    pub configure: extern "C" fn(*mut c_void, *mut WlProxy, u32, u32, u32),
    pub closed: extern "C" fn(*mut c_void, *mut WlProxy),
}

#[repr(C)]
pub struct XdgOutputV1Listener {
    pub logical_position: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32),
    pub logical_size: extern "C" fn(*mut c_void, *mut WlProxy, i32, i32),
    pub done: extern "C" fn(*mut c_void, *mut WlProxy),
    pub name: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
    pub description: extern "C" fn(*mut c_void, *mut WlProxy, *const c_char),
}

// --- input-method-unstable-v1 ---

static IM_CTX_V1_GRAB_TYPES: [SyncPtr<WlInterface>; 1] =
    [SyncPtr(unsafe { &wl_keyboard_interface })];
static IM_CTX_V1_REQS: [WlMessage; 14] = [
    null_msg(c"destroy", c""),
    null_msg(c"commit_string", c"us"),
    null_msg(c"preedit_string", c"uss"),
    null_msg(c"preedit_styling", c"uuu"),
    null_msg(c"preedit_cursor", c"i"),
    null_msg(c"delete_surrounding_text", c"iu"),
    null_msg(c"cursor_position", c"ii"),
    null_msg(c"modifiers_map", c"a"),
    null_msg(c"keysym", c"uuuuu"),
    wl_msg(c"grab_keyboard", c"n", IM_CTX_V1_GRAB_TYPES.as_ptr()),
    null_msg(c"key", c"uuuu"),
    null_msg(c"modifiers", c"uuuuu"),
    null_msg(c"language", c"us"),
    null_msg(c"text_direction", c"uu"),
];
static IM_CTX_V1_EVS: [WlMessage; 6] = [
    null_msg(c"surrounding_text", c"suu"),
    null_msg(c"reset", c""),
    null_msg(c"content_type", c"uu"),
    null_msg(c"invoke_action", c"uu"),
    null_msg(c"commit_state", c"u"),
    null_msg(c"preferred_language", c"s"),
];
pub static ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_method_context_v1".as_ptr(),
    version: 1,
    method_count: 14,
    methods: IM_CTX_V1_REQS.as_ptr(),
    event_count: 6,
    events: IM_CTX_V1_EVS.as_ptr(),
};

static IM_V1_CTX_TYPES: [SyncPtr<WlInterface>; 1] =
    [SyncPtr(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE)];
static IM_V1_EVS: [WlMessage; 2] = [
    wl_msg(c"activate", c"n", IM_V1_CTX_TYPES.as_ptr()),
    wl_msg(c"deactivate", c"o", IM_V1_CTX_TYPES.as_ptr()),
];
pub static ZWP_INPUT_METHOD_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_method_v1".as_ptr(),
    version: 1,
    method_count: 0,
    methods: ptr::null(),
    event_count: 2,
    events: IM_V1_EVS.as_ptr(),
};

static PANEL_SURF_V1_TOP_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(unsafe { &wl_output_interface }),
    SyncPtr(ptr::null()),
];
static PANEL_SURF_V1_REQS: [WlMessage; 2] = [
    wl_msg(c"set_toplevel", c"ou", PANEL_SURF_V1_TOP_TYPES.as_ptr()),
    null_msg(c"set_overlay_panel", c""),
];
pub static ZWP_INPUT_PANEL_SURFACE_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_panel_surface_v1".as_ptr(),
    version: 1,
    method_count: 2,
    methods: PANEL_SURF_V1_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

static PANEL_V1_GET_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(&ZWP_INPUT_PANEL_SURFACE_V1_INTERFACE),
    SyncPtr(unsafe { &wl_surface_interface }),
];
static PANEL_V1_REQS: [WlMessage; 1] = [wl_msg(
    c"get_input_panel_surface",
    c"no",
    PANEL_V1_GET_TYPES.as_ptr(),
)];
pub static ZWP_INPUT_PANEL_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_panel_v1".as_ptr(),
    version: 1,
    method_count: 1,
    methods: PANEL_V1_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

// --- input-method-unstable-v2 ---

static POPUP_V2_REQS: [WlMessage; 1] = [null_msg(c"destroy", c"")];
static POPUP_V2_EVS: [WlMessage; 1] = [null_msg(c"text_input_rectangle", c"iiii")];
pub static ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_popup_surface_v2".as_ptr(),
    version: 1,
    method_count: 1,
    methods: POPUP_V2_REQS.as_ptr(),
    event_count: 1,
    events: POPUP_V2_EVS.as_ptr(),
};

static GRAB_V2_REQS: [WlMessage; 1] = [null_msg(c"release", c"")];
static GRAB_V2_EVS: [WlMessage; 4] = [
    null_msg(c"keymap", c"uhu"),
    null_msg(c"key", c"uuuu"),
    null_msg(c"modifiers", c"uuuuu"),
    null_msg(c"repeat_info", c"ii"),
];
pub static ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_method_keyboard_grab_v2".as_ptr(),
    version: 1,
    method_count: 1,
    methods: GRAB_V2_REQS.as_ptr(),
    event_count: 4,
    events: GRAB_V2_EVS.as_ptr(),
};

static IM_V2_POPUP_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(&ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE),
    SyncPtr(unsafe { &wl_surface_interface }),
];
static IM_V2_GRAB_TYPES: [SyncPtr<WlInterface>; 1] =
    [SyncPtr(&ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE)];
static IM_V2_REQS: [WlMessage; 7] = [
    null_msg(c"commit_string", c"s"),
    null_msg(c"set_preedit_string", c"sii"),
    null_msg(c"delete_surrounding_text", c"uu"),
    null_msg(c"commit", c"u"),
    wl_msg(
        c"get_input_popup_surface",
        c"no",
        IM_V2_POPUP_TYPES.as_ptr(),
    ),
    wl_msg(c"grab_keyboard", c"n", IM_V2_GRAB_TYPES.as_ptr()),
    null_msg(c"destroy", c""),
];
static IM_V2_EVS: [WlMessage; 7] = [
    null_msg(c"activate", c""),
    null_msg(c"deactivate", c""),
    null_msg(c"surrounding_text", c"suu"),
    null_msg(c"text_change_cause", c"u"),
    null_msg(c"content_type", c"uu"),
    null_msg(c"done", c""),
    null_msg(c"unavailable", c""),
];
pub static ZWP_INPUT_METHOD_V2_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_method_v2".as_ptr(),
    version: 1,
    method_count: 7,
    methods: IM_V2_REQS.as_ptr(),
    event_count: 7,
    events: IM_V2_EVS.as_ptr(),
};

static IM_MGR_V2_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(unsafe { &wl_seat_interface }),
    SyncPtr(&ZWP_INPUT_METHOD_V2_INTERFACE),
];
static IM_MGR_V2_REQS: [WlMessage; 2] = [
    wl_msg(c"get_input_method", c"on", IM_MGR_V2_TYPES.as_ptr()),
    null_msg(c"destroy", c""),
];
pub static ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_input_method_manager_v2".as_ptr(),
    version: 1,
    method_count: 2,
    methods: IM_MGR_V2_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

// --- virtual-keyboard-unstable-v1 ---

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

static VKBD_MGR_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(unsafe { &wl_seat_interface }),
    SyncPtr(&ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE),
];
static VKBD_MGR_REQS: [WlMessage; 1] = [wl_msg(
    c"create_virtual_keyboard",
    c"on",
    VKBD_MGR_TYPES.as_ptr(),
)];
pub static ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwp_virtual_keyboard_manager_v1".as_ptr(),
    version: 1,
    method_count: 1,
    methods: VKBD_MGR_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

// --- wlr-layer-shell-unstable-v1 ---

static LAYER_SURF_REQS: [WlMessage; 8] = [
    null_msg(c"set_size", c"uu"),
    null_msg(c"set_anchor", c"u"),
    null_msg(c"set_exclusive_zone", c"i"),
    null_msg(c"set_margin", c"iiii"),
    null_msg(c"set_keyboard_interactivity", c"u"),
    null_msg(c"get_popup", c"o"),
    null_msg(c"ack_configure", c"u"),
    null_msg(c"destroy", c""),
];
static LAYER_SURF_EVS: [WlMessage; 2] = [null_msg(c"configure", c"uuu"), null_msg(c"closed", c"")];
pub static ZWLR_LAYER_SURFACE_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwlr_layer_surface_v1".as_ptr(),
    version: 4,
    method_count: 8,
    methods: LAYER_SURF_REQS.as_ptr(),
    event_count: 2,
    events: LAYER_SURF_EVS.as_ptr(),
};

static LAYER_SHELL_GET_TYPES: [SyncPtr<WlInterface>; 5] = [
    SyncPtr(&ZWLR_LAYER_SURFACE_V1_INTERFACE),
    SyncPtr(unsafe { &wl_surface_interface }),
    SyncPtr(unsafe { &wl_output_interface }),
    SyncPtr(ptr::null()),
    SyncPtr(ptr::null()),
];
static LAYER_SHELL_REQS: [WlMessage; 2] = [
    wl_msg(
        c"get_layer_surface",
        c"no?ous",
        LAYER_SHELL_GET_TYPES.as_ptr(),
    ),
    null_msg(c"destroy", c"3"),
];
pub static ZWLR_LAYER_SHELL_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zwlr_layer_shell_v1".as_ptr(),
    version: 4,
    method_count: 2,
    methods: LAYER_SHELL_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

// --- xdg-output-unstable-v1 ---

static XDG_OUTPUT_V1_REQS: [WlMessage; 1] = [null_msg(c"destroy", c"")];
static XDG_OUTPUT_V1_EVS: [WlMessage; 5] = [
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
    methods: XDG_OUTPUT_V1_REQS.as_ptr(),
    event_count: 5,
    events: XDG_OUTPUT_V1_EVS.as_ptr(),
};

static XDG_OUTPUT_MGR_GET_TYPES: [SyncPtr<WlInterface>; 2] = [
    SyncPtr(&ZXDG_OUTPUT_V1_INTERFACE),
    SyncPtr(unsafe { &wl_output_interface }),
];
static XDG_OUTPUT_MGR_REQS: [WlMessage; 2] = [
    null_msg(c"destroy", c""),
    wl_msg(c"get_xdg_output", c"no", XDG_OUTPUT_MGR_GET_TYPES.as_ptr()),
];
pub static ZXDG_OUTPUT_MANAGER_V1_INTERFACE: WlInterface = WlInterface {
    name: c"zxdg_output_manager_v1".as_ptr(),
    version: 3,
    method_count: 2,
    methods: XDG_OUTPUT_MGR_REQS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};
