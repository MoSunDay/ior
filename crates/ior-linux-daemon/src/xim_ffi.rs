//! Dynamic `dlopen("libxcb-imdkit.so.1")` + `libxcb-keysyms.so.1` + XCB
//! coordinate translation bindings for pure-Rust X11/XWayland XIM server
//! (zero fcitx5 dependency, zero crates.io external crates).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr;
use std::sync::OnceLock;

use crate::cui_x11_ffi::{free, XcbGenericEvent, XcbRectangle, XcbVoidCookie};

const RTLD_LAZY: c_int = 1;

pub const XCB_XIM_CREATE_IC: u8 = 50;
pub const XCB_XIM_DESTROY_IC: u8 = 52;
pub const XCB_XIM_SET_IC_VALUES: u8 = 54;
pub const XCB_XIM_SET_IC_FOCUS: u8 = 58;
pub const XCB_XIM_UNSET_IC_FOCUS: u8 = 59;
pub const XCB_XIM_FORWARD_EVENT: u8 = 60;
pub const XCB_XIM_RESET_IC: u8 = 64;

pub const XCB_XIM_LOOKUP_CHARS: u32 = 2;
pub const XCB_XIM_PREEDIT_POSITION: u32 = 0x0004;
pub const XCB_XIM_PREEDIT_NOTHING: u32 = 0x0008;
pub const XCB_XIM_STATUS_NOTHING: u32 = 0x0400;
pub const XCB_XIM_SPOT_LOCATION_MASK: u32 = 1 << 2;

pub const XCB_EVENT_KEY_PRESS: u8 = 2;
pub const XCB_EVENT_KEY_RELEASE: u8 = 3;
pub const XCB_EVENT_MASK_KEY_PRESS: u32 = 1;
pub const XCB_EVENT_MASK_KEY_RELEASE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XcbImPacketHeader {
    pub major_opcode: u8,
    pub minor_opcode: u8,
    pub length: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XcbImTriggerKey {
    pub keysym: u32,
    pub modifier: u32,
    pub modifier_mask: u32,
}

#[repr(C)]
pub struct XcbImTriggerKeys {
    pub n_keys: u16,
    pub keys: *mut XcbImTriggerKey,
}

#[repr(C)]
pub struct XcbImStyles {
    pub n_styles: u32,
    pub styles: *mut u32,
}

#[repr(C)]
pub struct XcbImEncodings {
    pub n_encodings: u16,
    pub encodings: *mut *mut c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XcbPoint {
    pub x: i16,
    pub y: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct XcbImPreeditAttr {
    pub area: XcbRectangle,
    pub area_needed: XcbRectangle,
    pub spot_location: XcbPoint,
    pub colormap: u32,
    pub foreground: u32,
    pub background: u32,
    pub bg_pixmap: u32,
    pub line_spacing: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct XcbKeyEvent {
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
pub struct XcbTranslateCoordsReply {
    pub response_type: u8,
    pub same_screen: u8,
    pub sequence: u16,
    pub length: u32,
    pub child: u32,
    pub dst_x: i16,
    pub dst_y: i16,
}

pub type FnXimCallback = extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *const XcbImPacketHeader,
    *mut c_void,
    *mut c_void,
    *mut c_void,
);

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

pub struct XimApi {
    pub im_create: unsafe extern "C" fn(
        *mut c_void,
        c_int,
        u32,
        *const c_char,
        *const c_char,
        *const XcbImStyles,
        *const XcbImTriggerKeys,
        *const XcbImTriggerKeys,
        *const XcbImEncodings,
        u32,
        FnXimCallback,
        *mut c_void,
    ) -> *mut c_void,
    pub im_open_im: unsafe extern "C" fn(*mut c_void) -> u8,
    pub im_close_im: unsafe extern "C" fn(*mut c_void),
    pub im_destroy: unsafe extern "C" fn(*mut c_void),
    pub im_filter_event: unsafe extern "C" fn(*mut c_void, *mut XcbGenericEvent) -> u8,
    pub im_commit_string:
        unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *const c_char, u32, u32),
    pub im_forward_event: unsafe extern "C" fn(*mut c_void, *mut c_void, *const XcbKeyEvent),
    pub im_ic_get_client_window: unsafe extern "C" fn(*mut c_void) -> u32,
    pub im_ic_get_focus_window: unsafe extern "C" fn(*mut c_void) -> u32,
    pub im_ic_get_preedit_attr: unsafe extern "C" fn(*mut c_void) -> *const XcbImPreeditAttr,
    pub im_ic_get_preedit_attr_mask: unsafe extern "C" fn(*mut c_void) -> u32,
    pub compound_text_init: unsafe extern "C" fn(),
    pub utf8_to_compound_text:
        unsafe extern "C" fn(*const c_char, usize, *mut usize) -> *mut c_char,
    pub key_symbols_alloc: Option<unsafe extern "C" fn(*mut c_void) -> *mut c_void>,
    pub key_symbols_free: Option<unsafe extern "C" fn(*mut c_void)>,
    pub key_press_lookup_keysym:
        Option<unsafe extern "C" fn(*mut c_void, *const XcbKeyEvent, c_int) -> u32>,
    pub key_release_lookup_keysym:
        Option<unsafe extern "C" fn(*mut c_void, *const XcbKeyEvent, c_int) -> u32>,
    pub translate_coordinates:
        Option<unsafe extern "C" fn(*mut c_void, u32, u32, i16, i16) -> XcbVoidCookie>,
    pub translate_coordinates_reply: Option<
        unsafe extern "C" fn(
            *mut c_void,
            XcbVoidCookie,
            *mut *mut c_void,
        ) -> *mut XcbTranslateCoordsReply,
    >,
}

unsafe impl Send for XimApi {}
unsafe impl Sync for XimApi {}

unsafe fn load_sym<T: Copy>(h: *mut c_void, name: &CStr) -> Option<T> {
    let p = dlsym(h, name.as_ptr());
    (!p.is_null()).then(|| std::mem::transmute_copy(&p))
}

fn load_once() -> Option<XimApi> {
    unsafe {
        let h = dlopen(c"libxcb-imdkit.so.1".as_ptr(), RTLD_LAZY);
        if h.is_null() {
            return None;
        }
        let ks = dlopen(c"libxcb-keysyms.so.1".as_ptr(), RTLD_LAZY);
        let xcb = dlopen(c"libxcb.so.1".as_ptr(), RTLD_LAZY);
        let api = XimApi {
            im_create: load_sym(h, c"xcb_im_create")?,
            im_open_im: load_sym(h, c"xcb_im_open_im")?,
            im_close_im: load_sym(h, c"xcb_im_close_im")?,
            im_destroy: load_sym(h, c"xcb_im_destroy")?,
            im_filter_event: load_sym(h, c"xcb_im_filter_event")?,
            im_commit_string: load_sym(h, c"xcb_im_commit_string")?,
            im_forward_event: load_sym(h, c"xcb_im_forward_event")?,
            im_ic_get_client_window: load_sym(h, c"xcb_im_input_context_get_client_window")?,
            im_ic_get_focus_window: load_sym(h, c"xcb_im_input_context_get_focus_window")?,
            im_ic_get_preedit_attr: load_sym(h, c"xcb_im_input_context_get_preedit_attr")?,
            im_ic_get_preedit_attr_mask: load_sym(
                h,
                c"xcb_im_input_context_get_preedit_attr_mask",
            )?,
            compound_text_init: load_sym(h, c"xcb_compound_text_init")?,
            utf8_to_compound_text: load_sym(h, c"xcb_utf8_to_compound_text")?,
            key_symbols_alloc: (!ks.is_null())
                .then(|| load_sym(ks, c"xcb_key_symbols_alloc"))
                .flatten(),
            key_symbols_free: (!ks.is_null())
                .then(|| load_sym(ks, c"xcb_key_symbols_free"))
                .flatten(),
            key_press_lookup_keysym: (!ks.is_null())
                .then(|| load_sym(ks, c"xcb_key_press_lookup_keysym"))
                .flatten(),
            key_release_lookup_keysym: (!ks.is_null())
                .then(|| load_sym(ks, c"xcb_key_release_lookup_keysym"))
                .flatten(),
            translate_coordinates: (!xcb.is_null())
                .then(|| load_sym(xcb, c"xcb_translate_coordinates"))
                .flatten(),
            translate_coordinates_reply: (!xcb.is_null())
                .then(|| load_sym(xcb, c"xcb_translate_coordinates_reply"))
                .flatten(),
        };
        (api.compound_text_init)();
        Some(api)
    }
}

/// Returns cached dynamic `libxcb-imdkit.so.1` (+ keysyms) API table, or `None`.
pub fn xim_api() -> Option<&'static XimApi> {
    static API: OnceLock<Option<XimApi>> = OnceLock::new();
    API.get_or_init(load_once).as_ref()
}

/// Converts UTF-8 text to X11 Compound Text bytes for `xcb_im_commit_string`.
pub fn utf8_to_compound_text(text: &str) -> Option<Vec<u8>> {
    let api = xim_api()?;
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut out_len = 0usize;
    let ptr =
        unsafe { (api.utf8_to_compound_text)(text.as_ptr().cast(), text.len(), &mut out_len) };
    if ptr.is_null() || out_len == 0 {
        if !ptr.is_null() {
            unsafe { free(ptr.cast()) };
        }
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), out_len) }.to_vec();
    unsafe { free(ptr.cast()) };
    Some(bytes)
}

/// Translates window-relative `(x, y)` to root-window screen coordinates via XCB.
///
/// # Safety
/// `conn` must be null or a valid `xcb_connection_t*`.
pub unsafe fn translate_to_root(
    conn: *mut c_void,
    win: u32,
    root: u32,
    x: i16,
    y: i16,
) -> (i32, i32) {
    let Some(api) = xim_api() else {
        return (i32::from(x), i32::from(y));
    };
    let (Some(req), Some(rep_fn)) = (api.translate_coordinates, api.translate_coordinates_reply)
    else {
        return (i32::from(x), i32::from(y));
    };
    if conn.is_null() || win == 0 || root == 0 {
        return (i32::from(x), i32::from(y));
    }
    unsafe {
        let cookie = req(conn, win, root, x, y);
        let rep = rep_fn(conn, cookie, ptr::null_mut());
        if rep.is_null() {
            return (i32::from(x), i32::from(y));
        }
        let res = (i32::from((*rep).dst_x), i32::from((*rep).dst_y));
        free(rep.cast());
        res
    }
}
