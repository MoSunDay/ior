//! Unit tests and non-intrusive live Wayland protocol probe for `cui_wl` & `cui_wl_shm`.

use std::ptr;
use std::time::{Duration, Instant};

use crate::cui_wl::{self, CuiFrame, CuiPlacement};
use crate::cui_wl_shm;
use crate::sys_ffi::{poll, PollFd, POLLIN};
use crate::wl_session;

#[test]
fn compute_surface_scale_handles_hidpi_and_non_divisible_fallback() {
    assert_eq!(
        cui_wl::compute_surface_scale(320, 64, 320, 64),
        (1, 320, 64)
    );
    assert_eq!(
        cui_wl::compute_surface_scale(640, 128, 320, 64),
        (2, 320, 64)
    );
    assert_eq!(
        cui_wl::compute_surface_scale(960, 192, 320, 64),
        (3, 320, 64)
    );
    // Odd physical height cannot divide evenly by scale=2 -> safe fallback to 1x.
    assert_eq!(
        cui_wl::compute_surface_scale(640, 127, 320, 64),
        (1, 640, 127)
    );
    // Clamped to max 3x even for oversized physical buffers.
    assert_eq!(
        cui_wl::compute_surface_scale(1200, 300, 200, 50),
        (3, 400, 100)
    );
}

#[test]
fn shm_double_buffer_rotates_slots_and_guards_unbound_state() {
    let mut buf = cui_wl_shm::new_double_buffer();
    assert_eq!(cui_wl_shm::select_free_slot_index(&buf), 0);

    buf.slots[0].busy = true;
    assert_eq!(cui_wl_shm::select_free_slot_index(&buf), 1);

    buf.slots[1].busy = true;
    assert_eq!(cui_wl_shm::select_free_slot_index(&buf), 0);

    buf.slots[0].busy = false;
    assert_eq!(cui_wl_shm::select_free_slot_index(&buf), 0);

    // Null shm proxy is rejected safely without leaking or crashing.
    assert!(!unsafe { cui_wl_shm::ensure_slot(ptr::null_mut(), &mut buf.slots[0], 64, 32) });
    assert!(!cui_wl_shm::write_slot_pixels(
        &mut buf.slots[0],
        &[0u8; 16]
    ));
    cui_wl_shm::destroy_double_buffer(&mut buf);
}

#[test]
fn cui_wl_unbound_presents_and_hide_are_safe_noops() {
    let mut st = cui_wl::new_cui_wl();
    let pixels = vec![0u8; 64 * 32 * 4];
    let frame = CuiFrame {
        pixels: &pixels,
        width_px: 64,
        height_px: 32,
        logical_w: 64,
        logical_h: 32,
    };
    let p = CuiPlacement::default();
    assert!(!cui_wl::present_panel_v1(&mut st, frame, p));
    assert!(!unsafe { cui_wl::present_popup_v2(&mut st, ptr::null_mut(), frame, p) });
    assert!(!cui_wl::present_layer_shell(&mut st, frame, p));
    cui_wl::hide_cui_wl(&mut st);
    assert!(cui_wl::drain_pointer_events(&mut st).is_empty());
    cui_wl::destroy_cui_wl(&mut st);
}

#[test]
fn live_wayland_non_intrusive_globals_and_shm_probe() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return; // Headless CI without compositor: skip cleanly.
    }
    let Ok(mut sess) = wl_session::connect_wayland_probe() else {
        return;
    };
    let Some(fd) = wl_session::display_fd(&sess) else {
        return;
    };
    // Purely asynchronous poll loop (ZERO `wl_display_roundtrip`!) waiting for
    // bootstrap sync to complete discovery of compositor globals.
    let deadline = Instant::now() + Duration::from_millis(800);
    while !sess.negotiated && Instant::now() < deadline {
        let mut pfd = PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        };
        let r = unsafe { poll(&mut pfd, 1, 50) };
        if r > 0 {
            assert!(wl_session::dispatch_wayland_fd(&mut sess));
        }
    }
    assert!(
        sess.negotiated,
        "async bootstrap sync should finish < 800ms"
    );
    assert!(!sess.globals.compositor.is_null());
    assert!(!sess.globals.shm.is_null());

    // Allocate & fill a real 64x32 ARGB8888 SHM buffer on the live compositor
    // without mapping any visible window, then tear down cleanly.
    let mut cui = cui_wl::new_cui_wl();
    unsafe { cui_wl::bind_from_session(&mut cui, sess.display, &sess.globals) };
    let ok = unsafe { cui_wl_shm::ensure_slot(cui.shm, &mut cui.shm_buf.slots[0], 64, 32) };
    assert!(ok, "live wl_shm_pool + wl_buffer allocation must succeed");
    assert!(cui_wl_shm::write_slot_pixels(
        &mut cui.shm_buf.slots[0],
        &vec![0x80u8; 64 * 32 * 4]
    ));
    let (w, h, scale) = wl_session::primary_output_metrics(&sess);
    assert!(w > 0 && h > 0 && scale >= 1);
    eprintln!(
        "cui_wl probe ok: mode={:?} panel_v1={} layer_shell={} output={}x{}@{}x shm_slot=64x32",
        sess.mode,
        sess.globals.panel_v1_name.is_some(),
        !sess.globals.layer_shell_v1.is_null(),
        w,
        h,
        scale
    );

    // Destroy CUI objects strictly before disconnecting `WlSession`.
    cui_wl::destroy_cui_wl(&mut cui);
    wl_session::destroy_session(&mut sess);
}
