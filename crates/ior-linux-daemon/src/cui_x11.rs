//! Pure-Rust X11/XWayland ARGB32 override-redirect transparent CUI popup
//! with XWayland HiDPI `Xft.dpi` parity (commit `4a94a6d` algorithm).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Silently degrades to `None` on pure Wayland sessions without `DISPLAY`.

use std::collections::VecDeque;
use std::ffi::{c_void, CString};
use std::os::fd::RawFd;
use std::ptr;

use crate::cui_wl::{CuiFrame, CuiPlacement, CuiPointerEvent};
use crate::cui_wl_ops::copy_pixel_source_to_bgra;
use crate::cui_x11_ffi::{
    self, free, XcbMotionEvent, XCB_CFG_H, XCB_CFG_STACK_MODE, XCB_CFG_W, XCB_CFG_X, XCB_CFG_Y,
    XCB_COLORMAP_ALLOC_NONE, XCB_CW_BACK_PIXEL, XCB_CW_BORDER_PIXEL, XCB_CW_COLORMAP,
    XCB_CW_EVENT_MASK, XCB_CW_OVERRIDE_REDIRECT, XCB_EVT_BUTTON_PRESS, XCB_EVT_EXPOSE,
    XCB_EVT_LEAVE_NOTIFY, XCB_EVT_MOTION_NOTIFY, XCB_EV_BUTTON_PRESS, XCB_EV_EXPOSURE,
    XCB_EV_LEAVE_WINDOW, XCB_EV_POINTER_MOTION, XCB_STACK_ABOVE, XCB_WINDOW_CLASS_INPUT_OUTPUT,
};
use crate::cui_x11_ops::{
    apply_input_shape, apply_no_focus_hints, pick_visual32, probe_root_xft_dpi_scale, upload_strips,
};

pub use crate::cui_x11_ops::{compute_x11_pixel_scale, parse_xft_dpi_scale, X11ScaleInput};

/// Owned X11/XWayland ARGB32 transparent override-redirect CUI window state.
pub struct CuiX11State {
    pub conn: *mut c_void,
    pub root: u32,
    pub screen_w: i32,
    pub screen_h: i32,
    pub dpi_scale: f64,
    pub visual_id: u32,
    pub depth: u8,
    pub colormap: u32,
    pub window: u32,
    pub gc: u32,
    pub mapped: bool,
    pub width: u32,
    pub height: u32,
    pub logical_w: u32,
    pub logical_h: u32,
    pub pos_x: i32,
    pub pos_y: i32,
    pub last_frame: Vec<u8>,
    pub pointer_events: VecDeque<CuiPointerEvent>,
}

impl Drop for CuiX11State {
    fn drop(&mut self) {
        destroy_cui_x11(self);
    }
}

/// Connects to `DISPLAY` from the environment; returns `None` silently if absent.
pub fn init_cui_x11() -> Option<CuiX11State> {
    let disp = std::env::var("DISPLAY").ok()?;
    init_cui_x11_for_display(Some(disp.as_str()))
}

/// Connects to an explicit X11 display name (or `None` -> immediate `None`).
pub fn init_cui_x11_for_display(display: Option<&str>) -> Option<CuiX11State> {
    let disp = display.filter(|s| !s.is_empty())?;
    let cdisp = CString::new(disp).ok()?;
    let api = cui_x11_ffi::xcb_api()?;
    unsafe {
        let mut screen_num = 0;
        let conn = (api.connect)(cdisp.as_ptr(), &mut screen_num);
        if conn.is_null() || (api.connection_has_error)(conn) != 0 {
            if !conn.is_null() {
                (api.disconnect)(conn);
            }
            return None;
        }
        let setup = (api.get_setup)(conn);
        let iter = (api.setup_roots_iterator)(setup);
        if iter.rem <= 0 || iter.data.is_null() {
            (api.disconnect)(conn);
            return None;
        }
        let screen = &*iter.data;
        let Some((visual_id, depth)) = pick_visual32(api, screen) else {
            (api.disconnect)(conn);
            return None;
        };
        let dpi_scale = probe_root_xft_dpi_scale(api, conn, screen.root);
        let colormap = (api.generate_id)(conn);
        (api.create_colormap)(
            conn,
            XCB_COLORMAP_ALLOC_NONE,
            colormap,
            screen.root,
            visual_id,
        );
        let window = (api.generate_id)(conn);
        let mask = XCB_CW_BACK_PIXEL
            | XCB_CW_BORDER_PIXEL
            | XCB_CW_OVERRIDE_REDIRECT
            | XCB_CW_EVENT_MASK
            | XCB_CW_COLORMAP;
        let vals: [u32; 5] = [
            0,
            0,
            1,
            XCB_EV_BUTTON_PRESS | XCB_EV_LEAVE_WINDOW | XCB_EV_POINTER_MOTION | XCB_EV_EXPOSURE,
            colormap,
        ];
        (api.create_window)(
            conn,
            depth,
            window,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            XCB_WINDOW_CLASS_INPUT_OUTPUT,
            visual_id,
            mask,
            vals.as_ptr().cast::<c_void>(),
        );
        apply_no_focus_hints(api, conn, window);
        let gc = (api.generate_id)(conn);
        (api.create_gc)(conn, gc, window, 0, ptr::null());
        (api.flush)(conn);
        Some(CuiX11State {
            conn,
            root: screen.root,
            screen_w: i32::from(screen.width_in_pixels),
            screen_h: i32::from(screen.height_in_pixels),
            dpi_scale,
            visual_id,
            depth,
            colormap,
            window,
            gc,
            mapped: false,
            width: 0,
            height: 0,
            logical_w: 0,
            logical_h: 0,
            pos_x: 0,
            pos_y: 0,
            last_frame: Vec::new(),
            pointer_events: VecDeque::new(),
        })
    }
}

/// Refreshes `st.dpi_scale` from root `RESOURCE_MANAGER` (`Xft.dpi`) if it was
/// not yet populated at X11 connection time (e.g. `xrdb -merge` ran after boot).
pub fn refresh_xft_dpi_if_unset(st: &mut CuiX11State) {
    if st.mapped || st.dpi_scale > 0.5 || st.conn.is_null() {
        return;
    }
    let Some(api) = cui_x11_ffi::xcb_api() else {
        return;
    };
    if unsafe { (api.connection_has_error)(st.conn) != 0 } {
        return;
    }
    st.dpi_scale = unsafe { probe_root_xft_dpi_scale(api, st.conn, st.root) };
}

/// Returns the XCB connection file descriptor for `sys_loop` epoll registration.
pub fn cui_x11_fd(st: &CuiX11State) -> Option<RawFd> {
    let api = cui_x11_ffi::xcb_api()?;
    if st.conn.is_null() {
        return None;
    }
    let fd = unsafe { (api.get_file_descriptor)(st.conn) };
    (fd >= 0).then_some(fd)
}

/// Converts X11 physical event coordinates to logical CUI card coordinates.
pub fn scale_x11_point(
    event_x: i16,
    event_y: i16,
    phys_w: u32,
    phys_h: u32,
    logical_w: u32,
    logical_h: u32,
) -> (f32, f32) {
    let sx = if phys_w > 0 && logical_w > 0 {
        logical_w as f32 / phys_w as f32
    } else {
        1.0
    };
    let sy = if phys_h > 0 && logical_h > 0 {
        logical_h as f32 / phys_h as f32
    } else {
        1.0
    };
    (f32::from(event_x) * sx, f32::from(event_y) * sy)
}

/// Drains queued pointer hover/leave/click events from `dispatch_cui_x11`.
pub fn drain_pointer_events(st: &mut CuiX11State) -> Vec<CuiPointerEvent> {
    st.pointer_events.drain(..).collect()
}

/// Polls pending XCB events non-blockingly and handles Expose repaints.
pub fn dispatch_cui_x11(st: &mut CuiX11State) -> bool {
    let Some(api) = cui_x11_ffi::xcb_api() else {
        return false;
    };
    if st.conn.is_null() || unsafe { (api.connection_has_error)(st.conn) != 0 } {
        return false;
    }
    let mut need_expose = false;
    unsafe {
        loop {
            let ev = (api.poll_for_event)(st.conn);
            if ev.is_null() {
                break;
            }
            match (*ev).response_type & 0x7F {
                XCB_EVT_MOTION_NOTIFY => {
                    let m = &*ev.cast::<XcbMotionEvent>();
                    let (x, y) = scale_x11_point(
                        m.event_x,
                        m.event_y,
                        st.width,
                        st.height,
                        st.logical_w,
                        st.logical_h,
                    );
                    st.pointer_events.push_back(CuiPointerEvent::Move { x, y });
                }
                XCB_EVT_BUTTON_PRESS => {
                    let m = &*ev.cast::<XcbMotionEvent>();
                    if m.detail == 1 {
                        let (x, y) = scale_x11_point(
                            m.event_x,
                            m.event_y,
                            st.width,
                            st.height,
                            st.logical_w,
                            st.logical_h,
                        );
                        st.pointer_events.push_back(CuiPointerEvent::Click { x, y });
                    }
                }
                XCB_EVT_LEAVE_NOTIFY => st.pointer_events.push_back(CuiPointerEvent::Leave),
                XCB_EVT_EXPOSE => need_expose = true,
                _ => {}
            }
            free(ev.cast::<c_void>());
        }
    }
    let need_bytes = (st.width as usize)
        .saturating_mul(st.height as usize)
        .saturating_mul(4);
    if need_expose
        && st.mapped
        && st.width > 0
        && st.height > 0
        && st.last_frame.len() == need_bytes
    {
        upload_strips(api, st, &st.last_frame, st.width, st.height);
    }
    unsafe { (api.connection_has_error)(st.conn) == 0 }
}

/// Presents `frame` at `placement` on the ARGB32 override-redirect X11 popup.
pub fn present_cui_x11(st: &mut CuiX11State, frame: CuiFrame<'_>, placement: CuiPlacement) -> bool {
    let Some(api) = cui_x11_ffi::xcb_api() else {
        return false;
    };
    if st.conn.is_null() || frame.width_px == 0 || frame.height_px == 0 {
        return false;
    }
    if !copy_pixel_source_to_bgra(
        frame.pixels,
        frame.width_px,
        frame.height_px,
        &mut st.last_frame,
    ) {
        return false;
    }
    let w = frame.width_px as i32;
    let h = frame.height_px as i32;
    let x = if placement.bottom_center {
        ((st.screen_w - w) / 2).max(0)
    } else {
        placement.x.clamp(0, (st.screen_w - w).max(0))
    };
    let y = if placement.bottom_center {
        (st.screen_h - h - placement.bottom_margin.max(0)).max(0)
    } else {
        placement.y.clamp(0, (st.screen_h - h).max(0))
    };
    unsafe {
        if !st.mapped
            || st.width != frame.width_px
            || st.height != frame.height_px
            || st.pos_x != x
            || st.pos_y != y
        {
            let cfg: [u32; 5] = [
                x as u32,
                y as u32,
                frame.width_px,
                frame.height_px,
                XCB_STACK_ABOVE,
            ];
            (api.configure_window)(
                st.conn,
                st.window,
                XCB_CFG_X | XCB_CFG_Y | XCB_CFG_W | XCB_CFG_H | XCB_CFG_STACK_MODE,
                cfg.as_ptr().cast::<c_void>(),
            );
            st.width = frame.width_px;
            st.height = frame.height_px;
            st.pos_x = x;
            st.pos_y = y;
        }
        st.logical_w = if frame.logical_w > 0 {
            frame.logical_w
        } else {
            frame.width_px
        };
        st.logical_h = if frame.logical_h > 0 {
            frame.logical_h
        } else {
            frame.height_px
        };
        apply_input_shape(api, st, placement);
        if !st.mapped {
            (api.map_window)(st.conn, st.window);
            st.mapped = true;
        }
    }
    upload_strips(api, st, &st.last_frame, frame.width_px, frame.height_px);
    true
}

/// Unmaps the X11 overlay window and releases its cached `last_frame` heap buffer.
pub fn hide_cui_x11(st: &mut CuiX11State) {
    if st.mapped && !st.conn.is_null() {
        if let Some(api) = cui_x11_ffi::xcb_api() {
            unsafe {
                (api.unmap_window)(st.conn, st.window);
                (api.flush)(st.conn);
            }
        }
    }
    st.mapped = false;
    st.last_frame.clear();
    st.last_frame.shrink_to_fit();
}

/// Frees X11 resources and disconnects the XCB connection cleanly.
pub fn destroy_cui_x11(st: &mut CuiX11State) {
    hide_cui_x11(st);
    if !st.conn.is_null() {
        if let Some(api) = cui_x11_ffi::xcb_api() {
            unsafe {
                if st.gc != 0 {
                    (api.free_gc)(st.conn, st.gc);
                }
                if st.window != 0 {
                    (api.destroy_window)(st.conn, st.window);
                }
                if st.colormap != 0 {
                    (api.free_colormap)(st.conn, st.colormap);
                }
                (api.disconnect)(st.conn);
            }
        }
        st.conn = ptr::null_mut();
    }
    st.gc = 0;
    st.window = 0;
    st.colormap = 0;
}
