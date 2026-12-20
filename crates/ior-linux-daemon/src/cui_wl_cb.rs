//! Wayland C callback tables for `cui_wl` (`zwlr_layer_surface_v1`,
//! `zwp_input_popup_surface_v2`, `wl_seat`, and `wl_pointer`).

use std::ffi::{c_char, c_void};
use std::ptr;

use crate::cui_wl::{compute_surface_scale, CuiPointerEvent, CuiWlState};
use crate::cui_wl_ops::{apply_input_region, commit_pixels_to_surface, destroy_layer_objects};
use crate::wl_im_proto::{LayerSurfaceListener, PopupV2Listener};
use crate::wl_proto::{
    self, wl_pointer_interface, wl_proxy_add_listener, wl_proxy_destroy, wl_proxy_get_version,
    wl_proxy_marshal_flags, WlPointerListener, WlProxy, WlSeatListener, WL_MARSHAL_FLAG_DESTROY,
    WL_POINTER_BUTTON_STATE_PRESSED, WL_SEAT_CAPABILITY_POINTER,
};

const BTN_LEFT: u32 = 0x110;

pub(crate) static POPUP_V2_LISTENER: PopupV2Listener = PopupV2Listener {
    text_input_rectangle: on_popup_text_rect,
};

pub(crate) static LAYER_LISTENER: LayerSurfaceListener = LayerSurfaceListener {
    configure: on_layer_configure,
    closed: on_layer_closed,
};

pub(crate) static SEAT_PTR_LISTENER: WlSeatListener = WlSeatListener {
    capabilities: on_seat_capabilities,
    name: on_seat_name,
};

static POINTER_LISTENER: WlPointerListener = WlPointerListener {
    enter: on_pointer_enter,
    leave: on_pointer_leave,
    motion: on_pointer_motion,
    button: on_pointer_button,
    axis: on_pointer_axis,
    frame: on_pointer_frame,
    axis_source: on_pointer_axis_source,
    axis_stop: on_pointer_axis_stop,
    axis_discrete: on_pointer_axis_discrete,
};

fn is_our_surface(st: &CuiWlState, surf: *mut WlProxy) -> bool {
    !surf.is_null()
        && (surf == st.panel_v1_surface || surf == st.popup_surface || surf == st.layer_surface_wl)
}

extern "C" fn on_popup_text_rect(_: *mut c_void, _: *mut WlProxy, _: i32, _: i32, _: i32, _: i32) {}

extern "C" fn on_layer_configure(data: *mut c_void, ls: *mut WlProxy, serial: u32, _: u32, _: u32) {
    let st = unsafe { &mut *data.cast::<CuiWlState>() };
    unsafe {
        wl_proxy_marshal_flags(ls, 6, ptr::null(), wl_proxy_get_version(ls), 0, serial);
    }
    st.layer_configured = true;
    if st.pending_layer.valid
        && !st.layer_surface_wl.is_null()
        && !st.pending_layer.pixels.is_empty()
    {
        let frame = std::mem::take(&mut st.pending_layer);
        let (scale, _, _) = compute_surface_scale(
            frame.width_px,
            frame.height_px,
            frame.logical_w,
            frame.logical_h,
        );
        apply_input_region(st.compositor, st.layer_surface_wl, frame.placement);
        if commit_pixels_to_surface(
            st,
            st.layer_surface_wl,
            &frame.pixels,
            frame.width_px,
            frame.height_px,
            scale,
        ) {
            st.layer_visible = true;
        }
    }
}

extern "C" fn on_layer_closed(data: *mut c_void, _: *mut WlProxy) {
    destroy_layer_objects(unsafe { &mut *data.cast::<CuiWlState>() });
}

extern "C" fn on_seat_capabilities(data: *mut c_void, seat: *mut WlProxy, caps: u32) {
    let st = unsafe { &mut *data.cast::<CuiWlState>() };
    let has_ptr = (caps & WL_SEAT_CAPABILITY_POINTER) != 0;
    if has_ptr && st.pointer.is_null() {
        unsafe {
            let p = wl_proxy_marshal_flags(
                seat,
                0,
                &wl_pointer_interface,
                wl_proxy_get_version(seat),
                0,
                ptr::null::<c_void>(),
            );
            if !p.is_null() {
                st.pointer = p;
                let l = (&POINTER_LISTENER as *const WlPointerListener).cast::<*const c_void>();
                wl_proxy_add_listener(p, l, data);
            }
        }
    } else if !has_ptr && !st.pointer.is_null() {
        unsafe {
            let ver = wl_proxy_get_version(st.pointer);
            if ver >= 3 {
                wl_proxy_marshal_flags(st.pointer, 1, ptr::null(), ver, WL_MARSHAL_FLAG_DESTROY);
            } else {
                wl_proxy_destroy(st.pointer);
            }
        }
        st.pointer = ptr::null_mut();
        st.pointer_inside = false;
    }
}

extern "C" fn on_seat_name(_: *mut c_void, _: *mut WlProxy, _: *const c_char) {}

extern "C" fn on_pointer_enter(
    data: *mut c_void,
    _: *mut WlProxy,
    _: u32,
    surf: *mut WlProxy,
    sx: i32,
    sy: i32,
) {
    let st = unsafe { &mut *data.cast::<CuiWlState>() };
    if !is_our_surface(st, surf) {
        return;
    }
    st.pointer_inside = true;
    st.pointer_x = wl_proto::wl_fixed_to_f32(sx);
    st.pointer_y = wl_proto::wl_fixed_to_f32(sy);
    st.pointer_events.push_back(CuiPointerEvent::Move {
        x: st.pointer_x,
        y: st.pointer_y,
    });
}

extern "C" fn on_pointer_leave(data: *mut c_void, _: *mut WlProxy, _: u32, surf: *mut WlProxy) {
    let st = unsafe { &mut *data.cast::<CuiWlState>() };
    if !is_our_surface(st, surf) && !st.pointer_inside {
        return;
    }
    st.pointer_inside = false;
    st.pointer_events.push_back(CuiPointerEvent::Leave);
}

extern "C" fn on_pointer_motion(data: *mut c_void, _: *mut WlProxy, _: u32, sx: i32, sy: i32) {
    let st = unsafe { &mut *data.cast::<CuiWlState>() };
    if !st.pointer_inside {
        return;
    }
    st.pointer_x = wl_proto::wl_fixed_to_f32(sx);
    st.pointer_y = wl_proto::wl_fixed_to_f32(sy);
    st.pointer_events.push_back(CuiPointerEvent::Move {
        x: st.pointer_x,
        y: st.pointer_y,
    });
}

extern "C" fn on_pointer_button(
    data: *mut c_void,
    _: *mut WlProxy,
    _: u32,
    _: u32,
    button: u32,
    btn_state: u32,
) {
    let st = unsafe { &mut *data.cast::<CuiWlState>() };
    if !st.pointer_inside || button != BTN_LEFT || btn_state != WL_POINTER_BUTTON_STATE_PRESSED {
        return;
    }
    st.pointer_events.push_back(CuiPointerEvent::Click {
        x: st.pointer_x,
        y: st.pointer_y,
    });
}

extern "C" fn on_pointer_axis(_: *mut c_void, _: *mut WlProxy, _: u32, _: u32, _: i32) {}
extern "C" fn on_pointer_frame(_: *mut c_void, _: *mut WlProxy) {}
extern "C" fn on_pointer_axis_source(_: *mut c_void, _: *mut WlProxy, _: u32) {}
extern "C" fn on_pointer_axis_stop(_: *mut c_void, _: *mut WlProxy, _: u32, _: u32) {}
extern "C" fn on_pointer_axis_discrete(_: *mut c_void, _: *mut WlProxy, _: u32, _: i32) {}
