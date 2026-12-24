//! Unit tests & offline visual PNG rendering verification for `cui_anchor` and `cui_presenter`.

use std::fs;
use std::path::PathBuf;

use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_cui::canvas::{encode_png, flatten_over_bg, new_canvas, Canvas};
use ior_cui::color::rgb8;
use ior_cui::layout::compute_layout;
use ior_cui::model::{AudioEnergy, CuiFrameInput, CuiPanelModel, VoiceBlock, VoiceCardModel};
use ior_cui::render::render_scene;
use ior_cui::theme::{SiriPhase, ThemeMode};
use ior_engine::{cui_bridge, engine_state};

use crate::controller;
use crate::controller_types::{ControllerEffect, FrontendKind};
use crate::cui_anchor::{self, CuiAnchorInput, DarkThemeCache, DARK_PROBE_TTL_MS};
use crate::cui_presenter::{self, CuiRouteInput, CuiRouteTarget};
use crate::cui_wl::CuiPointerEvent;

fn base_anchor() -> CuiAnchorInput {
    CuiAnchorInput {
        screen_w: 1920,
        screen_h: 1080,
        panel_w: 360,
        panel_h: 110,
        caret_x: 400,
        caret_y: 300,
        caret_w: 2,
        caret_h: 20,
        has_caret: true,
        voice_mode: false,
        voice_dock_bottom_center: true,
        shadow_pad_x: 22.0,
        shadow_pad_top: 16.0,
        shadow_pad_bottom: 28.0,
    }
}

#[test]
fn anchor_placement_caret_flip_clamp_and_voice_dock_parity() {
    // 1) Caret below + shadow offset + interactive input_rect.
    let below = cui_anchor::compute_cui_anchor(&base_anchor());
    assert!(!below.bottom_center);
    assert_eq!(below.x, 400 - 22);
    assert_eq!(below.y, 300 + 20 + 6 - 16);
    assert!(!below.click_through);
    assert_eq!(
        (below.input_x, below.input_y, below.input_w, below.input_h),
        (22, 16, 360 - 44, 110 - 16 - 28)
    );

    // 2) Bottom edge flips card above caret using shadow_pad_bottom.
    let mut flip_in = base_anchor();
    flip_in.panel_h = 120;
    flip_in.caret_x = 500;
    flip_in.caret_y = 1020;
    let above = cui_anchor::compute_cui_anchor(&flip_in);
    assert!(!above.bottom_center);
    assert_eq!(above.y, 1020 - 6 - 120 + 28);
    assert!(above.y >= 0 && above.y + 120 <= 1080);

    // 3) Right and left screen edge clamps.
    let mut edge_in = base_anchor();
    edge_in.screen_w = 1280;
    edge_in.panel_w = 400;
    edge_in.caret_x = 1220;
    assert!(cui_anchor::compute_cui_anchor(&edge_in).x + 400 <= 1280);
    edge_in.caret_x = 4;
    assert!(cui_anchor::compute_cui_anchor(&edge_in).x >= 0);

    // 4) Voice bottom-center dock enables click-through; missing caret avoids (0,0).
    let mut voice_in = base_anchor();
    voice_in.voice_mode = true;
    let dock = cui_anchor::compute_cui_anchor(&voice_in);
    assert!(dock.bottom_center && dock.bottom_margin >= 32 && dock.click_through);

    voice_in.voice_dock_bottom_center = false;
    assert!(!cui_anchor::compute_cui_anchor(&voice_in).bottom_center);

    let mut no_caret = base_anchor();
    no_caret.has_caret = false;
    assert!(cui_anchor::compute_cui_anchor(&no_caret).bottom_center);
}

#[test]
fn dark_theme_parser_and_ttl_cache_require_no_subprocess() {
    assert!(cui_anchor::parse_gtk_dark_pref(Some("Adwaita:dark"), None));
    assert!(!cui_anchor::parse_gtk_dark_pref(
        Some("Adwaita-light"),
        None
    ));
    assert!(!cui_anchor::parse_gtk_dark_pref(
        None,
        Some("[Settings]\ngtk-application-prefer-dark-theme=0\n")
    ));
    assert!(cui_anchor::parse_gtk_dark_pref(
        None,
        Some("[Settings]\ngtk-application-prefer-dark-theme = true\n")
    ));
    assert!(cui_anchor::parse_gtk_dark_pref(None, None));

    // TTL cache skips re-probe inside 10s window and refreshes after TTL.
    let mut cache = DarkThemeCache {
        cached_dark: false,
        probed_at_ms: 1_000,
    };
    assert!(!cui_anchor::detect_linux_system_dark(&mut cache, 5_000));
    assert_eq!(cache.probed_at_ms, 1_000);
    let _ = cui_anchor::detect_linux_system_dark(&mut cache, 1_000 + DARK_PROBE_TTL_MS);
    assert_eq!(cache.probed_at_ms, 1_000 + DARK_PROBE_TTL_MS);
}

#[test]
fn presenter_route_priority_and_pointer_feedback() {
    let base = CuiRouteInput {
        frontend: FrontendKind::WaylandV2,
        is_x11_ic: false,
        want_caret: true,
        has_caret: true,
        has_wayland: true,
        has_popup_v2: true,
        has_panel_v1: true,
        has_layer_shell: true,
        has_x11: true,
    };
    assert_eq!(
        cui_presenter::select_cui_route(base),
        CuiRouteTarget::PopupV2
    );

    let v1 = CuiRouteInput {
        frontend: FrontendKind::WaylandV1,
        has_popup_v2: false,
        ..base
    };
    assert_eq!(cui_presenter::select_cui_route(v1), CuiRouteTarget::PanelV1);

    let x11 = CuiRouteInput {
        frontend: FrontendKind::DbusFcitx,
        is_x11_ic: true,
        ..v1
    };
    assert_eq!(cui_presenter::select_cui_route(x11), CuiRouteTarget::X11);

    let voice_dock = CuiRouteInput {
        want_caret: false,
        ..base
    };
    assert_eq!(
        cui_presenter::select_cui_route(voice_dock),
        CuiRouteTarget::LayerShell
    );

    let headless = CuiRouteInput {
        has_wayland: false,
        has_x11: false,
        ..base
    };
    assert_eq!(
        cui_presenter::select_cui_route(headless),
        CuiRouteTarget::None
    );

    // Pointer leave / move / click flow cleanly through presenter into controller.
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    let _ = controller::focus_in(&mut ctrl, ic);
    for (idx, ch) in "nihao".bytes().enumerate() {
        let _ = controller::handle_key(
            &mut ctrl,
            ic,
            u32::from(ch),
            0,
            10 + idx as u32,
            false,
            false,
        );
    }
    let mut pres = cui_presenter::new_presenter();
    let out = cui_presenter::present_for_ic(&mut pres, &mut ctrl, ic, None, 1_000);
    assert!(!out.presented);
    pres.wl.pointer_events.push_back(CuiPointerEvent::Leave);
    let effs = cui_presenter::pump_pointer_events(&mut pres, &mut ctrl);
    assert!(effs
        .iter()
        .all(|e| !matches!(e, ControllerEffect::CommitText { .. })));

    // Zero-bytes_buf canvas render path + trim_idle_memory verification.
    let cdims = cui_bridge::render_frame_canvas(&mut ctrl.engine, 2.0, true, 1_000);
    assert!(cdims.width_px >= 200 && cdims.height_px >= 60);
    assert!(
        ctrl.engine.cui.bytes_buf.is_empty() && ctrl.engine.cui.bytes_buf.capacity() == 0,
        "render_frame_canvas must not allocate bytes_buf"
    );
    assert!(cdims.dirty_count >= 1);
    let _ = cui_presenter::reclaim_idle_memory(&mut pres, &mut ctrl);
    assert_eq!(ctrl.engine.cui.canvas.pixels.len(), 1);
    assert_eq!(ctrl.engine.cui.bytes_buf.capacity(), 0);
}

#[test]
fn offscreen_renders_candidate_and_siri_voice_png_snapshots() {
    // 1) Candidate bar rendered via live `DaemonController` + `cui_bridge::render_frame`.
    let tsv = "ni'hao\t你好\t1000\nni'hao\t逆号\t300\nni'hao\t拟好\t200\nni'hao\t泥蒿\t100\n";
    let dict = Dictionary::from_tsv(tsv).expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    let _ = controller::focus_in(&mut ctrl, ic);
    for (idx, ch) in "nihao".bytes().enumerate() {
        let _ = controller::handle_key(
            &mut ctrl,
            ic,
            u32::from(ch),
            0,
            10 + idx as u32,
            false,
            false,
        );
    }
    let dims = cui_bridge::render_frame(&mut ctrl.engine, 2.0, true, 1_000);
    assert!(dims.width_px >= 200 && dims.height_px >= 60);
    assert_eq!(
        ctrl.engine.cui.bytes_buf.len(),
        (dims.width_px as usize) * (dims.height_px as usize) * 4
    );
    let cand_opaque = ctrl
        .engine
        .cui
        .bytes_buf
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 20)
        .count();
    assert!(
        cand_opaque > 2_000,
        "candidate card must draw visible pixels"
    );

    let cand_flat = flatten_over_bg(&ctrl.engine.cui.canvas, rgb8(24, 28, 38));
    let cand_png = encode_png(&cand_flat);
    assert_eq!(&cand_png[..8], b"\x89PNG\r\n\x1a\n");

    // 2) Siri fluid voice recording orb + transcript card at 2x HiDPI.
    let voice_model = CuiPanelModel::Voice(VoiceCardModel {
        phase: SiriPhase::VoicePolish,
        badge: "录音中 · 润色已武装".into(),
        hints: vec![
            "Ctrl+` 上屏".into(),
            "Ctrl+1 取消润色".into(),
            "Esc 取消".into(),
        ],
        blocks: vec![
            VoiceBlock {
                label: "润色：".into(),
                body: "纯 Rust 独立输入法守护进程 ior-daemon 已脱离 fcitx5 与 ibus。".into(),
                max_lines: 3,
                keep_tail: true,
                primary: true,
            },
            VoiceBlock {
                label: "原文：".into(),
                body: "纯rust独立输入法守护进程ior daemon脱离fcitx5和ibus".into(),
                max_lines: 2,
                keep_tail: true,
                primary: false,
            },
        ],
        siri_orb: true,
        is_error: false,
    });
    let voice_scene = compute_layout(&voice_model);
    let mut voice_canvas: Canvas = new_canvas(1, 1, 2.0);
    render_scene(
        &mut voice_canvas,
        &voice_scene,
        &CuiFrameInput {
            theme: ThemeMode::Dark,
            opacity: 0.92,
            scale: 2.0,
            time_sec: 1.35,
            energy: AudioEnergy {
                rms: 0.72,
                peak: 0.88,
                bands: [0.65, 0.82, 0.74, 0.52],
                voiced: true,
                is_tts: false,
            },
            hovered: ior_cui::model::HitTarget::None,
            fade_alpha: 1.0,
            siri_palette_override: None,
        },
    );
    assert!(voice_canvas.width >= 300 && voice_canvas.height >= 120);
    let voice_flat = flatten_over_bg(&voice_canvas, rgb8(18, 22, 32));
    let voice_png = encode_png(&voice_flat);
    assert_eq!(&voice_png[..8], b"\x89PNG\r\n\x1a\n");

    if let Ok(dir) = std::env::var("IOR_EXPORT_VISUAL_DIR") {
        let base = PathBuf::from(dir);
        fs::create_dir_all(&base).expect("create visual export dir");
        fs::write(base.join("03-3-cui-candidate.png"), &cand_png).expect("write cand png");
        fs::write(base.join("03-3-cui-voice-orb.png"), &voice_png).expect("write voice png");
    }
    eprintln!(
        "visual snapshot ok: cand={}x{} ({} B, {} visible px), voice={}x{} ({} B)",
        dims.width_px,
        dims.height_px,
        cand_png.len(),
        cand_opaque,
        voice_canvas.width,
        voice_canvas.height,
        voice_png.len()
    );
}
