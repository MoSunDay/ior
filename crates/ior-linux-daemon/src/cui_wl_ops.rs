//! Low-level Wayland surface, input-region, SHM commit, layer-shell placement,
//! and ordered teardown helpers for `cui_wl`.

use std::ffi::c_void;
use std::ptr;

use crate::cui_wl::{CuiFrame, CuiPixelSource, CuiPlacement, CuiWlState};
use crate::cui_wl_cb::LAYER_LISTENER;
use crate::cui_wl_shm;
use crate::wl_im_proto::{
    LayerSurfaceListener, LAYER_ANCHOR_BOTTOM, LAYER_ANCHOR_LEFT, LAYER_ANCHOR_TOP,
    LAYER_KEYBOARD_NONE, LAYER_SHELL_OVERLAY, ZWLR_LAYER_SURFACE_V1_INTERFACE,
};
use crate::wl_proto::{
    wl_display_flush, wl_display_get_error, wl_proxy_add_listener, wl_proxy_destroy,
    wl_proxy_get_version, wl_proxy_marshal_flags, wl_region_interface, wl_surface_interface,
    WlDisplay, WlProxy, WL_MARSHAL_FLAG_DESTROY, WL_SURFACE_ATTACH, WL_SURFACE_COMMIT,
    WL_SURFACE_DAMAGE, WL_SURFACE_DAMAGE_BUFFER, WL_SURFACE_DESTROY, WL_SURFACE_SET_BUFFER_SCALE,
    WL_SURFACE_SET_INPUT_REGION,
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
    let has_pixels = match frame.pixels {
        CuiPixelSource::BgraBytes(bytes) => (frame.width_px as usize)
            .checked_mul(frame.height_px as usize)
            .and_then(|n| n.checked_mul(4))
            .is_some_and(|need| bytes.len() >= need),
        CuiPixelSource::CanvasU32 {
            pixels,
            width,
            height,
        } => {
            width > 0
                && height > 0
                && (width as usize)
                    .checked_mul(height as usize)
                    .is_some_and(|need| pixels.len() >= need)
        }
    };
    has_pixels && unsafe { wl_display_get_error(st.display) == 0 }
}

/// Copies `source` into tightly-packed little-endian premultiplied BGRA bytes
/// of exact `(target_w, target_h)` (used for X11 `last_frame` and pending async
/// layer-shell configure stash).
pub(crate) fn copy_pixel_source_to_bgra(
    source: CuiPixelSource<'_>,
    target_w: u32,
    target_h: u32,
    out: &mut Vec<u8>,
) -> bool {
    let Some(need) = (target_w as usize)
        .checked_mul(target_h as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return false;
    };
    match source {
        CuiPixelSource::BgraBytes(bytes) => {
            if bytes.len() < need {
                return false;
            }
            out.clear();
            out.extend_from_slice(&bytes[..need]);
            true
        }
        CuiPixelSource::CanvasU32 {
            pixels,
            width,
            height,
        } => {
            let Some(src_n) = (width as usize).checked_mul(height as usize) else {
                return false;
            };
            if pixels.len() < src_n {
                return false;
            }
            if width == target_w && height == target_h {
                out.resize(need, 0);
                for (dst, &px) in out.as_chunks_mut::<4>().0.iter_mut().zip(pixels.iter()) {
                    *dst = px.to_le_bytes();
                }
                return true;
            }
            out.clear();
            out.resize(need, 0);
            let copy_w = (width as usize).min(target_w as usize);
            let copy_h = (height as usize).min(target_h as usize);
            let src_w = width as usize;
            let dst_w = target_w as usize;
            for y in 0..copy_h {
                let src_row = &pixels[y * src_w..y * src_w + copy_w];
                let dst_off = y * dst_w * 4;
                let dst_row = &mut out[dst_off..dst_off + copy_w * 4];
                for (dst, &px) in dst_row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src_row.iter())
                {
                    *dst = px.to_le_bytes();
                }
            }
            true
        }
    }
}

/// Resolves the Wayland `wl_surface` damage opcode (`9 = damage_buffer` for
/// `ver >= 4`, else `2 = damage`) and clamped rectangles to submit.
pub(crate) fn resolve_damage_rects(
    dirty_rects: &[[u32; 4]],
    width_px: u32,
    height_px: u32,
    same_surface_and_size: bool,
    surface_ver: u32,
) -> (u32, [[i32; 4]; 4], usize) {
    let use_damage_buffer = surface_ver >= 4;
    let dmg_op = if use_damage_buffer {
        WL_SURFACE_DAMAGE_BUFFER
    } else {
        WL_SURFACE_DAMAGE
    };
    let mut out = [[0i32; 4]; 4];
    if use_damage_buffer && same_surface_and_size && !dirty_rects.is_empty() {
        let mut n = 0usize;
        for &[rx, ry, rw, rh] in dirty_rects.iter().take(4) {
            if rx >= width_px || ry >= height_px || rw == 0 || rh == 0 {
                continue;
            }
            let cw = rw.min(width_px - rx);
            let ch = rh.min(height_px - ry);
            if cw > 0 && ch > 0 {
                out[n] = [rx as i32, ry as i32, cw as i32, ch as i32];
                n += 1;
            }
        }
        if n > 0 {
            return (dmg_op, out, n);
        }
    }
    out[0] = [0, 0, width_px as i32, height_px as i32];
    (dmg_op, out, 1)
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
                WL_SURFACE_DESTROY,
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
            WL_SURFACE_ATTACH,
            ptr::null(),
            ver,
            0,
            ptr::null::<c_void>(),
            0i32,
            0i32,
        );
        wl_proxy_marshal_flags(surf, WL_SURFACE_COMMIT, ptr::null(), ver, 0);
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
        wl_proxy_marshal_flags(
            surf,
            WL_SURFACE_SET_INPUT_REGION,
            ptr::null(),
            wl_proxy_get_version(surf),
            0,
            region,
        );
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
    pixels: CuiPixelSource<'_>,
    width_px: u32,
    height_px: u32,
    buf_scale: i32,
    dirty_rects: &[[u32; 4]],
) -> bool {
    let idx = cui_wl_shm::acquire_free_slot_index(&mut st.shm_buf);
    let slot = &mut st.shm_buf.slots[idx];
    if !unsafe { cui_wl_shm::ensure_slot(st.shm, slot, width_px, height_px) } {
        return false;
    }
    let wrote = match pixels {
        CuiPixelSource::BgraBytes(bytes) => cui_wl_shm::write_slot_pixels(slot, bytes),
        CuiPixelSource::CanvasU32 {
            pixels: u32s,
            width,
            height,
        } => cui_wl_shm::write_slot_canvas_u32(slot, u32s, width, height),
    };
    if !wrote {
        return false;
    }
    let same_surf_size = st.last_committed_surf == surf
        && st.last_committed_w == width_px
        && st.last_committed_h == height_px;
    unsafe {
        let ver = wl_proxy_get_version(surf);
        if ver >= 3 {
            wl_proxy_marshal_flags(
                surf,
                WL_SURFACE_SET_BUFFER_SCALE,
                ptr::null(),
                ver,
                0,
                buf_scale,
            );
        }
        wl_proxy_marshal_flags(
            surf,
            WL_SURFACE_ATTACH,
            ptr::null(),
            ver,
            0,
            slot.buffer,
            0i32,
            0i32,
        );
        let (dmg_op, rects, count) =
            resolve_damage_rects(dirty_rects, width_px, height_px, same_surf_size, ver);
        for &[dx, dy, dw, dh] in &rects[..count] {
            wl_proxy_marshal_flags(surf, dmg_op, ptr::null(), ver, 0, dx, dy, dw, dh);
        }
        slot.busy = true;
        wl_proxy_marshal_flags(surf, WL_SURFACE_COMMIT, ptr::null(), ver, 0);
        let _ = wl_display_flush(st.display);
    }
    st.last_committed_surf = surf;
    st.last_committed_w = width_px;
    st.last_committed_h = height_px;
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
        wl_proxy_marshal_flags(
            surf,
            WL_SURFACE_COMMIT,
            ptr::null(),
            wl_proxy_get_version(surf),
            0,
        );
        let _ = wl_display_flush(st.display);
    }
    st.last_logical_w = lw;
    st.last_logical_h = lh;
    st.last_placement = p;
    true
}

pub(crate) fn destroy_panel_v1_objects(st: &mut CuiWlState) {
    st.panel_v1_visible = false;
    if st.last_committed_surf == st.panel_v1_surface {
        st.last_committed_surf = ptr::null_mut();
        st.last_committed_w = 0;
        st.last_committed_h = 0;
    }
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
    if st.last_committed_surf == st.popup_surface {
        st.last_committed_surf = ptr::null_mut();
        st.last_committed_w = 0;
        st.last_committed_h = 0;
    }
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
    if st.last_committed_surf == st.layer_surface_wl {
        st.last_committed_surf = ptr::null_mut();
        st.last_committed_w = 0;
        st.last_committed_h = 0;
    }
    st.pending_layer.valid = false;
    st.pending_layer.pixels.clear();
    st.pending_layer.pixels.shrink_to_fit();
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
