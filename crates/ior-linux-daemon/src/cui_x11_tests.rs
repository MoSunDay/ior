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
        wayland_exact_scale: 1.5,
        x11_screen_w: 2880,
        x11_dpi_scale: 1.5,
        ic_scale_factor: 1.0,
    };
    assert!((cui_x11::compute_x11_pixel_scale(native_hidpi) - 1.5).abs() < 1e-4);

    // Regression: when Xft.dpi is unset (e.g. xrdb not run on Wayland boot),
    // zxdg_output_v1 exact fractional scale (1.5) must win over integer wl_output
    // scale (2) so the XWayland popup stays 1:1 with Wayland instead of 1.33x oversized.
    let missing_xft_native = X11ScaleInput {
        x11_dpi_scale: 0.0,
        ..native_hidpi
    };
    assert!((cui_x11::compute_x11_pixel_scale(missing_xft_native) - 1.5).abs() < 1e-4);

    // Missing Xft.dpi with `force_xwayland_scaling = false` (1920x1280 upscaled 1.5x):
    // must also stay 1.0x (1.5 / 1.5) rather than 2.0 / 1.5 = 1.33x.
    let missing_xft_zoomed = X11ScaleInput {
        x11_screen_w: 1920,
        x11_dpi_scale: 0.0,
        ..native_hidpi
    };
    assert!((cui_x11::compute_x11_pixel_scale(missing_xft_zoomed) - 1.0).abs() < 1e-4);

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
        wayland_exact_scale: 0.0,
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
    if let Ok(mut sess) = crate::wl_session::connect_wayland_probe() {
        if let Some(fd) = crate::wl_session::display_fd(&sess) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < deadline {
                let mut pfd = crate::sys_ffi::PollFd {
                    fd,
                    events: crate::sys_ffi::POLLIN,
                    revents: 0,
                };
                if unsafe { crate::sys_ffi::poll(&mut pfd, 1, 20) } > 0
                    && !crate::wl_session::dispatch_wayland_fd(&mut sess)
                {
                    break;
                }
                let ready = sess.outputs.first().is_some_and(|o| {
                    o.width > 0 && (sess.globals.xdg_output_mgr.is_null() || o.logical_width > 0)
                });
                if sess.negotiated && ready {
                    break;
                }
            }
        }
        if let Some(out) = sess.outputs.first() {
            let exact = crate::wl_session::output_exact_scale(out);
            let computed = cui_x11::compute_x11_pixel_scale(X11ScaleInput {
                has_wayland: true,
                wayland_output_w: out.width,
                wayland_output_scale: out.scale,
                wayland_exact_scale: exact,
                x11_screen_w: st.screen_w,
                x11_dpi_scale: st.dpi_scale,
                ic_scale_factor: 1.0,
            });
            eprintln!(
                "cui_x11+wl live scale ok: phys={}x{} logical={}x{} wl_scale={} exact={:.2} x11_screen={}x{} xft_dpi={:.2} -> computed_scale={:.2}",
                out.width,
                out.height,
                out.logical_width,
                out.logical_height,
                out.scale,
                exact,
                st.screen_w,
                st.screen_h,
                st.dpi_scale,
                computed
            );
            if !sess.globals.xdg_output_mgr.is_null() {
                assert!(out.logical_width > 0 && out.logical_height > 0);
                assert!(exact > 0.5);
                if st.dpi_scale <= 0.5 && out.width == st.screen_w {
                    assert!((computed - exact).abs() < 1e-4);
                }
            }
        }
        crate::wl_session::destroy_session(&mut sess);
    }
    cui_x11::destroy_cui_x11(&mut st);
}
