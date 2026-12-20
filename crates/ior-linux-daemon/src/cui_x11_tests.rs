//! Unit tests for `cui_x11` & `cui_x11_ffi` (100% parity with `cui_overlay_test.cpp`
//! Xft.dpi / XWayland HiDPI scaling cases + non-intrusive live DISPLAY probe).

use crate::cui_x11::{self, X11ScaleInput};

#[test]
fn xft_dpi_parsing_and_xwayland_hidpi_scale_parity() {
    let rm144 = "Xcursor.size:\t24\nXft.dpi:\t144\n";
    assert!((cui_x11::parse_xft_dpi_scale(rm144) - 1.5).abs() < 1e-4);

    let rm192 = "  xft.dpi : 192  \n";
    assert!((cui_x11::parse_xft_dpi_scale(rm192) - 2.0).abs() < 1e-4);

    assert_eq!(cui_x11::parse_xft_dpi_scale(""), 0.0);
    assert_eq!(cui_x11::parse_xft_dpi_scale("Xft.dpi: 12\n"), 0.0);

    // XWayland with `force_xwayland_scaling = true` (2880x1920, Xft.dpi=144,
    // Wayland output 2880x1920@2, WeChat ic->scaleFactor=1.0): exact 1.5x.
    let native_hidpi = X11ScaleInput {
        has_wayland: true,
        wayland_output_w: 2880,
        wayland_output_scale: 2,
        x11_screen_w: 2880,
        x11_dpi_scale: 1.5,
        ic_scale_factor: 1.0,
    };
    assert!((cui_x11::compute_x11_pixel_scale(native_hidpi) - 1.5).abs() < 1e-4);

    // XWayland without `force_xwayland_scaling` (1920x1280 upscaled 1.5x by compositor):
    // must stay 1.0x to prevent double scaling.
    let zoomed = X11ScaleInput {
        x11_screen_w: 1920,
        ..native_hidpi
    };
    assert!((cui_x11::compute_x11_pixel_scale(zoomed) - 1.0).abs() < 1e-4);

    // Pure X11 with 144 DPI honors exact 1.5x; pure X11 4K without DPI falls back to 2.0x.
    let pure_x11_15 = X11ScaleInput {
        has_wayland: false,
        ..native_hidpi
    };
    assert!((cui_x11::compute_x11_pixel_scale(pure_x11_15) - 1.5).abs() < 1e-4);

    let pure_x11_4k = X11ScaleInput {
        has_wayland: false,
        wayland_output_w: 0,
        wayland_output_scale: 1,
        x11_screen_w: 3840,
        x11_dpi_scale: 0.0,
        ic_scale_factor: 1.0,
    };
    assert!((cui_x11::compute_x11_pixel_scale(pure_x11_4k) - 2.0).abs() < 1e-4);
}

#[test]
fn x11_point_scaling_and_headless_silent_degradation() {
    let (lx, ly) = cui_x11::scale_x11_point(300, 90, 600, 180, 400, 120);
    assert!((lx - 200.0).abs() < 1e-4);
    assert!((ly - 60.0).abs() < 1e-4);

    // Absent or empty DISPLAY silently returns None without error or blocking.
    assert!(cui_x11::init_cui_x11_for_display(None).is_none());
    assert!(cui_x11::init_cui_x11_for_display(Some("")).is_none());
}

#[test]
fn live_xwayland_non_intrusive_visual_and_dpi_probe() {
    let Ok(disp) = std::env::var("DISPLAY") else {
        return;
    };
    if disp.is_empty() {
        return;
    }
    let Some(mut st) = cui_x11::init_cui_x11_for_display(Some(&disp)) else {
        return;
    };
    assert!(cui_x11::cui_x11_fd(&st).is_some());
    assert!(st.screen_w >= 320 && st.screen_h >= 240);
    assert!(st.depth >= 24);
    assert!(!st.mapped);
    eprintln!(
        "cui_x11 probe ok: display={} screen={}x{} depth={} visual=0x{:x} xft_dpi_scale={:.2}",
        disp, st.screen_w, st.screen_h, st.depth, st.visual_id, st.dpi_scale
    );
    cui_x11::destroy_cui_x11(&mut st);
}
