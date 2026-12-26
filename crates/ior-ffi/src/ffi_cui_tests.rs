use std::ffi::CStr;
use std::ptr;

use engine_core::dict::Dictionary;
use ior_config::{Config, UiRenderer, UiTheme};
use ior_cui::canvas::{encode_png, flatten_over_bg, Canvas};
use ior_cui::color::rgb8;
use ior_cui::layout::LayoutKind;

use crate::engine_state::{self, IorEngine};
use crate::ffi_cui::*;
use crate::ffi_host::{ior_host_key_event, ior_host_take_commit};
use crate::host_state::{ACT_COMMIT, ACT_UPDATE_UI};

fn test_dict() -> Dictionary {
    let tsv = "\
ni\t你\t9000
ni\t拟\t5000
ni\t妮\t4000
ni\t尼\t3000
ni\t泥\t2000
ni\t逆\t1500
ni\t腻\t1200
hao\t好\t9500
ni'hao\t你好\t9900
";
    Dictionary::from_tsv(tsv).expect("test dict")
}

fn boxed_engine(cfg: Config) -> *mut IorEngine {
    Box::into_raw(Box::new(engine_state::new_engine_with_user_config(
        cfg,
        test_dict(),
        None,
    )))
}

unsafe fn bytes_to_canvas(ptr: *const u8, w: u32, h: u32, lw: u32, lh: u32) -> Canvas {
    let n = (w as usize) * (h as usize);
    let slice = std::slice::from_raw_parts(ptr, n * 4);
    let mut pixels = Vec::with_capacity(n);
    for chunk in slice.as_chunks::<4>().0 {
        pixels.push(u32::from_le_bytes(*chunk));
    }
    Canvas {
        width: w,
        height: h,
        logical_w: lw,
        logical_h: lh,
        scale: (w as f32) / (lw.max(1) as f32),
        pixels,
    }
}

#[test]
fn null_engine_is_safe_for_every_cui_symbol() {
    unsafe {
        assert_eq!(ior_cui_is_enabled(ptr::null()), 0);
        assert_eq!(ior_cui_needs_animation(ptr::null()), 0);
        assert_eq!(ior_cui_animation_fps(ptr::null()), 60);
        assert_eq!(ior_cui_voice_dock_mode(ptr::null()), 1);
        assert_eq!(ior_cui_is_voice_mode(ptr::null()), 0);
        assert_eq!(ior_engine_audio_level_packed(ptr::null()), 0);
        assert_eq!(ior_cui_shadow_pad_x(), 0.0);
        assert_eq!(ior_cui_shadow_pad_top(), 0.0);
        assert_eq!(ior_cui_shadow_pad_bottom(), 0.0);
        assert!((ior_cui_user_scale(ptr::null()) - 1.0).abs() < 1e-6);
        let mut w = 99u32;
        let mut h = 99u32;
        let mut lw = 99u32;
        let mut lh = 99u32;
        assert!(ior_cui_render(
            ptr::null_mut(),
            2.0,
            1,
            1000,
            &mut w,
            &mut h,
            &mut lw,
            &mut lh
        )
        .is_null());
        assert_eq!((w, h, lw, lh), (0, 0, 0, 0));
        ior_cui_hide(ptr::null_mut());
        assert_eq!(ior_cui_pointer_move(ptr::null_mut(), 10.0, 10.0), 0);
        assert_eq!(ior_cui_pointer_leave(ptr::null_mut()), 0);
        assert_eq!(ior_cui_pointer_click(ptr::null_mut(), 10.0, 10.0), 0);
    }
}

#[test]
fn pinyin_render_hover_page_and_click_commit_via_cabi() {
    let eng = boxed_engine(Config::default());
    unsafe {
        assert_eq!(ior_cui_is_enabled(eng), 1);
        assert_eq!(ior_cui_is_voice_mode(eng), 0);

        // Type "ni" -> produces >= 7 candidates (2 pages at page_size=5).
        assert_ne!(
            ior_host_key_event(eng, b'n' as u32, 0, 0, 0) & ACT_UPDATE_UI,
            0
        );
        assert_ne!(
            ior_host_key_event(eng, b'i' as u32, 0, 0, 0) & ACT_UPDATE_UI,
            0
        );
        assert_eq!(
            ior_cui_needs_animation(eng),
            0,
            "static pinyin must not arm 60fps animation timer"
        );

        let (mut w, mut h, mut lw, mut lh) = (0, 0, 0, 0);
        let ptr1 = ior_cui_render(eng, 2.0, 1, 1_000, &mut w, &mut h, &mut lw, &mut lh);
        assert!(!ptr1.is_null());
        assert_eq!(w, lw * 2);
        assert_eq!(h, lh * 2);

        // Verify non-empty rendered pixels & dump E2E PNG straight from C ABI bytes.
        let canvas = bytes_to_canvas(ptr1, w, h, lw, lh);
        let opaque_px = canvas.pixels.iter().filter(|&&p| (p >> 24) > 200).count();
        assert!(opaque_px > 5_000, "rendered card pixels={opaque_px}");
        if let Ok(path) = std::env::var("IOR_CUI_DUMP_FFI_CAND") {
            let png = encode_png(&flatten_over_bg(&canvas, rgb8(26, 32, 48)));
            std::fs::write(path, png).expect("write ffi e2e candidate png");
        }

        // Second render with identical parameters hits static cache.
        let ptr2 = ior_cui_render(eng, 2.0, 1, 1_016, &mut w, &mut h, &mut lw, &mut lh);
        assert_eq!(ptr1, ptr2);

        // Locate candidate #1 ("拟") and pager Next button from laid-out scene.
        let (cand1_xy, next_xy) = {
            let e = &*eng;
            let LayoutKind::Candidate(ref cand) = e.cui.scene.kind else {
                panic!("expected candidate scene");
            };
            let c1 = cand.items[1].pill;
            let nxt = cand.next_rect.expect("multi-page next button");
            (
                (c1.x + c1.w * 0.5, c1.y + c1.h * 0.5),
                (nxt.x + nxt.w * 0.5, nxt.y + nxt.h * 0.5),
            )
        };

        // Hover candidate #1 -> dirty repaint requested; moving inside same pill -> 0.
        assert_eq!(ior_cui_pointer_move(eng, cand1_xy.0, cand1_xy.1), 1);
        assert_eq!(ior_cui_pointer_move(eng, cand1_xy.0 + 1.0, cand1_xy.1), 0);
        assert_eq!(ior_cui_pointer_leave(eng), 1);
        assert_eq!(ior_cui_pointer_leave(eng), 0);

        // Click page Next -> page advances to 2, then Prev -> back to 1.
        let act_next = ior_cui_pointer_click(eng, next_xy.0, next_xy.1);
        assert_ne!(act_next & ACT_UPDATE_UI, 0);
        assert_eq!(engine_state::page_info(&*eng) >> 16, 2);

        // Re-render page 2, locate Prev button, click Prev.
        let _ = ior_cui_render(eng, 2.0, 1, 1_032, &mut w, &mut h, &mut lw, &mut lh);
        let prev_xy = {
            let e = &*eng;
            let LayoutKind::Candidate(ref cand) = e.cui.scene.kind else {
                panic!("expected candidate scene");
            };
            let p = cand.prev_rect.expect("prev button");
            (p.x + p.w * 0.5, p.y + p.h * 0.5)
        };
        let _ = ior_cui_pointer_click(eng, prev_xy.0, prev_xy.1);
        assert_eq!(engine_state::page_info(&*eng) >> 16, 1);

        // Re-render page 1 and click candidate #1 ("拟") -> commits "拟".
        let _ = ior_cui_render(eng, 2.0, 1, 1_048, &mut w, &mut h, &mut lw, &mut lh);
        let act_sel = ior_cui_pointer_click(eng, cand1_xy.0, cand1_xy.1);
        assert_ne!(act_sel & ACT_COMMIT, 0);
        let committed = CStr::from_ptr(ior_host_take_commit(eng))
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(committed, "拟");

        // Panel is now hidden -> render returns NULL.
        ior_cui_hide(eng);
        let ptr_hidden = ior_cui_render(eng, 2.0, 1, 1_064, &mut w, &mut h, &mut lw, &mut lh);
        assert!(ptr_hidden.is_null());
        drop(Box::from_raw(eng));
    }
}

#[test]
fn theme_and_native_renderer_config_controls_are_honored() {
    let mut cfg = Config::default();
    cfg.ui.renderer = UiRenderer::Native;
    cfg.ui.theme = UiTheme::Light;
    let eng_native = boxed_engine(cfg);
    unsafe {
        assert_eq!(ior_cui_is_enabled(eng_native), 0);
        drop(Box::from_raw(eng_native));
    }

    let mut cfg_light = Config::default();
    cfg_light.ui.theme = UiTheme::Light;
    let eng_light = boxed_engine(cfg_light);
    let mut cfg_dark = Config::default();
    cfg_dark.ui.theme = UiTheme::Dark;
    let eng_dark = boxed_engine(cfg_dark);
    unsafe {
        let _ = ior_host_key_event(eng_light, b'n' as u32, 0, 0, 0);
        let _ = ior_host_key_event(eng_dark, b'n' as u32, 0, 0, 0);
        let (mut w1, mut h1, mut lw1, mut lh1) = (0, 0, 0, 0);
        let (mut w2, mut h2, mut lw2, mut lh2) = (0, 0, 0, 0);
        let p_light = ior_cui_render(
            eng_light, 1.0, 1, 1000, &mut w1, &mut h1, &mut lw1, &mut lh1,
        );
        let p_dark = ior_cui_render(eng_dark, 1.0, 0, 1000, &mut w2, &mut h2, &mut lw2, &mut lh2);
        let c_light = bytes_to_canvas(p_light, w1, h1, lw1, lh1);
        let c_dark = bytes_to_canvas(p_dark, w2, h2, lw2, lh2);
        // Light theme card center pixel has much higher luminance than dark theme card center.
        let mid_l = c_light.pixels[(h1 / 2 * w1 + w1 / 2) as usize];
        let mid_d = c_dark.pixels[(h2 / 2 * w2 + w2 / 2) as usize];
        let luma = |px: u32| ((px >> 16) & 0xFF) + ((px >> 8) & 0xFF) + (px & 0xFF);
        assert!(
            luma(mid_l) > luma(mid_d) + 300,
            "light luma {} must exceed dark luma {}",
            luma(mid_l),
            luma(mid_d)
        );
        drop(Box::from_raw(eng_light));
        drop(Box::from_raw(eng_dark));
    }
}

#[test]
fn user_scale_scales_logical_dims_preserves_wayland_integer_divisibility_and_hit_testing() {
    for (pct, disp_scale) in [
        (75u32, 1.0f64),
        (125, 2.0),
        (150, 2.0),
        (200, 2.0),
        (125, 1.5),
    ] {
        let mut cfg = Config::default();
        cfg.ui.scale_percent = pct;
        let eng = boxed_engine(cfg);
        unsafe {
            assert!((ior_cui_user_scale(eng) - (pct as f32 / 100.0)).abs() < 1e-4);
            let _ = ior_host_key_event(eng, b'n' as u32, 0, 0, 0);
            let _ = ior_host_key_event(eng, b'i' as u32, 0, 0, 0);
            let (mut w, mut h, mut lw, mut lh) = (0, 0, 0, 0);
            let ptr = ior_cui_render(eng, disp_scale, 1, 1000, &mut w, &mut h, &mut lw, &mut lh);
            assert!(!ptr.is_null());
            assert!(w > 0 && h > 0 && lw > 0 && lh > 0);
            // Critical Wayland protocol invariant: physical pixels MUST be an exact
            // integer multiple (1x, 2x, or 3x) of logical dimensions.
            assert_eq!(w % lw, 0, "pct={pct} disp={disp_scale}: w={w} lw={lw}");
            assert_eq!(h % lh, 0, "pct={pct} disp={disp_scale}: h={h} lh={lh}");
            assert_eq!(w / lw, h / lh, "aspect backing scale mismatch");

            // At 150% user scale, clicking candidate #1 in scaled logical surface
            // coordinates must map back accurately and commit "拟".
            if pct == 150 {
                let (cx, cy) = {
                    let e = &*eng;
                    let LayoutKind::Candidate(ref cand) = e.cui.scene.kind else {
                        panic!("expected candidate scene");
                    };
                    let p = cand.items[1].pill;
                    ((p.x + p.w * 0.5) * 1.5, (p.y + p.h * 0.5) * 1.5)
                };
                assert_eq!(ior_cui_pointer_move(eng, cx, cy), 1);
                let act = ior_cui_pointer_click(eng, cx, cy);
                assert_ne!(act & ACT_COMMIT, 0);
                let committed = CStr::from_ptr(ior_host_take_commit(eng))
                    .to_str()
                    .unwrap()
                    .to_string();
                assert_eq!(committed, "拟");
            }
            drop(Box::from_raw(eng));
        }
    }
}

#[test]
fn render_exact_preserves_fractional_x11_physical_size_and_cache_isolation() {
    let eng = boxed_engine(Config::default());
    unsafe {
        let _ = ior_host_key_event(eng, b'n' as u32, 0, 0, 0);
        let _ = ior_host_key_event(eng, b'i' as u32, 0, 0, 0);

        let (mut w2, mut h2, mut lw2, mut lh2) = (0, 0, 0, 0);
        let p2 = ior_cui_render(eng, 2.0, 1, 1000, &mut w2, &mut h2, &mut lw2, &mut lh2);
        assert!(!p2.is_null());
        assert_eq!((w2, h2), (lw2 * 2, lh2 * 2));

        // Switch to XWayland 1.5x fractional pixel scale on the exact same frame.
        let (mut w15, mut h15, mut lw15, mut lh15) = (0, 0, 0, 0);
        let p15 = ior_cui_render_exact(eng, 1.5, 1, 1016, &mut w15, &mut h15, &mut lw15, &mut lh15);
        assert!(!p15.is_null());
        assert_eq!((lw15, lh15), (lw2, lh2));
        assert_eq!(w15, ((lw15 as f32) * 1.5).round() as u32);
        assert_eq!(h15, ((lh15 as f32) * 1.5).round() as u32);

        // Switching back to 2.0x Wayland restores full 2x backing buffer.
        let (mut w2b, mut h2b, mut lw2b, mut lh2b) = (0, 0, 0, 0);
        let p2b = ior_cui_render(eng, 2.0, 1, 1032, &mut w2b, &mut h2b, &mut lw2b, &mut lh2b);
        assert!(!p2b.is_null());
        assert_eq!((w2b, h2b, lw2b, lh2b), (w2, h2, lw2, lh2));
        drop(Box::from_raw(eng));
    }
}

#[test]
fn rendered_frame_generation_deduplicates_static_hits_and_advances_on_changes() {
    let mut eng = engine_state::new_engine_with_user_config(Config::default(), test_dict(), None);
    unsafe {
        let _ = ior_host_key_event(&mut eng, b'n' as u32, 0, 0, 0);
        let _ = ior_host_key_event(&mut eng, b'i' as u32, 0, 0, 0);
    }

    let d1 = crate::cui_bridge::render_frame(&mut eng, 2.0, true, 1000);
    assert!(d1.generation > 0);
    let d2 = crate::cui_bridge::render_frame(&mut eng, 2.0, true, 1016);
    assert_eq!(
        d1.generation, d2.generation,
        "identical static render must keep same generation to skip SHM commits"
    );

    unsafe {
        let _ = ior_host_key_event(&mut eng, b'h' as u32, 0, 0, 0);
    }
    let d3 = crate::cui_bridge::render_frame(&mut eng, 2.0, true, 1032);
    assert!(
        d3.generation > d2.generation,
        "new candidate state must advance generation"
    );
}
