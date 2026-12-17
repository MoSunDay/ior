//! Raw `libcairo` C-ABI bindings and low-level PNG surface helpers (Linux).

use std::ffi::{c_char, c_int, CString};

pub const CAIRO_STATUS_SUCCESS: c_int = 0;
pub const CAIRO_FONT_SLANT_NORMAL: c_int = 0;
pub const CAIRO_FONT_WEIGHT_BOLD: c_int = 1;
pub const CAIRO_FORMAT_ARGB32: c_int = 0;

#[repr(C)]
pub struct CairoSurface {
    _p: [u8; 0],
}

#[repr(C)]
pub struct Cairo {
    _p: [u8; 0],
}

#[repr(C)]
#[derive(Default)]
pub struct CairoTextExtents {
    pub x_bearing: f64,
    pub y_bearing: f64,
    pub width: f64,
    pub height: f64,
    pub x_advance: f64,
    pub y_advance: f64,
}

#[link(name = "cairo")]
extern "C" {
    pub fn cairo_image_surface_create(
        format: c_int,
        width: c_int,
        height: c_int,
    ) -> *mut CairoSurface;
    pub fn cairo_image_surface_create_from_png(filename: *const c_char) -> *mut CairoSurface;
    pub fn cairo_image_surface_get_width(surface: *mut CairoSurface) -> c_int;
    pub fn cairo_image_surface_get_height(surface: *mut CairoSurface) -> c_int;
    pub fn cairo_image_surface_get_data(surface: *mut CairoSurface) -> *mut u8;
    pub fn cairo_image_surface_get_stride(surface: *mut CairoSurface) -> c_int;
    pub fn cairo_surface_status(surface: *mut CairoSurface) -> c_int;
    pub fn cairo_surface_flush(surface: *mut CairoSurface);
    pub fn cairo_surface_write_to_png(surface: *mut CairoSurface, filename: *const c_char)
        -> c_int;
    pub fn cairo_surface_destroy(surface: *mut CairoSurface);
    pub fn cairo_create(target: *mut CairoSurface) -> *mut Cairo;
    pub fn cairo_destroy(cr: *mut Cairo);
    pub fn cairo_select_font_face(
        cr: *mut Cairo,
        family: *const c_char,
        slant: c_int,
        weight: c_int,
    );
    pub fn cairo_set_font_size(cr: *mut Cairo, size: f64);
    pub fn cairo_set_line_width(cr: *mut Cairo, width: f64);
    pub fn cairo_set_source_rgba(cr: *mut Cairo, r: f64, g: f64, b: f64, a: f64);
    pub fn cairo_move_to(cr: *mut Cairo, x: f64, y: f64);
    pub fn cairo_line_to(cr: *mut Cairo, x: f64, y: f64);
    pub fn cairo_rectangle(cr: *mut Cairo, x: f64, y: f64, w: f64, h: f64);
    pub fn cairo_stroke(cr: *mut Cairo);
    pub fn cairo_fill(cr: *mut Cairo);
    pub fn cairo_text_extents(cr: *mut Cairo, utf8: *const c_char, ext: *mut CairoTextExtents);
    pub fn cairo_show_text(cr: *mut Cairo, utf8: *const c_char);
}

pub(crate) unsafe fn draw_pill_label(cr: *mut Cairo, x: f64, y: f64, text: &str) {
    let Ok(cs) = CString::new(text) else {
        return;
    };
    let mut ext = CairoTextExtents::default();
    cairo_text_extents(cr, cs.as_ptr(), &mut ext);
    let (pad_x, pad_y) = (4.0, 2.0);
    cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.72);
    cairo_rectangle(cr, x, y, ext.width + pad_x * 2.0, ext.height + pad_y * 2.0);
    cairo_fill(cr);
    cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 0.96);
    cairo_move_to(cr, x + pad_x - ext.x_bearing, y + pad_y - ext.y_bearing);
    cairo_show_text(cr, cs.as_ptr());
}

pub fn create_solid_png(path: &str, w: i32, h: i32, r: f64, g: f64, b: f64) -> bool {
    let Ok(cs) = CString::new(path) else {
        return false;
    };
    unsafe {
        let surf = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
        let cr = cairo_create(surf);
        cairo_set_source_rgba(cr, r, g, b, 1.0);
        cairo_rectangle(cr, 0.0, 0.0, f64::from(w), f64::from(h));
        cairo_fill(cr);
        cairo_destroy(cr);
        let st = cairo_surface_write_to_png(surf, cs.as_ptr());
        cairo_surface_destroy(surf);
        st == CAIRO_STATUS_SUCCESS
    }
}

pub fn count_png_non_black_pixels(path: &str) -> Option<usize> {
    let cs = CString::new(path).ok()?;
    unsafe {
        let surf = cairo_image_surface_create_from_png(cs.as_ptr());
        if cairo_surface_status(surf) != CAIRO_STATUS_SUCCESS {
            cairo_surface_destroy(surf);
            return None;
        }
        cairo_surface_flush(surf);
        let w = cairo_image_surface_get_width(surf) as usize;
        let h = cairo_image_surface_get_height(surf) as usize;
        let stride = cairo_image_surface_get_stride(surf) as usize;
        let data = cairo_image_surface_get_data(surf);
        let mut count = 0usize;
        for y in 0..h {
            let row = std::slice::from_raw_parts(data.add(y * stride), w * 4);
            for px in row.as_chunks::<4>().0 {
                if px[0] > 8 || px[1] > 8 || px[2] > 8 {
                    count += 1;
                }
            }
        }
        cairo_surface_destroy(surf);
        Some(count)
    }
}
