//! Dynamic `dlopen("libxcb.so.1")` + optional `dlopen("libxcb-shape.so.0")`
//! minimal wire ABI bindings for pure-Rust X11/XWayland ARGB32 CUI overlays
//! (zero crates.io external dependencies).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 1;

pub const XCB_PROP_MODE_REPLACE: u8 = 0;
pub const XCB_ATOM_ATOM: u32 = 4;
pub const XCB_ATOM_RESOURCE_MANAGER: u32 = 23;
pub const XCB_ATOM_STRING: u32 = 31;
pub const XCB_ATOM_WM_HINTS: u32 = 35;

pub const XCB_WINDOW_CLASS_INPUT_OUTPUT: u16 = 1;
pub const XCB_VISUAL_TRUE_COLOR: u8 = 4;
pub const XCB_COLORMAP_ALLOC_NONE: u8 = 0;
pub const XCB_IMAGE_FORMAT_Z_PIXMAP: u8 = 2;

pub const XCB_CW_BACK_PIXEL: u32 = 2;
pub const XCB_CW_BORDER_PIXEL: u32 = 8;
pub const XCB_CW_OVERRIDE_REDIRECT: u32 = 512;
pub const XCB_CW_EVENT_MASK: u32 = 2048;
pub const XCB_CW_COLORMAP: u32 = 8192;

pub const XCB_EV_BUTTON_PRESS: u32 = 4;
pub const XCB_EV_LEAVE_WINDOW: u32 = 32;
pub const XCB_EV_POINTER_MOTION: u32 = 64;
pub const XCB_EV_EXPOSURE: u32 = 32768;

pub const XCB_CFG_X: u16 = 1;
pub const XCB_CFG_Y: u16 = 2;
pub const XCB_CFG_W: u16 = 4;
pub const XCB_CFG_H: u16 = 8;
pub const XCB_CFG_STACK_MODE: u16 = 64;
pub const XCB_STACK_ABOVE: u32 = 0;

pub const XCB_EVT_BUTTON_PRESS: u8 = 4;
pub const XCB_EVT_MOTION_NOTIFY: u8 = 6;
pub const XCB_EVT_LEAVE_NOTIFY: u8 = 8;
pub const XCB_EVT_EXPOSE: u8 = 12;

pub const XCB_SHAPE_SO_SET: u8 = 0;
pub const XCB_SHAPE_SK_INPUT: u8 = 2;
pub const XCB_CLIP_ORDERING_UNSORTED: u8 = 0;

#[repr(C)]
pub struct XcbGenericEvent {
    pub response_type: u8,
    pub pad0: u8,
    pub sequence: u16,
    pub pad: [u32; 7],
    pub full_sequence: u32,
}

#[repr(C)]
pub struct XcbMotionEvent {
    pub response_type: u8,
    pub detail: u8,
    pub sequence: u16,
    pub time: u32,
    pub root: u32,
    pub event: u32,
    pub child: u32,
    pub root_x: i16,
    pub root_y: i16,
    pub event_x: i16,
    pub event_y: i16,
    pub state: u16,
    pub same_screen: u8,
    pub pad0: u8,
}

#[repr(C)]
pub struct XcbVisualType {
    pub visual_id: u32,
    pub visual_class: u8,
    pub bits_per_rgb_value: u8,
    pub colormap_entries: u16,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    pub pad0: [u8; 4],
}

#[repr(C)]
pub struct XcbVisualIter {
    pub data: *mut XcbVisualType,
    pub rem: c_int,
    pub index: c_int,
}

#[repr(C)]
pub struct XcbDepth {
    pub depth: u8,
    pub pad0: u8,
    pub visuals_len: u16,
    pub pad1: [u8; 4],
}

#[repr(C)]
pub struct XcbDepthIter {
    pub data: *mut XcbDepth,
    pub rem: c_int,
    pub index: c_int,
}

#[repr(C)]
pub struct XcbScreen {
    pub root: u32,
    pub default_colormap: u32,
    pub white_pixel: u32,
    pub black_pixel: u32,
    pub current_input_masks: u32,
    pub width_in_pixels: u16,
    pub height_in_pixels: u16,
    pub width_in_millimeters: u16,
    pub height_in_millimeters: u16,
    pub min_installed_maps: u16,
    pub max_installed_maps: u16,
    pub root_visual: u32,
    pub backing_stores: u8,
    pub save_unders: u8,
    pub root_depth: u8,
    pub allowed_depths_len: u8,
}

#[repr(C)]
pub struct XcbScreenIter {
    pub data: *mut XcbScreen,
    pub rem: c_int,
    pub index: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XcbVoidCookie {
    pub sequence: c_uint,
}

#[repr(C)]
pub struct XcbInternAtomReply {
    pub response_type: u8,
    pub pad0: u8,
    pub sequence: u16,
    pub length: u32,
    pub atom: u32,
}

#[repr(C)]
pub struct XcbGetPropertyReply {
    pub response_type: u8,
    pub format: u8,
    pub sequence: u16,
    pub length: u32,
    pub type_: u32,
    pub bytes_after: u32,
    pub value_len: u32,
    pub pad0: [u8; 12],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XcbRectangle {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

extern "C" {
    pub fn free(p: *mut c_void);
}

pub type FnShapeRectangles = unsafe extern "C" fn(
    *mut c_void,
    u8,
    u8,
    u8,
    u32,
    i16,
    i16,
    u32,
    *const XcbRectangle,
) -> XcbVoidCookie;

pub struct XcbApi {
    pub connect: unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void,
    pub disconnect: unsafe extern "C" fn(*mut c_void),
    pub connection_has_error: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub get_file_descriptor: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub get_setup: unsafe extern "C" fn(*mut c_void) -> *const c_void,
    pub setup_roots_iterator: unsafe extern "C" fn(*const c_void) -> XcbScreenIter,
    pub screen_allowed_depths_iterator: unsafe extern "C" fn(*const XcbScreen) -> XcbDepthIter,
    pub depth_next: unsafe extern "C" fn(*mut XcbDepthIter),
    pub depth_visuals_iterator: unsafe extern "C" fn(*const XcbDepth) -> XcbVisualIter,
    pub visualtype_next: unsafe extern "C" fn(*mut XcbVisualIter),
    pub generate_id: unsafe extern "C" fn(*mut c_void) -> u32,
    pub create_colormap: unsafe extern "C" fn(*mut c_void, u8, u32, u32, u32) -> XcbVoidCookie,
    pub free_colormap: unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie,
    pub create_window: unsafe extern "C" fn(
        *mut c_void,
        u8,
        u32,
        u32,
        i16,
        i16,
        u16,
        u16,
        u16,
        u16,
        u32,
        u32,
        *const c_void,
    ) -> XcbVoidCookie,
    pub destroy_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie,
    pub configure_window:
        unsafe extern "C" fn(*mut c_void, u32, u16, *const c_void) -> XcbVoidCookie,
    pub map_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie,
    pub unmap_window: unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie,
    pub create_gc: unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const c_void) -> XcbVoidCookie,
    pub free_gc: unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie,
    pub put_image: unsafe extern "C" fn(
        *mut c_void,
        u8,
        u32,
        u32,
        u16,
        u16,
        i16,
        i16,
        u8,
        u8,
        u32,
        *const u8,
    ) -> XcbVoidCookie,
    pub flush: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub poll_for_event: unsafe extern "C" fn(*mut c_void) -> *mut XcbGenericEvent,
    pub intern_atom:
        Option<unsafe extern "C" fn(*mut c_void, u8, u16, *const c_char) -> XcbVoidCookie>,
    pub intern_atom_reply: Option<
        unsafe extern "C" fn(
            *mut c_void,
            XcbVoidCookie,
            *mut *mut c_void,
        ) -> *mut XcbInternAtomReply,
    >,
    pub change_property: Option<
        unsafe extern "C" fn(
            *mut c_void,
            u8,
            u32,
            u32,
            u32,
            u8,
            u32,
            *const c_void,
        ) -> XcbVoidCookie,
    >,
    pub get_property:
        Option<unsafe extern "C" fn(*mut c_void, u8, u32, u32, u32, u32, u32) -> XcbVoidCookie>,
    pub get_property_reply: Option<
        unsafe extern "C" fn(
            *mut c_void,
            XcbVoidCookie,
            *mut *mut c_void,
        ) -> *mut XcbGetPropertyReply,
    >,
    pub get_property_value: Option<unsafe extern "C" fn(*const XcbGetPropertyReply) -> *mut c_void>,
    pub get_property_value_length:
        Option<unsafe extern "C" fn(*const XcbGetPropertyReply) -> c_int>,
    pub shape_rectangles: Option<FnShapeRectangles>,
}

unsafe impl Send for XcbApi {}
unsafe impl Sync for XcbApi {}

unsafe fn load_sym<T: Copy>(h: *mut c_void, name: &CStr) -> Option<T> {
    let p = dlsym(h, name.as_ptr());
    (!p.is_null()).then(|| std::mem::transmute_copy(&p))
}

fn load_once() -> Option<XcbApi> {
    unsafe {
        let h = dlopen(c"libxcb.so.1".as_ptr(), RTLD_LAZY);
        if h.is_null() {
            return None;
        }
        let shape_h = dlopen(c"libxcb-shape.so.0".as_ptr(), RTLD_LAZY);
        let shape_rectangles = if shape_h.is_null() {
            None
        } else {
            load_sym(shape_h, c"xcb_shape_rectangles")
        };
        Some(XcbApi {
            connect: load_sym(h, c"xcb_connect")?,
            disconnect: load_sym(h, c"xcb_disconnect")?,
            connection_has_error: load_sym(h, c"xcb_connection_has_error")?,
            get_file_descriptor: load_sym(h, c"xcb_get_file_descriptor")?,
            get_setup: load_sym(h, c"xcb_get_setup")?,
            setup_roots_iterator: load_sym(h, c"xcb_setup_roots_iterator")?,
            screen_allowed_depths_iterator: load_sym(h, c"xcb_screen_allowed_depths_iterator")?,
            depth_next: load_sym(h, c"xcb_depth_next")?,
            depth_visuals_iterator: load_sym(h, c"xcb_depth_visuals_iterator")?,
            visualtype_next: load_sym(h, c"xcb_visualtype_next")?,
            generate_id: load_sym(h, c"xcb_generate_id")?,
            create_colormap: load_sym(h, c"xcb_create_colormap")?,
            free_colormap: load_sym(h, c"xcb_free_colormap")?,
            create_window: load_sym(h, c"xcb_create_window")?,
            destroy_window: load_sym(h, c"xcb_destroy_window")?,
            configure_window: load_sym(h, c"xcb_configure_window")?,
            map_window: load_sym(h, c"xcb_map_window")?,
            unmap_window: load_sym(h, c"xcb_unmap_window")?,
            create_gc: load_sym(h, c"xcb_create_gc")?,
            free_gc: load_sym(h, c"xcb_free_gc")?,
            put_image: load_sym(h, c"xcb_put_image")?,
            flush: load_sym(h, c"xcb_flush")?,
            poll_for_event: load_sym(h, c"xcb_poll_for_event")?,
            intern_atom: load_sym(h, c"xcb_intern_atom"),
            intern_atom_reply: load_sym(h, c"xcb_intern_atom_reply"),
            change_property: load_sym(h, c"xcb_change_property"),
            get_property: load_sym(h, c"xcb_get_property"),
            get_property_reply: load_sym(h, c"xcb_get_property_reply"),
            get_property_value: load_sym(h, c"xcb_get_property_value"),
            get_property_value_length: load_sym(h, c"xcb_get_property_value_length"),
            shape_rectangles,
        })
    }
}

/// Returns cached dynamic `libxcb.so.1` (+ optional `libxcb-shape.so.0`) symbols.
pub fn xcb_api() -> Option<&'static XcbApi> {
    static API: OnceLock<Option<XcbApi>> = OnceLock::new();
    API.get_or_init(load_once).as_ref()
}
