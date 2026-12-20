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
    assert!(scene.logical_w >= 260 && scene.logical_h >= 90);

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
