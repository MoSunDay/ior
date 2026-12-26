use crate::canvas::{encode_png, flatten_over_bg, new_canvas, rect};
use crate::color::{rgb8, rgba8};
use crate::layout::{compute_layout, hit_test, LayoutKind};
use crate::model::{CandidateModel, CuiFrameInput, CuiPanelModel, HitTarget};
use crate::render::render_scene;
use crate::sdf::{
    draw_chevron, draw_faded_divider, draw_glass_card, fill_circle, fill_rounded_rect_diag,
    GlassCardStyle,
};
use crate::text::{
    draw_line, has_native_font_backend, measure_line, normalize_inline_text, text_style,
    wrap_text_lines, FontWeight,
};
use crate::theme::ThemeMode;

fn sample_candidate_model() -> CandidateModel {
    CandidateModel {
        preedit: "ni'hao'shi'jie".into(),
        aux: String::new(),
        candidates: vec![
            "你好世界".into(),
            "你好".into(),
            "拟好".into(),
            "妮浩".into(),
            "尼豪".into(),
        ],
        page_current: 1,
        page_total: 5,
        delete_mode: false,
        pin_mode: false,
        full_width: false,
        ascii_mode: false,
    }
}

#[test]
fn renders_liquid_glass_cards_and_encodes_valid_png() {
    let mut canvas = new_canvas(460, 170, 2.0);
    let dark_card = GlassCardStyle {
        radius: 16.0,
        fill_top: rgba8(26, 30, 44, 232),
        fill_bottom: rgba8(16, 18, 28, 238),
        sheen_top: rgba8(255, 255, 255, 22),
        border_top: rgba8(255, 255, 255, 62),
        border_bottom: rgba8(255, 255, 255, 18),
        shadow_color: rgba8(0, 0, 0, 130),
        shadow_blur: 18.0,
        shadow_offset_y: 8.0,
        ambient_glow: Some(rgba8(99, 102, 241, 42)),
    };
    draw_glass_card(&mut canvas, rect(22.0, 22.0, 200.0, 118.0), &dark_card);
    fill_rounded_rect_diag(
        &mut canvas,
        rect(38.0, 40.0, 88.0, 28.0),
        9.0,
        rgba8(79, 126, 255, 245),
        rgba8(139, 92, 246, 245),
    );
    draw_faded_divider(&mut canvas, 38.0, 82.0, 168.0, rgba8(255, 255, 255, 36));
    fill_circle(&mut canvas, 52.0, 108.0, 10.0, rgba8(56, 189, 248, 240));
    draw_chevron(
        &mut canvas,
        182.0,
        108.0,
        10.0,
        true,
        rgba8(226, 232, 240, 200),
    );
    draw_chevron(
        &mut canvas,
        198.0,
        108.0,
        10.0,
        false,
        rgba8(226, 232, 240, 200),
    );
    let png = encode_png(&flatten_over_bg(&canvas, rgb8(190, 202, 224)));
    assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
}

#[test]
fn text_wrapping_and_cjk_measurement_are_consistent() {
    assert_eq!(
        normalize_inline_text("  你好\n\t  世界  Rust  "),
        "你好 世界 Rust"
    );
    let wrapped = wrap_text_lines(
        "这是一段用于验证中文与English混排自动换行的长语音听写内容，确保尾行保持最新文字。",
        24,
        6,
        2,
        true,
    );
    assert_eq!(wrapped.len(), 2);
    assert!(wrapped[0].starts_with('…'));

    let st = text_style(15.0, FontWeight::Regular, rgb8(255, 255, 255));
    let s1 = measure_line("你好", st);
    let s2 = measure_line("你好世界 ior CUI", st);
    assert!(s2.width > s1.width);
    let mut canvas = new_canvas(320, 80, 1.0);
    let drawn = draw_line(&mut canvas, 12.0, 12.0, "测试文本", st);
    assert!(drawn.width > 0.0);
    let _ = has_native_font_backend();
}

#[test]
fn candidate_layout_hit_testing_and_visual_themes() {
    let model = CuiPanelModel::Candidate(sample_candidate_model());
    let scene = compute_layout(&model);
    assert!(scene.logical_w >= 260 && scene.logical_h >= 64);
    assert_eq!(scene.card_rect.x, 0.0);
    assert_eq!(scene.card_rect.y, 0.0);
    assert_eq!(scene.card_rect.w as u32, scene.logical_w);
    assert_eq!(scene.card_rect.h as u32, scene.logical_h);

    let LayoutKind::Candidate(ref cand) = scene.kind else {
        panic!("expected candidate scene");
    };
    assert_eq!(cand.items.len(), 5);

    // Hit test every candidate capsule center & pager chevrons.
    for (idx, item) in cand.items.iter().enumerate() {
        let cx = item.pill.x + item.pill.w * 0.5;
        let cy = item.pill.y + item.pill.h * 0.5;
        assert_eq!(hit_test(&scene, cx, cy), HitTarget::Candidate(idx as u32));
    }
    let prev = cand.prev_rect.expect("prev button");
    let next = cand.next_rect.expect("next button");
    assert_eq!(
        hit_test(&scene, prev.x + prev.w * 0.5, prev.y + prev.h * 0.5),
        HitTarget::PagePrev
    );
    assert_eq!(
        hit_test(&scene, next.x + next.w * 0.5, next.y + next.h * 0.5),
        HitTarget::PageNext
    );
    assert_eq!(hit_test(&scene, 1.0, 1.0), HitTarget::None);

    // Render Dark Glass candidate panel (with hover on candidate #2).
    let mut canvas = new_canvas(1, 1, 2.0);
    render_scene(
        &mut canvas,
        &scene,
        &CuiFrameInput {
            theme: ThemeMode::Dark,
            opacity: 0.92,
            scale: 2.0,
            hovered: HitTarget::Candidate(1),
            ..CuiFrameInput::default()
        },
    );
    // Rounded 12px card keeps all 4 outer corners 100% transparent (zero black shadow),
    // with clean crisp card body (no reliance on compositor backdrop blur).
    let (w, h) = (canvas.width as usize, canvas.height as usize);
    for (label, idx) in [
        ("top-left", 0usize),
        ("top-right", w - 1),
        ("bottom-left", (h - 1) * w),
        ("bottom-right", h * w - 1),
    ] {
        assert_eq!(
            (canvas.pixels[idx] >> 24) & 0xFF,
            0,
            "{label} corner must be 100% transparent"
        );
    }
    let inner_a = (canvas.pixels[(24 * canvas.width + canvas.width - 12) as usize] >> 24) & 0xFF;
    assert!(
        inner_a >= 210,
        "rounded non-blurred card body should be crisp and opaque, got alpha={inner_a}"
    );
    let dark_png = encode_png(&flatten_over_bg(&canvas, rgb8(30, 38, 56)));
    assert!(dark_png.len() > 20_000);
    if let Ok(path) = std::env::var("IOR_CUI_DUMP_CAND_DARK") {
        std::fs::write(path, &dark_png).expect("write cand dark");
    }

    // Render Light Glass candidate panel.
    render_scene(
        &mut canvas,
        &scene,
        &CuiFrameInput {
            theme: ThemeMode::Light,
            opacity: 0.94,
            scale: 2.0,
            hovered: HitTarget::None,
            ..CuiFrameInput::default()
        },
    );
    let light_png = encode_png(&flatten_over_bg(&canvas, rgb8(210, 220, 236)));
    if let Ok(path) = std::env::var("IOR_CUI_DUMP_CAND_LIGHT") {
        std::fs::write(path, &light_png).expect("write cand light");
    }

    // Render Delete-mode candidate panel.
    let mut del_m = sample_candidate_model();
    del_m.delete_mode = true;
    del_m.aux = "点击要删除的自造词（Esc 退出）".into();
    let del_scene = compute_layout(&CuiPanelModel::Candidate(del_m));
    render_scene(
        &mut canvas,
        &del_scene,
        &CuiFrameInput {
            theme: ThemeMode::Dark,
            opacity: 0.92,
            scale: 2.0,
            hovered: HitTarget::Candidate(0),
            ..CuiFrameInput::default()
        },
    );
    let del_png = encode_png(&flatten_over_bg(&canvas, rgb8(24, 28, 40)));
    if let Ok(path) = std::env::var("IOR_CUI_DUMP_CAND_DEL") {
        std::fs::write(path, &del_png).expect("write cand del");
    }
}

#[test]
fn glyph_cache_reuses_mask_across_colors_and_enforces_caps() {
    use crate::text::{clear_caches, TextSize};
    use crate::text_glyph_cache::{
        cache_stats, glyph_font_key, insert_and_blit, is_cacheable_text, GlyphCacheStats,
        GlyphRunMask, MAX_CACHED_TEXT_BYTES, MAX_CACHE_ENTRIES, MAX_CACHE_MASK_BYTES,
    };

    let r = text_style(15.0, FontWeight::Regular, rgb8(255, 255, 255));
    let m = text_style(15.0, FontWeight::Medium, rgb8(255, 255, 255));
    let sb = text_style(15.0, FontWeight::SemiBold, rgb8(255, 255, 255));
    let b = text_style(15.0, FontWeight::Bold, rgb8(255, 255, 255));
    assert_eq!(glyph_font_key(r, 2.0), glyph_font_key(m, 2.0));
    assert_eq!(glyph_font_key(sb, 2.0), glyph_font_key(b, 2.0));
    assert_ne!(glyph_font_key(r, 2.0), glyph_font_key(sb, 2.0));
    assert!(is_cacheable_text("今天天气不错"));
    assert!(!is_cacheable_text(""));
    assert!(!is_cacheable_text(&"a".repeat(MAX_CACHED_TEXT_BYTES + 1)));
    assert!(!is_cacheable_text("🔥测试"));

    clear_caches();
    let mut c_red = new_canvas(240, 64, 2.0);
    let mut c_blue = new_canvas(240, 64, 2.0);
    let mut c_green = new_canvas(240, 64, 2.0);

    let s_red = draw_line(
        &mut c_red,
        10.0,
        12.0,
        "你好123",
        text_style(15.0, FontWeight::Regular, rgb8(240, 40, 40)),
    );
    let after_first = cache_stats();
    let s_blue = draw_line(
        &mut c_blue,
        10.0,
        12.0,
        "你好123",
        text_style(15.0, FontWeight::Medium, rgb8(30, 120, 250)),
    );
    let s_green = draw_line(
        &mut c_green,
        10.0,
        12.0,
        "你好123",
        text_style(15.0, FontWeight::Regular, rgba8(40, 220, 90, 140)),
    );
    assert_eq!(s_red, s_blue);
    assert_eq!(s_red, s_green);
    assert_eq!(after_first.entries, cache_stats().entries);

    let mut red_lit = 0usize;
    let mut max_green_a = 0u32;
    for (&pr, (&pb, &pg)) in c_red
        .pixels
        .iter()
        .zip(c_blue.pixels.iter().zip(c_green.pixels.iter()))
    {
        let ar = (pr >> 24) & 0xFF;
        let ab = (pb >> 24) & 0xFF;
        assert_eq!(ar, ab, "alpha footprint must match across color tints");
        if ar > 180 {
            assert!(((pr >> 16) & 0xFF) > (pr & 0xFF) + 80);
            assert!((pb & 0xFF) > ((pb >> 16) & 0xFF) + 80);
            red_lit += 1;
        }
        max_green_a = max_green_a.max((pg >> 24) & 0xFF);
    }
    assert!(red_lit > 100);
    assert!(max_green_a > 40 && max_green_a <= 145);

    // Capacity (entry count + byte cap) and clear_caches() verification.
    clear_caches();
    assert_eq!(cache_stats(), GlyphCacheStats::default());
    let mut scratch = new_canvas(64, 32, 1.0);
    let st = text_style(14.0, FontWeight::Regular, rgb8(255, 255, 255));
    for i in 0..320usize {
        let mask = GlyphRunMask {
            size: TextSize {
                width: 16.0,
                height: 16.0,
            },
            off_x: 0,
            off_y: 0,
            width: 8,
            height: 8,
            alpha: vec![200u8; 64],
        };
        insert_and_blit(&mut scratch, 0.0, 0.0, &format!("k{i}"), st, mask);
    }
    assert!(cache_stats().entries <= MAX_CACHE_ENTRIES);
    assert!(cache_stats().mask_bytes <= MAX_CACHE_MASK_BYTES);
    for i in 0..120usize {
        let mask = GlyphRunMask {
            size: TextSize {
                width: 64.0,
                height: 32.0,
            },
            off_x: 0,
            off_y: 0,
            width: 64,
            height: 128,
            alpha: vec![128u8; 8192],
        };
        insert_and_blit(&mut scratch, 0.0, 0.0, &format!("big{i}"), st, mask);
    }
    assert!(cache_stats().entries <= MAX_CACHE_ENTRIES);
    assert!(cache_stats().mask_bytes <= MAX_CACHE_MASK_BYTES);
    clear_caches();
    assert_eq!(cache_stats(), GlyphCacheStats::default());
}

#[cfg(target_os = "linux")]
#[test]
fn unified_pango_weights_never_map_third_medium_cjk_ttc() {
    use std::time::Instant;

    let mut canvas = new_canvas(480, 120, 2.0);
    for w in [
        FontWeight::Regular,
        FontWeight::Medium,
        FontWeight::SemiBold,
        FontWeight::Bold,
    ] {
        draw_line(
            &mut canvas,
            8.0,
            8.0,
            "液态玻璃测试",
            text_style(15.0, w, rgb8(255, 255, 255)),
        );
    }
    if let Ok(maps) = std::fs::read_to_string("/proc/self/maps") {
        assert!(
            !maps.contains("NotoSansCJK-Medium"),
            "unified 400/700 weight mapping must not map NotoSansCJK-Medium.ttc"
        );
    }

    // Measure 13-string candidate text pass: cold (uncached Pango) vs warm alpha-mask cache.
    let samples: [(&str, f32, FontWeight, bool); 13] = [
        ("jin'tian'tian'qi'bu'cuo", 15.0, FontWeight::SemiBold, false),
        ("中", 11.0, FontWeight::SemiBold, false),
        ("1", 11.5, FontWeight::SemiBold, true),
        ("今天天气不错", 15.0, FontWeight::Medium, false),
        ("2", 11.5, FontWeight::SemiBold, true),
        ("今天天气", 15.0, FontWeight::Regular, false),
        ("3", 11.5, FontWeight::SemiBold, true),
        ("今天", 15.0, FontWeight::Regular, false),
        ("4", 11.5, FontWeight::SemiBold, true),
        ("今", 15.0, FontWeight::Regular, false),
        ("5", 11.5, FontWeight::SemiBold, true),
        ("金", 15.0, FontWeight::Regular, false),
        ("1/8", 11.5, FontWeight::Medium, true),
    ];
    let draw_pass = |c: &mut crate::canvas::Canvas| {
        crate::text::with_text_frame(c, |c| {
            for (i, &(txt, sz, wt, mono)) in samples.iter().enumerate() {
                let mut st = text_style(sz, wt, rgb8(240, 245, 255));
                st.mono_digits = mono;
                draw_line(c, 12.0 + (i as f32) * 32.0, 20.0, txt, st);
            }
        });
    };

    let t_cold = Instant::now();
    for _ in 0..10 {
        crate::text::clear_caches();
        draw_pass(&mut canvas);
    }
    let cold_us = t_cold.elapsed().as_secs_f64() * 1e6 / 10.0;

    // Warm cache once, then measure cached blit pass.
    draw_pass(&mut canvas);
    let t_warm = Instant::now();
    for _ in 0..50 {
        draw_pass(&mut canvas);
    }
    let warm_us = t_warm.elapsed().as_secs_f64() * 1e6 / 50.0;
    eprintln!(
        "glyph_cache_bench (13 cand strings @2x): cold_pango={cold_us:.1} us, cached_blit={warm_us:.1} us, speedup={:.1}x",
        cold_us / warm_us.max(0.1)
    );
    assert!(
        warm_us < cold_us,
        "cached glyph-run blit ({warm_us:.1} us) must beat cold Pango ({cold_us:.1} us)"
    );
}
