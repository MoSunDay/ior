//! Round-2 regression and visual verification tests covering all `07-1` core
//! CUI bugfixes (palette-morph cache invalidation, true `fade_alpha`, distinct
//! hover/active candidate pills, Light-mode Siri wave contrast, and overflow
//! clamping for long preedit, candidates, and voice hint chips).

use crate::canvas::{encode_png, flatten_over_bg, new_canvas};
use crate::color::rgb8;
use crate::layout::{compute_layout, LayoutKind};
use crate::model::{
    AudioEnergy, CandidateModel, CuiFrameInput, CuiPanelModel, HitTarget, VoiceBlock,
    VoiceCardModel,
};
use crate::render::render_scene;
use crate::render_cache::{render_scene_cached, RenderCache};
use crate::theme::{lerp_siri_palette, siri_palette_for, SiriPhase, ThemeMode};

fn sample_voice_model(phase: SiriPhase) -> CuiPanelModel {
    CuiPanelModel::Voice(VoiceCardModel {
        phase,
        badge: "录音中 · 润色已武装".into(),
        hints: vec![
            "Ctrl+` 上屏".into(),
            "Ctrl+1 取消润色".into(),
            "Esc 取消".into(),
        ],
        blocks: vec![VoiceBlock {
            label: "润色：".into(),
            body: "浅色瓷白液态玻璃下的 Siri 丝带声纹与流体光球同样鲜明清晰。".into(),
            max_lines: 3,
            keep_tail: true,
            primary: true,
        }],
        siri_orb: true,
        is_error: false,
    })
}

fn sample_energy() -> AudioEnergy {
    AudioEnergy {
        rms: 0.72,
        peak: 0.88,
        bands: [0.68, 0.82, 0.76, 0.58],
        voiced: true,
        is_tts: false,
    }
}

#[test]
fn palette_crossfade_invalidates_static_cache_and_completes_smoothly() {
    let model = sample_voice_model(SiriPhase::OcTts);
    let scene = compute_layout(&model);
    let mut cache = RenderCache::default();
    let mut c_start = new_canvas(1, 1, 1.0);
    let mut c_end = new_canvas(1, 1, 1.0);

    let p_a = siri_palette_for(SiriPhase::OcSpeaking, true);
    let p_b = siri_palette_for(SiriPhase::OcTts, true);
    let mid_pal = lerp_siri_palette(p_a, p_b, 0.15);

    let inp_start = CuiFrameInput {
        theme: ThemeMode::Dark,
        opacity: 0.94,
        scale: 1.0,
        time_sec: 1.0,
        energy: sample_energy(),
        hovered: HitTarget::None,
        fade_alpha: 1.0,
        siri_palette_override: Some(mid_pal),
    };
    render_scene_cached(&mut cache, &mut c_start, &scene, &inp_start);

    // Final settled frame (`siri_palette_override: None`) MUST repaint static badge/glow.
    let inp_end = CuiFrameInput {
        siri_palette_override: None,
        ..inp_start
    };
    render_scene_cached(&mut cache, &mut c_end, &scene, &inp_end);

    let LayoutKind::Voice(ref v) = scene.kind else {
        panic!("expected voice scene");
    };
    // Sample inside the static badge background to confirm it updated from violet to emerald.
    let bx = (v.badge_rect.x + 3.0) as u32;
    let by = (v.badge_rect.y + 3.0) as u32;
    let idx = (by * c_start.width + bx) as usize;
    assert_ne!(
        c_start.pixels[idx], c_end.pixels[idx],
        "static cache must refresh when siri_palette_override advances"
    );
}

#[test]
fn fade_alpha_modulates_entire_framebuffer_below_half_opacity() {
    let model = sample_voice_model(SiriPhase::VoiceRecording);
    let scene = compute_layout(&model);
    let mut cache = RenderCache::default();
    let mut c_quarter = new_canvas(1, 1, 1.0);
    let mut c_full = new_canvas(1, 1, 1.0);

    let base = CuiFrameInput {
        theme: ThemeMode::Dark,
        opacity: 0.96,
        scale: 1.0,
        time_sec: 1.0,
        energy: sample_energy(),
        hovered: HitTarget::None,
        fade_alpha: 0.25,
        siri_palette_override: None,
    };
    render_scene_cached(&mut cache, &mut c_quarter, &scene, &base);
    render_scene_cached(
        &mut cache,
        &mut c_full,
        &scene,
        &CuiFrameInput {
            fade_alpha: 1.0,
            ..base
        },
    );

    let max_a_quarter = c_quarter
        .pixels
        .iter()
        .map(|p| (p >> 24) & 0xFF)
        .max()
        .unwrap_or(0);
    let max_a_full = c_full
        .pixels
        .iter()
        .map(|p| (p >> 24) & 0xFF)
        .max()
        .unwrap_or(0);
    assert!(
        max_a_quarter <= 72,
        "25% fade_alpha must keep max pixel alpha <= 72, got {max_a_quarter}"
    );
    assert!(
        max_a_full >= 230,
        "100% fade_alpha must reach full card alpha, got {max_a_full}"
    );
}

#[test]
fn hover_preserves_primary_active_candidate_pill() {
    let model = CuiPanelModel::Candidate(CandidateModel {
        preedit: "ni'hao".into(),
        candidates: vec!["你好".into(), "拟好".into(), "妮好".into(), "尼豪".into()],
        page_current: 1,
        page_total: 4,
        ..CandidateModel::default()
    });
    let scene = compute_layout(&model);
    let mut c_idle = new_canvas(1, 1, 1.0);
    let mut c_hover2 = new_canvas(1, 1, 1.0);
    let inp_idle = CuiFrameInput {
        theme: ThemeMode::Dark,
        opacity: 0.94,
        scale: 1.0,
        hovered: HitTarget::None,
        ..CuiFrameInput::default()
    };
    render_scene(&mut c_idle, &scene, &inp_idle);
    render_scene(
        &mut c_hover2,
        &scene,
        &CuiFrameInput {
            hovered: HitTarget::Candidate(2),
            ..inp_idle
        },
    );

    let LayoutKind::Candidate(ref cand) = scene.kind else {
        panic!("expected candidate scene");
    };
    let sample = |canvas: &crate::canvas::Canvas, r: crate::canvas::RectF| -> u32 {
        let px = (r.x + 3.0) as u32;
        let py = (r.y + 3.0) as u32;
        canvas.pixels[(py * canvas.width + px) as usize]
    };
    // Candidate 0 must retain its primary blue/violet active pill even while candidate 2 is hovered!
    assert_eq!(
        sample(&c_idle, cand.items[0].pill),
        sample(&c_hover2, cand.items[0].pill),
        "primary candidate 0 active pill must not vanish when hovering candidate 2"
    );
    // Candidate 2 must visually highlight on hover, distinct from both idle and primary active pill.
    let p2_idle = sample(&c_idle, cand.items[2].pill);
    let p2_hover = sample(&c_hover2, cand.items[2].pill);
    assert_ne!(p2_idle, p2_hover, "candidate 2 must show hover pill");
    assert_ne!(
        p2_hover,
        sample(&c_hover2, cand.items[0].pill),
        "hover pill must stay visually distinct from primary commit candidate 0"
    );
}

#[test]
fn light_mode_siri_wave_has_strong_chromatic_contrast_and_overflow_never_collides() {
    // 1. Light-mode voice card wave contrast check
    let voice_model = sample_voice_model(SiriPhase::VoiceRecording);
    let v_scene = compute_layout(&voice_model);
    let mut c_light_voice = new_canvas(1, 1, 2.0);
    render_scene(
        &mut c_light_voice,
        &v_scene,
        &CuiFrameInput {
            theme: ThemeMode::Light,
            opacity: 0.96,
            scale: 2.0,
            time_sec: 1.4,
            energy: sample_energy(),
            ..CuiFrameInput::default()
        },
    );
    let LayoutKind::Voice(ref vs) = v_scene.kind else {
        panic!("expected voice scene");
    };
    let wr = vs.wave_rect.expect("wave rect");
    let mut colorful_px = 0usize;
    let x0 = (wr.x * 2.0) as u32;
    let y0 = (wr.y * 2.0) as u32;
    let x1 = ((wr.x + wr.w) * 2.0) as u32;
    let y1 = ((wr.y + wr.h) * 2.0) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            let p = c_light_voice.pixels[(py * c_light_voice.width + px) as usize];
            let r = ((p >> 16) & 0xFF) as i32;
            let g = ((p >> 8) & 0xFF) as i32;
            let b = (p & 0xFF) as i32;
            let chroma = r.max(g).max(b) - r.min(g).min(b);
            if chroma >= 35 {
                colorful_px += 1;
            }
        }
    }
    assert!(
        colorful_px > 400,
        "Light-mode Siri silk wave must remain vividly chromatic, got only {colorful_px} pixels"
    );

    // 2. Extreme long candidates + long preedit + pager non-overlap check
    let long_cand = CuiPanelModel::Candidate(CandidateModel {
        preedit: "zhe'shi'yi'duan'chao'chang'de'pin'yin'shu'ru'ce'shi'bu'hui'zhuang'dao'you'bian'hui'zhang"
            .into(),
        candidates: vec![
            "这是一段非常非常长的中文候选词条测试".into(),
            "SuperLongEnglishIdentifierPhraseExample".into(),
            "跨平台纯自绘液态玻璃引擎".into(),
            "自适应深浅模式零外部依赖".into(),
            "不会遮挡分页器也不会越界".into(),
        ],
        page_current: 2,
        page_total: 12,
        ..CandidateModel::default()
    });
    let c_scene = compute_layout(&long_cand);
    let LayoutKind::Candidate(ref cs) = c_scene.kind else {
        panic!("expected candidate scene");
    };
    if let Some(mp) = cs.mode_pill {
        assert!(
            cs.preedit_pos.0 + cs.preedit_w < mp.x,
            "long preedit must truncate before mode pill"
        );
    }
    let last_pill = cs.items.last().expect("items").pill;
    let prev = cs.prev_rect.expect("pager prev");
    assert!(
        last_pill.x + last_pill.w <= prev.x,
        "last candidate pill right ({}) must not overlap pager prev ({})",
        last_pill.x + last_pill.w,
        prev.x
    );
    assert!(
        cs.next_rect.expect("next").x + cs.next_rect.expect("next").w <= cs.card.x + cs.card.w,
        "pager must remain inside card right edge"
    );

    // Export diagnostic visual artifact when requested via env var
    if let Ok(dir) = std::env::var("IOR_CUI_DUMP_R2_BUGFIX") {
        let flat_voice = flatten_over_bg(&c_light_voice, rgb8(224, 232, 244));
        let _ = std::fs::write(format!("{dir}/r2_light_voice.png"), encode_png(&flat_voice));

        let mut c_long = new_canvas(1, 1, 2.0);
        render_scene(
            &mut c_long,
            &c_scene,
            &CuiFrameInput {
                theme: ThemeMode::Dark,
                opacity: 0.94,
                scale: 2.0,
                hovered: HitTarget::Candidate(2),
                ..CuiFrameInput::default()
            },
        );
        let flat_cand = flatten_over_bg(&c_long, rgb8(18, 22, 34));
        let _ = std::fs::write(
            format!("{dir}/r2_long_hover_cand.png"),
            encode_png(&flat_cand),
        );
    }
}
