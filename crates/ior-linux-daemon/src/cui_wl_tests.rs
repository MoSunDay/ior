//! Unit tests and non-intrusive live Wayland protocol probe for `cui_wl` & `cui_wl_shm`.

use std::ptr;
use std::time::{Duration, Instant};

use crate::cui_wl::{self, CuiFrame, CuiPixelSource, CuiPlacement};
use crate::cui_wl_ops::resolve_damage_rects;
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
    assert_eq!(cui_wl_shm::align_pool_cap(1), 65_536);
    assert_eq!(cui_wl_shm::align_pool_cap(65_536), 65_536);
    assert_eq!(cui_wl_shm::align_pool_cap(65_537), 131_072);
    cui_wl_shm::destroy_double_buffer(&mut buf);
}

#[test]
fn shm_acquire_free_slot_retires_busy_buffers_safely_until_released() {
    let mut buf = cui_wl_shm::new_double_buffer();
    buf.slots[0].busy = true;
    buf.slots[1].busy = true;

    // When both primary slots are busy, acquire retires slot 0 instead of overwriting it.
    let idx = cui_wl_shm::acquire_free_slot_index(&mut buf);
    assert_eq!(idx, 0);
    assert!(
        !buf.slots[0].busy,
        "fresh replacement slot must be non-busy"
    );
    assert_eq!(buf.retired.len(), 1);
    assert!(buf.retired[0].busy);

    // Reaping while still busy preserves the pinned retired slot.
    cui_wl_shm::reap_retired(&mut buf);
    assert_eq!(buf.retired.len(), 1);

    // Once wl_buffer::release marks the retired slot idle, reap destroys & drops it.
    buf.retired[0].busy = false;
    cui_wl_shm::reap_retired(&mut buf);
    assert!(buf.retired.is_empty());

    // Repeated busy retirements are bounded (prevents unbounded growth).
    for _ in 0..8 {
        buf.slots[0].busy = true;
        buf.slots[1].busy = true;
        let _ = cui_wl_shm::acquire_free_slot_index(&mut buf);
    }
    assert!(buf.retired.len() <= 4);
    cui_wl_shm::destroy_double_buffer(&mut buf);
}

#[test]
fn cui_wl_unbound_presents_and_hide_are_safe_noops() {
    let mut st = cui_wl::new_cui_wl();
    let pixels = vec![0u8; 64 * 32 * 4];
    let frame = CuiFrame {
        pixels: CuiPixelSource::BgraBytes(&pixels),
        width_px: 64,
        height_px: 32,
        logical_w: 64,
        logical_h: 32,
        dirty_rects: &[],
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
fn write_slot_canvas_u32_handles_exact_pad_and_crop_and_damage_rects() {
    // 1) Exact 4x3 copy from u32 Canvas pixels into little-endian ARGB8888 slot.
    let mut backing = vec![0xAAu8; 4 * 3 * 4];
    let mut slot = cui_wl_shm::ShmSlot {
        buffer: ptr::null_mut(),
        pool: ptr::null_mut(),
        fd: -1,
        ptr: backing.as_mut_ptr(),
        pool_cap: 0,
        size_bytes: backing.len(),
        width: 4,
        height: 3,
        busy: false,
    };
    let exact: Vec<u32> = (0..12u32)
        .map(|i| 0xFF00_0000 | (i << 16) | (i << 8) | i)
        .collect();
    assert!(cui_wl_shm::write_slot_canvas_u32(&mut slot, &exact, 4, 3));
    for (i, chunk) in backing.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(*chunk, exact[i].to_le_bytes());
    }

    // 2) Pad smaller 2x2 source into 4x3 slot -> outer padding zeroed cleanly.
    let small: [u32; 4] = [0xFF11_2233, 0xFF44_5566, 0xFF77_8899, 0xFFAA_BBCC];
    assert!(cui_wl_shm::write_slot_canvas_u32(&mut slot, &small, 2, 2));
    assert_eq!(&backing[0..4], &small[0].to_le_bytes());
    assert_eq!(&backing[4..8], &small[1].to_le_bytes());
    assert_eq!(&backing[8..16], &[0u8; 8]);
    assert_eq!(&backing[16..20], &small[2].to_le_bytes());
    assert_eq!(&backing[20..24], &small[3].to_le_bytes());
    assert_eq!(&backing[24..48], &[0u8; 24]);

    // 3) Crop larger 5x4 source into 4x3 slot -> exact top-left 4x3 without stride drift.
    let large: Vec<u32> = (0..20u32).map(|i| 0xEE00_0000 | (i + 1)).collect();
    assert!(cui_wl_shm::write_slot_canvas_u32(&mut slot, &large, 5, 4));
    for y in 0..3usize {
        for x in 0..4usize {
            let off = (y * 4 + x) * 4;
            assert_eq!(&backing[off..off + 4], &large[y * 5 + x].to_le_bytes());
        }
    }
    // Clear synthetic heap pointer before Drop so `destroy_slot` does not munmap Vec memory.
    slot.ptr = ptr::null_mut();

    // 4) Damage rect resolution: partial rects on steady ver>=4, full rect on first/resize/ver<4.
    let partial = [[10, 20, 100, 40], [200, 10, 50, 50]];
    let (op, rects, n) = resolve_damage_rects(&partial, 300, 200, true, 4);
    assert_eq!((op, n), (9, 2));
    assert_eq!(rects[0], [10, 20, 100, 40]);
    assert_eq!(rects[1], [200, 10, 50, 50]);

    let (op_first, rects_first, n_first) = resolve_damage_rects(&partial, 300, 200, false, 4);
    assert_eq!((op_first, n_first), (9, 1));
    assert_eq!(rects_first[0], [0, 0, 300, 200]);

    let (op_v3, rects_v3, n_v3) = resolve_damage_rects(&partial, 300, 200, true, 3);
    assert_eq!((op_v3, n_v3), (2, 1));
    assert_eq!(rects_v3[0], [0, 0, 300, 200]);

    // Guard against the Wayland `wl_surface` opcode off-by-one (`set_opaque_region` == 4 vs
    // `set_input_region` == 5): sending the card rect to opcode 4 causes GLES compositors to
    // treat the 4 transparent rounded corners as opaque black.
    assert_eq!(crate::wl_proto::WL_SURFACE_SET_OPAQUE_REGION, 4);
    assert_eq!(crate::wl_proto::WL_SURFACE_SET_INPUT_REGION, 5);
    assert_ne!(
        crate::wl_proto::WL_SURFACE_SET_INPUT_REGION,
        crate::wl_proto::WL_SURFACE_SET_OPAQUE_REGION
    );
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
    // without mapping any visible window, verify persistent `wl_shm_pool` reuse
    // + in-place `wl_shm_pool::resize`, then tear down cleanly.
    let mut cui = cui_wl::new_cui_wl();
    unsafe { cui_wl::bind_from_session(&mut cui, sess.display, &sess.globals) };
    let ok = unsafe { cui_wl_shm::ensure_slot(cui.shm, &mut cui.shm_buf.slots[0], 64, 32) };
    assert!(ok, "live wl_shm_pool + wl_buffer allocation must succeed");
    let pool0 = cui.shm_buf.slots[0].pool;
    let fd0 = cui.shm_buf.slots[0].fd;
    let ptr0 = cui.shm_buf.slots[0].ptr;
    assert!(!pool0.is_null() && fd0 >= 0 && !ptr0.is_null());
    assert_eq!(cui.shm_buf.slots[0].pool_cap, 65_536);
    assert!(cui_wl_shm::write_slot_pixels(
        &mut cui.shm_buf.slots[0],
        &vec![0x80u8; 64 * 32 * 4]
    ));

    // Same-capacity resize (128x32 = 16 KiB <= 64 KiB) reuses pool/fd/ptr with 0 remaps.
    assert!(unsafe { cui_wl_shm::ensure_slot(cui.shm, &mut cui.shm_buf.slots[0], 128, 32) });
    assert_eq!(cui.shm_buf.slots[0].pool, pool0);
    assert_eq!(cui.shm_buf.slots[0].fd, fd0);
    assert_eq!(cui.shm_buf.slots[0].ptr, ptr0);
    assert_eq!(cui.shm_buf.slots[0].pool_cap, 65_536);

    // Growing resize (512x128 = 256 KiB > 64 KiB) grows existing pool in-place via wl_shm_pool::resize.
    assert!(unsafe { cui_wl_shm::ensure_slot(cui.shm, &mut cui.shm_buf.slots[0], 512, 128) });
    assert_eq!(cui.shm_buf.slots[0].pool, pool0);
    assert_eq!(cui.shm_buf.slots[0].fd, fd0);
    assert_eq!(cui.shm_buf.slots[0].pool_cap, 262_144);
    let ptr_grown = cui.shm_buf.slots[0].ptr;
    assert!(cui_wl_shm::write_slot_pixels(
        &mut cui.shm_buf.slots[0],
        &vec![0x40u8; 512 * 128 * 4]
    ));

    // Shrinking resize (300x64 = 76.8 KiB <= 256 KiB) reuses grown mapping with 0 syscalls.
    assert!(unsafe { cui_wl_shm::ensure_slot(cui.shm, &mut cui.shm_buf.slots[0], 300, 64) });
    assert_eq!(cui.shm_buf.slots[0].pool, pool0);
    assert_eq!(cui.shm_buf.slots[0].fd, fd0);
    assert_eq!(cui.shm_buf.slots[0].ptr, ptr_grown);
    assert_eq!(cui.shm_buf.slots[0].pool_cap, 262_144);

    // Direct u32 canvas write + reclaim_idle_slots must protect busy slot 0 while freeing idle slot 1.
    let u32_frame = vec![0xFF20_4060u32; 300 * 64];
    assert!(cui_wl_shm::write_slot_canvas_u32(
        &mut cui.shm_buf.slots[0],
        &u32_frame,
        300,
        64
    ));
    assert!(unsafe { cui_wl_shm::ensure_slot(cui.shm, &mut cui.shm_buf.slots[1], 128, 64) });
    cui.shm_buf.slots[0].busy = true;
    cui.shm_buf.slots[1].busy = false;
    assert_eq!(cui_wl_shm::reclaim_idle_slots(&mut cui.shm_buf), 1);
    assert!(
        cui.shm_buf.slots[0].busy
            && !cui.shm_buf.slots[0].pool.is_null()
            && cui.shm_buf.slots[0].fd >= 0,
        "busy SHM slot must never be destroyed by reclaim_idle_slots"
    );
    assert!(
        cui.shm_buf.slots[1].pool.is_null()
            && cui.shm_buf.slots[1].fd < 0
            && cui.shm_buf.slots[1].ptr.is_null(),
        "idle SHM slot must be cleanly reclaimed"
    );
    cui.shm_buf.slots[0].busy = false;
    assert_eq!(cui_wl_shm::reclaim_idle_slots(&mut cui.shm_buf), 1);
    assert!(cui.shm_buf.slots[0].pool.is_null() && cui.shm_buf.slots[0].fd < 0);

    assert_eq!(
        unsafe { crate::wl_proto::wl_display_get_error(sess.display) },
        0
    );

    let (w, h, scale) = wl_session::primary_output_metrics(&sess);
    assert!(w > 0 && h > 0 && scale >= 1);
    eprintln!(
        "cui_wl probe ok: mode={:?} panel_v1={} layer_shell={} output={}x{}@{}x shm_pool_reuse=ok",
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
