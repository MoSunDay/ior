//! Low-level Wayland surface, input-region, SHM commit, layer-shell placement,
//! and ordered teardown helpers for `cui_wl`.

use std::ffi::c_void;
use std::ptr;

use crate::cui_wl::{CuiFrame, CuiPlacement, CuiWlState};
use crate::cui_wl_cb::LAYER_LISTENER;
use crate::cui_wl_shm;
use crate::wl_im_proto::{
    LayerSurfaceListener, LAYER_ANCHOR_BOTTOM, LAYER_ANCHOR_LEFT, LAYER_ANCHOR_TOP,
    LAYER_KEYBOARD_NONE, LAYER_SHELL_OVERLAY, ZWLR_LAYER_SURFACE_V1_INTERFACE,
};
use crate::wl_proto::{
    wl_display_flush, wl_display_get_error, wl_proxy_add_listener, wl_proxy_destroy,
    wl_proxy_get_version, wl_proxy_marshal_flags, wl_region_interface, wl_surface_interface,
    WlDisplay, WlProxy, WL_MARSHAL_FLAG_DESTROY,
};

pub(crate) fn valid_frame_args(st: &CuiWlState, frame: CuiFrame<'_>) -> bool {
    if st.display.is_null()
        || st.compositor.is_null()
        || st.shm.is_null()
        || frame.width_px == 0
        || frame.height_px == 0
        || frame.logical_w == 0
        || frame.logical_h == 0
    {
        return false;
    }
    let Some(need) = (frame.width_px as usize)
        .checked_mul(frame.height_px as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return false;
    };
    frame.pixels.len() >= need && unsafe { wl_display_get_error(st.display) == 0 }
}

pub(crate) fn release_pointer_proxy(slot: &mut *mut WlProxy) {
    if !slot.is_null() {
        unsafe {
            let ver = wl_proxy_get_version(*slot);
            if ver >= 3 {
                wl_proxy_marshal_flags(*slot, 1, ptr::null(), ver, WL_MARSHAL_FLAG_DESTROY);
            } else {
                wl_proxy_destroy(*slot);
            }
        }
        *slot = ptr::null_mut();
    }
}

pub(crate) fn create_wl_surface(compositor: *mut WlProxy) -> *mut WlProxy {
    if compositor.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        wl_proxy_marshal_flags(
            compositor,
            0,
            &wl_surface_interface,
            wl_proxy_get_version(compositor),
            0,
            ptr::null::<c_void>(),
        )
    }
}

pub(crate) fn destroy_wl_surface(surf: *mut WlProxy) {
    if !surf.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                surf,
                0,
                ptr::null(),
                wl_proxy_get_version(surf),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
    }
}

pub(crate) fn unmap_surface(display: *mut WlDisplay, surf: *mut WlProxy) {
    if display.is_null() || surf.is_null() {
        return;
    }
    unsafe {
        let ver = wl_proxy_get_version(surf);
        wl_proxy_marshal_flags(
            surf,
            1,
            ptr::null(),
            ver,
            0,
            ptr::null::<c_void>(),
            0i32,
            0i32,
        );
        wl_proxy_marshal_flags(surf, 6, ptr::null(), ver, 0);
        let _ = wl_display_flush(display);
    }
}

pub(crate) fn apply_input_region(compositor: *mut WlProxy, surf: *mut WlProxy, p: CuiPlacement) {
    if compositor.is_null() || surf.is_null() {
        return;
    }
    unsafe {
        let region = wl_proxy_marshal_flags(
            compositor,
            1,
            &wl_region_interface,
            wl_proxy_get_version(compositor),
            0,
            ptr::null::<c_void>(),
        );
        if region.is_null() {
            return;
        }
        if !p.click_through && p.input_w > 0 && p.input_h > 0 {
            wl_proxy_marshal_flags(
                region,
                1,
                ptr::null(),
                wl_proxy_get_version(region),
                0,
                p.input_x,
                p.input_y,
                p.input_w,
                p.input_h,
            );
        }
        wl_proxy_marshal_flags(surf, 4, ptr::null(), wl_proxy_get_version(surf), 0, region);
        wl_proxy_marshal_flags(
            region,
            0,
            ptr::null(),
            wl_proxy_get_version(region),
            WL_MARSHAL_FLAG_DESTROY,
        );
    }
}

pub(crate) fn commit_pixels_to_surface(
    st: &mut CuiWlState,
    surf: *mut WlProxy,
    pixels: &[u8],
    width_px: u32,
    height_px: u32,
    buf_scale: i32,
) -> bool {
    let idx = cui_wl_shm::select_free_slot_index(&st.shm_buf);
    let slot = &mut st.shm_buf.slots[idx];
    if !unsafe { cui_wl_shm::ensure_slot(st.shm, slot, width_px, height_px) } {
        return false;
    }
    if !cui_wl_shm::write_slot_pixels(slot, pixels) {
        return false;
    }
    unsafe {
        let ver = wl_proxy_get_version(surf);
        if ver >= 3 {
            wl_proxy_marshal_flags(surf, 8, ptr::null(), ver, 0, buf_scale);
        }
        wl_proxy_marshal_flags(surf, 1, ptr::null(), ver, 0, slot.buffer, 0i32, 0i32);
        let dmg_op = if ver >= 4 { 9 } else { 2 };
        wl_proxy_marshal_flags(
            surf,
            dmg_op,
            ptr::null(),
            ver,
            0,
            0i32,
            0i32,
            width_px as i32,
            height_px as i32,
        );
        slot.busy = true;
        wl_proxy_marshal_flags(surf, 6, ptr::null(), ver, 0);
        let _ = wl_display_flush(st.display);
    }
    true
}

pub(crate) fn apply_layer_placement(st: &CuiWlState, lw: u32, lh: u32, p: CuiPlacement) {
    if st.layer_role.is_null() {
        return;
    }
    unsafe {
        let ver = wl_proxy_get_version(st.layer_role);
        wl_proxy_marshal_flags(st.layer_role, 0, ptr::null(), ver, 0, lw, lh);
        let (anchor, top, bottom, left) = if p.bottom_center {
            (LAYER_ANCHOR_BOTTOM, 0i32, p.bottom_margin.max(0), 0i32)
        } else {
            (
                LAYER_ANCHOR_TOP | LAYER_ANCHOR_LEFT,
                p.y.max(0),
                0i32,
                p.x.max(0),
            )
        };
        wl_proxy_marshal_flags(st.layer_role, 1, ptr::null(), ver, 0, anchor);
        wl_proxy_marshal_flags(
            st.layer_role,
            3,
            ptr::null(),
            ver,
            0,
            top,
            0i32,
            bottom,
            left,
        );
    }
    apply_input_region(st.compositor, st.layer_surface_wl, p);
}

pub(crate) fn ensure_layer_surface_async(
    st: &mut CuiWlState,
    lw: u32,
    lh: u32,
    p: CuiPlacement,
) -> bool {
    if st.layer_shell_v1.is_null() || st.compositor.is_null() {
        return false;
    }
    if !st.layer_surface_wl.is_null() && !st.layer_role.is_null() {
        if lw != st.last_logical_w || lh != st.last_logical_h || p != st.last_placement {
            apply_layer_placement(st, lw, lh, p);
            st.last_logical_w = lw;
            st.last_logical_h = lh;
            st.last_placement = p;
        }
        return true;
    }
    let surf = create_wl_surface(st.compositor);
    if surf.is_null() {
        return false;
    }
    let role = unsafe {
        wl_proxy_marshal_flags(
            st.layer_shell_v1,
            0,
            &ZWLR_LAYER_SURFACE_V1_INTERFACE,
            wl_proxy_get_version(st.layer_shell_v1),
            0,
            ptr::null::<c_void>(),
            surf,
            ptr::null::<c_void>(),
            LAYER_SHELL_OVERLAY,
            c"ior-cui".as_ptr(),
        )
    };
    if role.is_null() {
        destroy_wl_surface(surf);
        return false;
    }
    st.layer_surface_wl = surf;
    st.layer_role = role;
    unsafe {
        let data = (st as *mut CuiWlState).cast::<c_void>();
        let l = (&LAYER_LISTENER as *const LayerSurfaceListener).cast::<*const c_void>();
        wl_proxy_add_listener(role, l, data);
        let ver = wl_proxy_get_version(role);
        wl_proxy_marshal_flags(role, 2, ptr::null(), ver, 0, -1i32);
        wl_proxy_marshal_flags(role, 4, ptr::null(), ver, 0, LAYER_KEYBOARD_NONE);
    }
    apply_layer_placement(st, lw, lh, p);
    st.layer_configured = false;
    unsafe {
        wl_proxy_marshal_flags(surf, 6, ptr::null(), wl_proxy_get_version(surf), 0);
        let _ = wl_display_flush(st.display);
    }
    st.last_logical_w = lw;
    st.last_logical_h = lh;
    st.last_placement = p;
    true
}

pub(crate) fn destroy_panel_v1_objects(st: &mut CuiWlState) {
    st.panel_v1_visible = false;
    // Destroy `wl_surface` FIRST so Wayfire `input-method-v1` runs
    // `surface.events.destroy` cleanly before dropping the role proxy.
    if !st.panel_v1_surface.is_null() {
        destroy_wl_surface(st.panel_v1_surface);
        st.panel_v1_surface = ptr::null_mut();
    }
    if !st.panel_v1_role.is_null() {
        unsafe { wl_proxy_destroy(st.panel_v1_role) };
        st.panel_v1_role = ptr::null_mut();
    }
}

pub(crate) fn destroy_popup_objects(st: &mut CuiWlState) {
    st.popup_visible = false;
    st.popup_im_proxy = ptr::null_mut();
    if !st.popup_role.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                st.popup_role,
                0,
                ptr::null(),
                wl_proxy_get_version(st.popup_role),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        st.popup_role = ptr::null_mut();
    }
    if !st.popup_surface.is_null() {
        destroy_wl_surface(st.popup_surface);
        st.popup_surface = ptr::null_mut();
    }
}

pub(crate) fn destroy_layer_objects(st: &mut CuiWlState) {
    st.layer_visible = false;
    st.layer_configured = false;
    st.pending_layer.valid = false;
    st.pending_layer.pixels.clear();
    st.last_logical_w = 0;
    st.last_logical_h = 0;
    if !st.layer_role.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                st.layer_role,
                7,
                ptr::null(),
                wl_proxy_get_version(st.layer_role),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        st.layer_role = ptr::null_mut();
    }
    if !st.layer_surface_wl.is_null() {
        destroy_wl_surface(st.layer_surface_wl);
        st.layer_surface_wl = ptr::null_mut();
    }
}
