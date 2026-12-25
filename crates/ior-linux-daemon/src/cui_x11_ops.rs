//! Pure X11/XWayland HiDPI scale calculation (`Xft.dpi` + `force_xwayland_scaling`)
//! and low-level XCB window/visual/shape/image helpers for `cui_x11`.

use std::ffi::c_void;
use std::ptr;

use crate::cui_wl::CuiPlacement;
use crate::cui_x11::CuiX11State;
use crate::cui_x11_ffi::{
    free, XcbApi, XcbRectangle, XcbScreen, XCB_ATOM_ATOM, XCB_ATOM_RESOURCE_MANAGER,
    XCB_ATOM_STRING, XCB_ATOM_WM_HINTS, XCB_CLIP_ORDERING_UNSORTED, XCB_IMAGE_FORMAT_Z_PIXMAP,
    XCB_PROP_MODE_REPLACE, XCB_SHAPE_SK_INPUT, XCB_SHAPE_SO_SET, XCB_VISUAL_TRUE_COLOR,
};

/// Pure input parameters for computing X11/XWayland physical pixel scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct X11ScaleInput {
    pub has_wayland: bool,
    pub wayland_output_w: i32,
    pub wayland_output_scale: i32,
    pub wayland_exact_scale: f64,
    pub x11_screen_w: i32,
    pub x11_dpi_scale: f64,
    pub ic_scale_factor: f64,
}

/// Parses `Xft.dpi: <num>` from an X11 `RESOURCE_MANAGER` property string.
/// Returns `0.0` when missing or outside `[48.0, 576.0]`, else `(dpi/96.0).clamp(0.75, 3.0)`.
pub fn parse_xft_dpi_scale(data: &str) -> f64 {
    for raw_line in data.split(['\n', '\0']) {
        let line = raw_line.trim_start_matches([' ', '\t']);
        if line.len() <= 7 || !line[..7].eq_ignore_ascii_case("xft.dpi") {
            continue;
        }
        let rest = line[7..].trim_start_matches([' ', '\t']);
        let Some(after_colon) = rest.strip_prefix(':') else {
            continue;
        };
        let num_str = after_colon
            .trim_start_matches([' ', '\t'])
            .split(|c: char| !c.is_ascii_digit() && c != '.' && c != '+' && c != '-')
            .next()
            .unwrap_or("");
        if let Ok(dpi) = num_str.parse::<f64>() {
            if (48.0..=576.0).contains(&dpi) {
                return (dpi / 96.0).clamp(0.75, 3.0);
            }
        }
    }
    0.0
}

/// Computes the exact pixel render scale for X11/XWayland windows so physical
/// font/card dimensions match Wayland 1:1 whether `force_xwayland_scaling` is on
/// (native HiDPI) or off (compositor-upscaled logical XWayland).
pub fn compute_x11_pixel_scale(in_: X11ScaleInput) -> f64 {
    if in_.has_wayland && in_.wayland_output_w > 0 && in_.x11_screen_w > 0 {
        let compositor_zoom =
            (f64::from(in_.wayland_output_w) / f64::from(in_.x11_screen_w)).max(1.0);
        let target = if in_.x11_dpi_scale > 0.5 {
            in_.x11_dpi_scale
        } else if in_.wayland_exact_scale > 0.5 {
            in_.wayland_exact_scale
        } else if in_.ic_scale_factor > 1.05 {
            in_.ic_scale_factor
        } else {
            f64::from(in_.wayland_output_scale.max(1))
        };
        return (target / compositor_zoom).clamp(1.0, 3.0);
    }
    if in_.x11_dpi_scale > 0.5 {
        return in_.x11_dpi_scale.clamp(0.75, 3.0);
    }
    if in_.ic_scale_factor > 1.05 {
        return in_.ic_scale_factor.clamp(1.0, 3.0);
    }
    if in_.x11_screen_w >= 2400 {
        2.0
    } else {
        1.0
    }
}

pub(crate) unsafe fn pick_visual32(api: &XcbApi, screen: &XcbScreen) -> Option<(u32, u8)> {
    let mut d = (api.screen_allowed_depths_iterator)(screen);
    while d.rem > 0 {
        if !d.data.is_null() && (*d.data).depth == 32 {
            let mut v = (api.depth_visuals_iterator)(d.data);
            while v.rem > 0 {
                if !v.data.is_null() && (*v.data).visual_class == XCB_VISUAL_TRUE_COLOR {
                    return Some(((*v.data).visual_id, 32));
                }
                (api.visualtype_next)(&mut v);
            }
        }
        (api.depth_next)(&mut d);
    }
    (screen.root_depth >= 24).then_some((screen.root_visual, screen.root_depth))
}

pub(crate) unsafe fn probe_root_xft_dpi_scale(api: &XcbApi, conn: *mut c_void, root: u32) -> f64 {
    let (Some(get_prop), Some(get_rep), Some(get_val), Some(get_len)) = (
        api.get_property,
        api.get_property_reply,
        api.get_property_value,
        api.get_property_value_length,
    ) else {
        return 0.0;
    };
    let cookie = get_prop(
        conn,
        0,
        root,
        XCB_ATOM_RESOURCE_MANAGER,
        XCB_ATOM_STRING,
        0,
        16384,
    );
    let rep = get_rep(conn, cookie, ptr::null_mut());
    if rep.is_null() {
        return 0.0;
    }
    let len = get_len(rep);
    let scale = if len > 0 {
        let ptr = get_val(rep).cast::<u8>();
        if ptr.is_null() {
            0.0
        } else {
            let bytes = std::slice::from_raw_parts(ptr, len as usize);
            parse_xft_dpi_scale(&String::from_utf8_lossy(bytes))
        }
    } else {
        0.0
    };
    free(rep.cast::<c_void>());
    scale
}

pub(crate) unsafe fn apply_no_focus_hints(api: &XcbApi, conn: *mut c_void, window: u32) {
    let Some(change_prop) = api.change_property else {
        return;
    };
    let wm_hints: [u32; 9] = [1, 0, 0, 0, 0, 0, 0, 0, 0];
    change_prop(
        conn,
        XCB_PROP_MODE_REPLACE,
        window,
        XCB_ATOM_WM_HINTS,
        XCB_ATOM_WM_HINTS,
        32,
        9,
        wm_hints.as_ptr().cast::<c_void>(),
    );
    let (Some(intern), Some(intern_rep)) = (api.intern_atom, api.intern_atom_reply) else {
        return;
    };
    let atom_of = |name: &str| -> u32 {
        let c = intern(conn, 0, name.len() as u16, name.as_ptr().cast());
        let r = intern_rep(conn, c, ptr::null_mut());
        if r.is_null() {
            0
        } else {
            let a = (*r).atom;
            free(r.cast::<c_void>());
            a
        }
    };
    let win_type = atom_of("_NET_WM_WINDOW_TYPE");
    let popup_type = atom_of("_NET_WM_WINDOW_TYPE_POPUP_MENU");
    if win_type != 0 && popup_type != 0 {
        change_prop(
            conn,
            XCB_PROP_MODE_REPLACE,
            window,
            win_type,
            XCB_ATOM_ATOM,
            32,
            1,
            (&popup_type as *const u32).cast::<c_void>(),
        );
    }
}

pub(crate) unsafe fn apply_input_shape(api: &XcbApi, st: &CuiX11State, p: CuiPlacement) {
    let Some(shape_rects) = api.shape_rectangles else {
        return;
    };
    if p.click_through {
        shape_rects(
            st.conn,
            XCB_SHAPE_SO_SET,
            XCB_SHAPE_SK_INPUT,
            XCB_CLIP_ORDERING_UNSORTED,
            st.window,
            0,
            0,
            0,
            ptr::null(),
        );
    } else if p.input_w > 0 && p.input_h > 0 {
        let sx = st.width as f32 / st.logical_w.max(1) as f32;
        let sy = st.height as f32 / st.logical_h.max(1) as f32;
        let rect = XcbRectangle {
            x: (p.input_x as f32 * sx).round() as i16,
            y: (p.input_y as f32 * sy).round() as i16,
            width: ((p.input_w as f32 * sx).round() as u16).max(1),
            height: ((p.input_h as f32 * sy).round() as u16).max(1),
        };
        shape_rects(
            st.conn,
            XCB_SHAPE_SO_SET,
            XCB_SHAPE_SK_INPUT,
            XCB_CLIP_ORDERING_UNSORTED,
            st.window,
            0,
            0,
            1,
            &rect,
        );
    }
}

pub(crate) fn upload_strips(
    api: &XcbApi,
    st: &CuiX11State,
    pixels: &[u8],
    width_px: u32,
    height_px: u32,
) {
    let stride = width_px * 4;
    let rows_per_strip = (65536 / stride.max(1)).max(1);
    let mut row = 0u32;
    while row < height_px {
        let chunk_h = rows_per_strip.min(height_px - row);
        let offset = (row as usize) * (stride as usize);
        unsafe {
            (api.put_image)(
                st.conn,
                XCB_IMAGE_FORMAT_Z_PIXMAP,
                st.window,
                st.gc,
                width_px as u16,
                chunk_h as u16,
                0,
                row as i16,
                0,
                st.depth,
                chunk_h * stride,
                pixels.as_ptr().add(offset),
            );
        }
        row += chunk_h;
    }
    unsafe {
        (api.flush)(st.conn);
    }
}
