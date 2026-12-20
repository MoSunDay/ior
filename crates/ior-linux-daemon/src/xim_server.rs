//! Pure-Rust X11/XWayland XIM Server built on dynamic `libxcb-imdkit.so.1`
//! (supports `--xim-name=fcitx` / `ior` for `XMODIFIERS=@im=...`).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Silently degrades to `None` when `DISPLAY` or `libxcb-imdkit.so.1` is absent.

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void, CString};
use std::os::fd::RawFd;
use std::ptr;

use crate::controller;
use crate::controller_types::{ControllerEffect, CursorRect, DaemonController, FrontendKind, IcId};
use crate::cui_x11_ffi::{self, free, XCB_WINDOW_CLASS_INPUT_OUTPUT};
use crate::xim_cb::{ensure_xim_ic, on_xim_callback};
use crate::xim_ffi::{
    self, XcbImEncodings, XcbImStyles, XcbImTriggerKeys, XcbKeyEvent, XCB_EVENT_MASK_KEY_PRESS,
    XCB_EVENT_MASK_KEY_RELEASE, XCB_XIM_PREEDIT_NOTHING, XCB_XIM_PREEDIT_POSITION,
    XCB_XIM_STATUS_NOTHING,
};

pub use crate::xim_cb::{apply_xim_effects, x11_state_to_ior_mods};

const SUPPORTED_STYLES: [u32; 2] = [
    XCB_XIM_PREEDIT_POSITION | XCB_XIM_STATUS_NOTHING,
    XCB_XIM_PREEDIT_NOTHING | XCB_XIM_STATUS_NOTHING,
];

/// Queued XIM callback event drained synchronously in `pump_xim_events`.
#[derive(Debug, Clone, Copy)]
pub enum XimEvent {
    CreateIc {
        ic_ptr: usize,
    },
    DestroyIc {
        ic_ptr: usize,
    },
    FocusIn {
        ic_ptr: usize,
    },
    FocusOut {
        ic_ptr: usize,
    },
    ResetIc {
        ic_ptr: usize,
    },
    SpotLocation {
        ic_ptr: usize,
        window: u32,
        x: i16,
        y: i16,
    },
    Key {
        ic_ptr: usize,
        event: XcbKeyEvent,
        sym: u32,
        is_release: bool,
    },
}

/// Owned heap-pinned XIM server state.
pub struct XimServer {
    pub conn: *mut c_void,
    pub root: u32,
    pub server_win: u32,
    pub key_syms: *mut c_void,
    pub im: *mut c_void,
    pub xim_name: String,
    pub ic_by_ptr: HashMap<usize, IcId>,
    pub ptr_by_ic: HashMap<IcId, usize>,
    pub events: VecDeque<XimEvent>,
    _styles_buf: Vec<u32>,
    _enc_cstr: CString,
    _enc_ptrs: Vec<*mut c_char>,
}

impl Drop for XimServer {
    fn drop(&mut self) {
        destroy_xim_server(self);
    }
}

/// Allocates an unbound mock `XimServer` for headless event-routing unit tests.
pub fn new_mock_xim_server(name: &str) -> Box<XimServer> {
    let enc = CString::new("COMPOUND_TEXT").expect("cstring");
    let ptrs = vec![enc.as_ptr().cast_mut()];
    Box::new(XimServer {
        conn: ptr::null_mut(),
        root: 0,
        server_win: 0,
        key_syms: ptr::null_mut(),
        im: ptr::null_mut(),
        xim_name: name.to_string(),
        ic_by_ptr: HashMap::new(),
        ptr_by_ic: HashMap::new(),
        events: VecDeque::new(),
        _styles_buf: SUPPORTED_STYLES.to_vec(),
        _enc_cstr: enc,
        _enc_ptrs: ptrs,
    })
}

/// Connects a dedicated XCB session and starts an XIM Server under `xim_name`.
/// Silently returns `None` when `DISPLAY` or `libxcb-imdkit.so.1` is absent.
pub fn init_xim_server(display: Option<&str>, xim_name: &str) -> Option<Box<XimServer>> {
    let disp = display.filter(|s| !s.is_empty())?;
    let cdisp = CString::new(disp).ok()?;
    let cname = CString::new(xim_name).ok()?;
    let xcb = cui_x11_ffi::xcb_api()?;
    let xim = xim_ffi::xim_api()?;

    unsafe {
        let mut screen_num = 0;
        let conn = (xcb.connect)(cdisp.as_ptr(), &mut screen_num);
        if conn.is_null() || (xcb.connection_has_error)(conn) != 0 {
            if !conn.is_null() {
                (xcb.disconnect)(conn);
            }
            return None;
        }
        let setup = (xcb.get_setup)(conn);
        let iter = (xcb.setup_roots_iterator)(setup);
        if iter.rem <= 0 || iter.data.is_null() {
            (xcb.disconnect)(conn);
            return None;
        }
        let screen = &*iter.data;
        let root = screen.root;
        let server_win = (xcb.generate_id)(conn);
        (xcb.create_window)(
            conn,
            screen.root_depth,
            server_win,
            root,
            0,
            0,
            1,
            1,
            0,
            XCB_WINDOW_CLASS_INPUT_OUTPUT,
            screen.root_visual,
            0,
            ptr::null(),
        );
        let key_syms = xim.key_symbols_alloc.map_or(ptr::null_mut(), |f| f(conn));

        let mut styles_buf = SUPPORTED_STYLES.to_vec();
        let enc_cstr = CString::new("COMPOUND_TEXT").ok()?;
        let mut enc_ptrs = vec![enc_cstr.as_ptr().cast_mut()];

        let styles = XcbImStyles {
            n_styles: styles_buf.len() as u32,
            styles: styles_buf.as_mut_ptr(),
        };
        let encodings = XcbImEncodings {
            n_encodings: enc_ptrs.len() as u16,
            encodings: enc_ptrs.as_mut_ptr(),
        };
        let empty_keys = XcbImTriggerKeys {
            n_keys: 0,
            keys: ptr::null_mut(),
        };

        let mut boxed = Box::new(XimServer {
            conn,
            root,
            server_win,
            key_syms,
            im: ptr::null_mut(),
            xim_name: xim_name.to_string(),
            ic_by_ptr: HashMap::new(),
            ptr_by_ic: HashMap::new(),
            events: VecDeque::new(),
            _styles_buf: styles_buf,
            _enc_cstr: enc_cstr,
            _enc_ptrs: enc_ptrs,
        });

        let user_data = (&mut *boxed as *mut XimServer).cast::<c_void>();
        let im = (xim.im_create)(
            conn,
            screen_num,
            server_win,
            cname.as_ptr(),
            c"C,en_US,zh_CN".as_ptr(),
            &styles,
            &empty_keys,
            &empty_keys,
            &encodings,
            XCB_EVENT_MASK_KEY_PRESS | XCB_EVENT_MASK_KEY_RELEASE,
            on_xim_callback,
            user_data,
        );
        if im.is_null() {
            destroy_xim_server(&mut boxed);
            return None;
        }
        boxed.im = im;
        if (xim.im_open_im)(im) == 0 {
            destroy_xim_server(&mut boxed);
            return None;
        }
        (xcb.flush)(conn);
        Some(boxed)
    }
}

/// Returns the XIM XCB file descriptor for `sys_loop` epoll registration.
pub fn xim_fd(st: &XimServer) -> Option<RawFd> {
    let xcb = cui_x11_ffi::xcb_api()?;
    if st.conn.is_null() {
        return None;
    }
    let fd = unsafe { (xcb.get_file_descriptor)(st.conn) };
    (fd >= 0).then_some(fd)
}

/// Polls all queued XCB events through `xcb_im_filter_event` non-blockingly.
pub fn dispatch_xim(st: &mut XimServer) -> bool {
    let (Some(xcb), Some(xim)) = (cui_x11_ffi::xcb_api(), xim_ffi::xim_api()) else {
        return false;
    };
    if st.conn.is_null() || st.im.is_null() || unsafe { (xcb.connection_has_error)(st.conn) != 0 } {
        return false;
    }
    unsafe {
        loop {
            let ev = (xcb.poll_for_event)(st.conn);
            if ev.is_null() {
                break;
            }
            let _ = (xim.im_filter_event)(st.im, ev);
            free(ev.cast());
        }
        (xcb.flush)(st.conn);
        (xcb.connection_has_error)(st.conn) == 0
    }
}

/// Drains queued [`XimEvent`]s into `ctrl`, executes XIM commits/forwards, and
/// returns remaining outer effects (CUI, timers, tray, settings).
pub fn pump_xim_events(st: &mut XimServer, ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    let mut outer = Vec::new();
    let drained: Vec<XimEvent> = st.events.drain(..).collect();
    for ev in drained {
        match ev {
            XimEvent::CreateIc { ic_ptr } => {
                let ic = controller::register_ic(ctrl, FrontendKind::Xim, true, "xim");
                st.ic_by_ptr.insert(ic_ptr, ic);
                st.ptr_by_ic.insert(ic, ic_ptr);
            }
            XimEvent::DestroyIc { ic_ptr } => {
                if let Some(ic) = st.ic_by_ptr.remove(&ic_ptr) {
                    st.ptr_by_ic.remove(&ic);
                    let effs = controller::destroy_ic(ctrl, ic);
                    outer.extend(apply_xim_effects(st, effs));
                }
            }
            XimEvent::FocusIn { ic_ptr } => {
                let ic = ensure_xim_ic(st, ctrl, ic_ptr);
                let effs = controller::focus_in(ctrl, ic);
                outer.extend(apply_xim_effects(st, effs));
            }
            XimEvent::FocusOut { ic_ptr } => {
                if let Some(&ic) = st.ic_by_ptr.get(&ic_ptr) {
                    let effs = controller::focus_out(ctrl, ic);
                    outer.extend(apply_xim_effects(st, effs));
                }
            }
            XimEvent::ResetIc { ic_ptr } => {
                if let Some(&ic) = st.ic_by_ptr.get(&ic_ptr) {
                    let effs = controller::reset_ic(ctrl, ic);
                    outer.extend(apply_xim_effects(st, effs));
                }
            }
            XimEvent::SpotLocation {
                ic_ptr,
                window,
                x,
                y,
            } => {
                let ic = ensure_xim_ic(st, ctrl, ic_ptr);
                let (rx, ry) =
                    unsafe { xim_ffi::translate_to_root(st.conn, window, st.root, x, y) };
                let effs = controller::set_cursor_rect(
                    ctrl,
                    ic,
                    CursorRect {
                        x: rx,
                        y: ry,
                        width: 2,
                        height: 20,
                        scale_factor: 1.0,
                    },
                );
                outer.extend(apply_xim_effects(st, effs));
            }
            XimEvent::Key {
                ic_ptr,
                event,
                sym,
                is_release,
            } => {
                let ic = ensure_xim_ic(st, ctrl, ic_ptr);
                let mods = x11_state_to_ior_mods(event.state);
                let outcome = controller::handle_key(
                    ctrl,
                    ic,
                    sym,
                    mods,
                    u32::from(event.detail),
                    is_release,
                    false,
                );
                outer.extend(apply_xim_effects(st, outcome.effects));
                if !outcome.consumed && !st.im.is_null() && ic_ptr != 0 {
                    if let Some(xim) = xim_ffi::xim_api() {
                        unsafe {
                            (xim.im_forward_event)(st.im, ic_ptr as *mut c_void, &event);
                        }
                    }
                }
            }
        }
    }
    if !st.conn.is_null() {
        if let Some(xcb) = cui_x11_ffi::xcb_api() {
            unsafe { (xcb.flush)(st.conn) };
        }
    }
    outer
}

/// Closes the XIM server, frees keysyms/window, and disconnects XCB cleanly.
pub fn destroy_xim_server(st: &mut XimServer) {
    if !st.im.is_null() {
        if let Some(xim) = xim_ffi::xim_api() {
            unsafe {
                (xim.im_close_im)(st.im);
                (xim.im_destroy)(st.im);
            }
        }
        st.im = ptr::null_mut();
    }
    if !st.key_syms.is_null() {
        if let Some(free_ks) = xim_ffi::xim_api().and_then(|a| a.key_symbols_free) {
            unsafe { free_ks(st.key_syms) };
        }
        st.key_syms = ptr::null_mut();
    }
    if !st.conn.is_null() {
        if let Some(xcb) = cui_x11_ffi::xcb_api() {
            unsafe {
                if st.server_win != 0 {
                    (xcb.destroy_window)(st.conn, st.server_win);
                }
                (xcb.disconnect)(st.conn);
            }
        }
        st.conn = ptr::null_mut();
    }
    st.server_win = 0;
    st.ic_by_ptr.clear();
    st.ptr_by_ic.clear();
}
