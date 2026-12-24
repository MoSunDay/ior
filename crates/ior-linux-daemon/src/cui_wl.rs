//! Pure-Rust tri-mode Wayland CUI overlay presenter:
//! - `zwp_input_panel_v1` (Wayfire / Weston / KWin native caret follower)
//! - `zwp_input_popup_surface_v2` (Sway / Hyprland / wlroots v2 caret follower)
//! - 100% async non-blocking `zwlr_layer_shell_v1` (voice orb / OpenCoder / fallback)
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Strictly zero `wl_display_roundtrip`; destroys `popup_v2` on hide to prevent
//! wlroots 0.20 ghosts; destroys `panel_v1`'s `wl_surface` BEFORE its role proxy.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;

use crate::cui_wl_cb::{sync_seat_pointer_caps, POPUP_V2_LISTENER};
use crate::cui_wl_ops::{
    apply_input_region, apply_layer_placement, commit_pixels_to_surface, copy_pixel_source_to_bgra,
    create_wl_surface, destroy_layer_objects, destroy_panel_v1_objects, destroy_popup_objects,
    destroy_wl_surface, ensure_layer_surface_async, release_pointer_proxy, unmap_surface,
    valid_frame_args,
};
use crate::cui_wl_shm::{self, ShmDoubleBuffer};
use crate::wl_im_proto::{
    PopupV2Listener, ZWP_INPUT_PANEL_SURFACE_V1_INTERFACE, ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE,
};
use crate::wl_proto::{
    wl_display_flush, wl_proxy_add_listener, wl_proxy_get_version, wl_proxy_marshal_flags,
    WlDisplay, WlProxy,
};
use crate::wl_session::WlGlobals;

/// Pixel source for a CUI frame: either tightly-packed premultiplied BGRA bytes
/// or a zero-copy borrow of `ior_cui::canvas::Canvas::pixels` (`u32` `0xAARRGGBB`).
#[derive(Debug, Clone, Copy)]
pub enum CuiPixelSource<'a> {
    BgraBytes(&'a [u8]),
    CanvasU32 {
        pixels: &'a [u32],
        width: u32,
        height: u32,
    },
}

/// Borrowed premultiplied ARGB8888/BGRA CUI frame ready to present.
#[derive(Debug, Clone, Copy)]
pub struct CuiFrame<'a> {
    pub pixels: CuiPixelSource<'a>,
    pub width_px: u32,
    pub height_px: u32,
    pub logical_w: u32,
    pub logical_h: u32,
    /// Optional physical pixel damage rects (`[x, y, w, h]`); empty = full surface.
    pub dirty_rects: &'a [[u32; 4]],
}

/// Surface anchoring & interactive hit-test region (logical coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CuiPlacement {
    pub bottom_center: bool,
    pub x: i32,
    pub y: i32,
    pub bottom_margin: i32,
    pub click_through: bool,
    pub input_x: i32,
    pub input_y: i32,
    pub input_w: i32,
    pub input_h: i32,
}

/// Pointer interaction events delivered from `wl_pointer` over our CUI surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CuiPointerEvent {
    Move { x: f32, y: f32 },
    Leave,
    Click { x: f32, y: f32 },
}

/// Stashed layer-shell frame waiting for async `zwlr_layer_surface_v1::configure`.
#[derive(Default)]
pub struct PendingLayerFrame {
    pub valid: bool,
    pub pixels: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
    pub logical_w: u32,
    pub logical_h: u32,
    pub placement: CuiPlacement,
}

/// Owned tri-mode Wayland CUI overlay state (always heap-pinned in `Box`).
pub struct CuiWlState {
    pub display: *mut WlDisplay,
    pub compositor: *mut WlProxy,
    pub shm: *mut WlProxy,
    pub seat: *mut WlProxy,
    pub pointer: *mut WlProxy,
    pub input_panel_v1: *mut WlProxy,
    pub layer_shell_v1: *mut WlProxy,
    pub seat_listener_attached: bool,

    pub panel_v1_surface: *mut WlProxy,
    pub panel_v1_role: *mut WlProxy,
    pub panel_v1_visible: bool,

    pub popup_surface: *mut WlProxy,
    pub popup_role: *mut WlProxy,
    pub popup_im_proxy: *mut WlProxy,
    pub popup_visible: bool,

    pub layer_surface_wl: *mut WlProxy,
    pub layer_role: *mut WlProxy,
    pub layer_configured: bool,
    pub layer_visible: bool,
    pub last_logical_w: u32,
    pub last_logical_h: u32,
    pub last_placement: CuiPlacement,
    pub pending_layer: PendingLayerFrame,

    pub shm_buf: ShmDoubleBuffer,
    pub last_committed_surf: *mut WlProxy,
    pub last_committed_w: u32,
    pub last_committed_h: u32,
    pub pointer_inside: bool,
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub pointer_events: VecDeque<CuiPointerEvent>,
}

impl Drop for CuiWlState {
    fn drop(&mut self) {
        destroy_cui_wl(self);
    }
}

/// Allocates a heap-pinned idle `CuiWlState`.
pub fn new_cui_wl() -> Box<CuiWlState> {
    Box::new(CuiWlState {
        display: ptr::null_mut(),
        compositor: ptr::null_mut(),
        shm: ptr::null_mut(),
        seat: ptr::null_mut(),
        pointer: ptr::null_mut(),
        input_panel_v1: ptr::null_mut(),
        layer_shell_v1: ptr::null_mut(),
        seat_listener_attached: false,
        panel_v1_surface: ptr::null_mut(),
        panel_v1_role: ptr::null_mut(),
        panel_v1_visible: false,
        popup_surface: ptr::null_mut(),
        popup_role: ptr::null_mut(),
        popup_im_proxy: ptr::null_mut(),
        popup_visible: false,
        layer_surface_wl: ptr::null_mut(),
        layer_role: ptr::null_mut(),
        layer_configured: false,
        layer_visible: false,
        last_logical_w: 0,
        last_logical_h: 0,
        last_placement: CuiPlacement::default(),
        pending_layer: PendingLayerFrame::default(),
        shm_buf: cui_wl_shm::new_double_buffer(),
        last_committed_surf: ptr::null_mut(),
        last_committed_w: 0,
        last_committed_h: 0,
        pointer_inside: false,
        pointer_x: 0.0,
        pointer_y: 0.0,
        pointer_events: VecDeque::new(),
    })
}

/// Borrows Wayland globals already bound by `WlSession` and synchronizes
/// `wl_pointer` from `WlGlobals::seat_caps` captured during registry bind
/// (eliminates the race where initial `wl_seat::capabilities` arrived before
/// `bootstrap_sync_done`, and avoids adding a duplicate listener to `wl_seat`).
///
/// # Safety
/// Pointers in `display` and `g` must outlive `st` (destroy `st` before
/// disconnecting `WlSession`); `st` must remain heap-pinned in `Box`.
pub unsafe fn bind_from_session(st: &mut CuiWlState, display: *mut WlDisplay, g: &WlGlobals) {
    st.display = display;
    st.compositor = g.compositor;
    st.shm = g.shm;
    st.seat = g.seat;
    st.input_panel_v1 = g.input_panel_v1;
    st.layer_shell_v1 = g.layer_shell_v1;
    st.seat_listener_attached = !g.seat.is_null();
    sync_seat_pointer(st, g.seat_caps);
}

/// Synchronizes `st.pointer` against the latest `wl_seat::capabilities` mask.
///
/// # Safety
/// `st.seat` must be null or a valid `wl_seat` proxy; `st` must remain pinned in `Box`.
pub unsafe fn sync_seat_pointer(st: &mut CuiWlState, seat_caps: u32) {
    sync_seat_pointer_caps(st, seat_caps);
}

/// Pure HiDPI integer `wl_surface_set_buffer_scale` calculation.
/// Returns `(buf_scale, logical_surface_w, logical_surface_h)`.
pub fn compute_surface_scale(
    width_px: u32,
    height_px: u32,
    logical_w: u32,
    _logical_h: u32,
) -> (i32, u32, u32) {
    let denom = logical_w.max(1);
    let raw = ((width_px + denom / 2) / denom).clamp(1, 3) as i32;
    let s = raw as u32;
    if !width_px.is_multiple_of(s) || !height_px.is_multiple_of(s) {
        (1, width_px, height_px)
    } else {
        (raw, width_px / s, height_px / s)
    }
}

/// Drains pointer hover/leave/click events queued by `wl_pointer` callbacks.
pub fn drain_pointer_events(st: &mut CuiWlState) -> Vec<CuiPointerEvent> {
    st.pointer_events.drain(..).collect()
}

/// Presents `frame` on `zwp_input_panel_v1` (Wayfire caret-following overlay).
pub fn present_panel_v1(st: &mut CuiWlState, frame: CuiFrame<'_>, placement: CuiPlacement) -> bool {
    if !valid_frame_args(st, frame) || st.input_panel_v1.is_null() {
        return false;
    }
    destroy_layer_objects(st);
    destroy_popup_objects(st);
    if st.panel_v1_surface.is_null() || st.panel_v1_role.is_null() {
        destroy_panel_v1_objects(st);
        let surf = create_wl_surface(st.compositor);
        if surf.is_null() {
            return false;
        }
        let role = unsafe {
            wl_proxy_marshal_flags(
                st.input_panel_v1,
                0,
                &ZWP_INPUT_PANEL_SURFACE_V1_INTERFACE,
                wl_proxy_get_version(st.input_panel_v1),
                0,
                ptr::null::<c_void>(),
                surf,
            )
        };
        if role.is_null() {
            destroy_wl_surface(surf);
            return false;
        }
        unsafe {
            wl_proxy_marshal_flags(role, 1, ptr::null(), wl_proxy_get_version(role), 0);
        }
        st.panel_v1_surface = surf;
        st.panel_v1_role = role;
    }
    let (scale, _, _) = compute_surface_scale(
        frame.width_px,
        frame.height_px,
        frame.logical_w,
        frame.logical_h,
    );
    apply_input_region(st.compositor, st.panel_v1_surface, placement);
    if !commit_pixels_to_surface(
        st,
        st.panel_v1_surface,
        frame.pixels,
        frame.width_px,
        frame.height_px,
        scale,
        frame.dirty_rects,
    ) {
        return false;
    }
    st.panel_v1_visible = true;
    true
}

/// Presents `frame` on `zwp_input_popup_surface_v2` (Sway / Hyprland / wlroots v2).
///
/// # Safety
/// `im_v2_proxy` must be null or a valid `zwp_input_method_v2` proxy on `st.display`.
pub unsafe fn present_popup_v2(
    st: &mut CuiWlState,
    im_v2_proxy: *mut WlProxy,
    frame: CuiFrame<'_>,
    placement: CuiPlacement,
) -> bool {
    if !valid_frame_args(st, frame) || im_v2_proxy.is_null() {
        return false;
    }
    if st.panel_v1_visible && !st.panel_v1_surface.is_null() {
        st.panel_v1_visible = false;
        unmap_surface(st.display, st.panel_v1_surface);
    }
    destroy_layer_objects(st);
    if st.popup_surface.is_null() || st.popup_role.is_null() || st.popup_im_proxy != im_v2_proxy {
        destroy_popup_objects(st);
        let surf = create_wl_surface(st.compositor);
        if surf.is_null() {
            return false;
        }
        let role = wl_proxy_marshal_flags(
            im_v2_proxy,
            4,
            &ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE,
            wl_proxy_get_version(im_v2_proxy),
            0,
            ptr::null::<c_void>(),
            surf,
        );
        if role.is_null() {
            destroy_wl_surface(surf);
            return false;
        }
        let data = (st as *mut CuiWlState).cast::<c_void>();
        let l = (&POPUP_V2_LISTENER as *const PopupV2Listener).cast::<*const c_void>();
        wl_proxy_add_listener(role, l, data);
        st.popup_surface = surf;
        st.popup_role = role;
        st.popup_im_proxy = im_v2_proxy;
    }
    let (scale, _, _) = compute_surface_scale(
        frame.width_px,
        frame.height_px,
        frame.logical_w,
        frame.logical_h,
    );
    apply_input_region(st.compositor, st.popup_surface, placement);
    if !commit_pixels_to_surface(
        st,
        st.popup_surface,
        frame.pixels,
        frame.width_px,
        frame.height_px,
        scale,
        frame.dirty_rects,
    ) {
        return false;
    }
    st.popup_visible = true;
    true
}

/// Presents `frame` on `zwlr_layer_shell_v1` (100% async — stashes until `configure`).
pub fn present_layer_shell(
    st: &mut CuiWlState,
    frame: CuiFrame<'_>,
    placement: CuiPlacement,
) -> bool {
    if !valid_frame_args(st, frame) || st.layer_shell_v1.is_null() {
        return false;
    }
    if st.panel_v1_visible && !st.panel_v1_surface.is_null() {
        st.panel_v1_visible = false;
        unmap_surface(st.display, st.panel_v1_surface);
    }
    destroy_popup_objects(st);
    let (scale, surf_w, surf_h) = compute_surface_scale(
        frame.width_px,
        frame.height_px,
        frame.logical_w,
        frame.logical_h,
    );
    if !ensure_layer_surface_async(st, surf_w, surf_h, placement) {
        return false;
    }
    if !st.layer_configured {
        let mut stash = Vec::new();
        if !copy_pixel_source_to_bgra(frame.pixels, frame.width_px, frame.height_px, &mut stash) {
            return false;
        }
        st.pending_layer = PendingLayerFrame {
            valid: true,
            pixels: stash,
            width_px: frame.width_px,
            height_px: frame.height_px,
            logical_w: frame.logical_w,
            logical_h: frame.logical_h,
            placement,
        };
        st.layer_visible = true;
        return true;
    }
    st.pending_layer.valid = false;
    apply_layer_placement(st, surf_w, surf_h, placement);
    if !commit_pixels_to_surface(
        st,
        st.layer_surface_wl,
        frame.pixels,
        frame.width_px,
        frame.height_px,
        scale,
        frame.dirty_rects,
    ) {
        return false;
    }
    st.layer_visible = true;
    true
}

/// Hides all active Wayland overlay modes cleanly (zero wlroots 0.20 ghosts).
pub fn hide_cui_wl(st: &mut CuiWlState) {
    if st.panel_v1_visible && !st.panel_v1_surface.is_null() {
        st.panel_v1_visible = false;
        unmap_surface(st.display, st.panel_v1_surface);
    }
    st.last_committed_surf = ptr::null_mut();
    st.last_committed_w = 0;
    st.last_committed_h = 0;
    destroy_popup_objects(st);
    destroy_layer_objects(st);
    if !st.display.is_null() {
        unsafe {
            let _ = wl_display_flush(st.display);
        }
    }
}

/// Destroys all owned overlay surfaces, roles, pointer, and SHM slots safely.
pub fn destroy_cui_wl(st: &mut CuiWlState) {
    destroy_panel_v1_objects(st);
    destroy_popup_objects(st);
    destroy_layer_objects(st);
    cui_wl_shm::destroy_double_buffer(&mut st.shm_buf);
    release_pointer_proxy(&mut st.pointer);
    st.pointer_inside = false;
    st.seat_listener_attached = false;
    st.display = ptr::null_mut();
}
