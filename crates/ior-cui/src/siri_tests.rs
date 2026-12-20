use std::time::Instant;

use crate::canvas::{encode_png, flatten_over_bg, new_canvas, rect, Canvas};
use crate::color::rgb8;
use crate::layout::compute_layout;
use crate::model::{AudioEnergy, CuiFrameInput, CuiPanelModel, VoiceBlock, VoiceCardModel};
use crate::render::render_scene;
use crate::siri_orb::draw_siri_orb;
use crate::siri_wave::draw_siri_wave;
use crate::theme::{siri_palette_for, SiriPhase, ThemeMode};

fn blit_into(dst: &mut Canvas, src: &Canvas, ox: u32, oy: u32) {
    for y in 0..src.height {
        let dy = oy + y;
        if dy >= dst.height {
            break;
        }
        let srow = (y as usize) * (src.width as usize);
        let drow = (dy as usize) * (dst.width as usize);
        for x in 0..src.width {
            let dx = ox + x;
            if dx >= dst.width {
                break;
            }
            dst.pixels[drow + dx as usize] = src.pixels[srow + x as usize];
        }
    }
}

fn sample_voice_model() -> CuiPanelModel {
    CuiPanelModel::Voice(VoiceCardModel {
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
                body: "按照 CUI 理念脱离系统控件完成跨平台自绘，液态玻璃样式搭配 Siri 流体光球与声纹波浪。".into(),
                max_lines: 4,
                keep_tail: true,
                primary: true,
            },
            VoiceBlock {
                label: "原文：".into(),
                body: "按CUI的理念不依赖系统组件完成UI渲染包括macOS Linux优化录音动画类似Siri".into(),
                max_lines: 2,
                keep_tail: true,
                primary: false,
            },
        ],
        siri_orb: true,
        is_error: false,
    })
}

fn sample_opencoder_card(
    phase: SiriPhase,
    badge: &str,
    hints: &[&str],
    label: &str,
    body: &str,
    is_error: bool,
) -> CuiPanelModel {
    CuiPanelModel::Voice(VoiceCardModel {
        phase,
        badge: badge.into(),
        hints: hints.iter().map(|s| (*s).into()).collect(),
        blocks: vec![VoiceBlock {
            label: label.into(),
            body: body.into(),
            max_lines: 3,
            keep_tail: !is_error,
            primary: true,
        }],
        siri_orb: true,
        is_error,
    })
}

#[test]
fn renders_siri_voice_and_opencoder_multiphase_and_filmstrip() {
    let voice_model = sample_voice_model();
    let voice_scene = compute_layout(&voice_model);
    let mut c = new_canvas(1, 1, 2.0);
    render_scene(
        &mut c,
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
            ..CuiFrameInput::default()
        },
    );
    let voice_png = encode_png(&flatten_over_bg(&c, rgb8(18, 22, 34)));
    assert!(voice_png.len() > 25_000);
    if let Ok(path) = std::env::var("IOR_CUI_DUMP_VOICE_SIRI") {
        std::fs::write(path, &voice_png).expect("write voice siri");
    }

    // OpenCoder 4-phase showcase (2x2 grid).
    let phases = [
        (
            SiriPhase::OcListening,
            "OpenCoder · 全双工监听",
            &["说话自动对话", "Ctrl+K 退出"][..],
            "就绪：",
            "正在实时监听麦克风，随时开口下达桌面操控指令。",
            AudioEnergy {
                rms: 0.14,
                peak: 0.18,
                bands: [0.15, 0.12, 0.10, 0.08],
                voiced: false,
                is_tts: false,
            },
            0.4,
            false,
        ),
        (
            SiriPhase::OcSpeaking,
            "OpenCoder · 说话中",
            &["Enter 立即发送", "Esc 中断", "Ctrl+K 退出"][..],
            "听写：",
            "帮我把当前窗口截图发给终端并检查构建状态",
            AudioEnergy {
                rms: 0.82,
                peak: 0.94,
                bands: [0.78, 0.90, 0.68, 0.55],
                voiced: true,
                is_tts: false,
            },
            1.1,
            false,
        ),
        (
            SiriPhase::OcThinking,
            "OpenCoder · 执行中…",
            &["Esc 中断", "Ctrl+K 退出"][..],
            "执行：",
            "正在调用 ior-desktop 抓取当前 Wayland 画面并分析输出…",
            AudioEnergy {
                rms: 0.40,
                peak: 0.50,
                bands: [0.35, 0.48, 0.52, 0.42],
                voiced: false,
                is_tts: false,
            },
            2.3,
            false,
        ),
        (
            SiriPhase::OcTts,
            "OpenCoder · 播报中(全双工)",
            &["说话即打断", "Esc 静音", "Ctrl+K 退出"][..],
            "播报：",
            "构建已经全部通过，共七百余项单元测试均为绿色。",
            AudioEnergy {
                rms: 0.68,
                peak: 0.82,
                bands: [0.58, 0.76, 0.72, 0.48],
                voiced: true,
                is_tts: true,
            },
            3.2,
            false,
        ),
    ];

    let mut rendered_cards = Vec::new();
    let mut cell_w = 0u32;
    let mut cell_h = 0u32;
    for (phase, badge, hints, label, body, energy, t, is_err) in phases {
        let model = sample_opencoder_card(phase, badge, hints, label, body, is_err);
        let scene = compute_layout(&model);
        let mut card_c = new_canvas(1, 1, 1.5);
        render_scene(
            &mut card_c,
            &scene,
            &CuiFrameInput {
                theme: ThemeMode::Dark,
                opacity: 0.92,
                scale: 1.5,
                time_sec: t,
                energy,
                ..CuiFrameInput::default()
            },
        );
        let flat = flatten_over_bg(&card_c, rgb8(14, 17, 28));
        cell_w = cell_w.max(flat.width);
        cell_h = cell_h.max(flat.height);
        rendered_cards.push(flat);
    }
    let gap = 16u32;
    let grid_w = cell_w * 2 + gap * 3;
    let grid_h = cell_h * 2 + gap * 3;
    let mut grid = new_canvas(grid_w, grid_h, 1.0);
    let bg_px = crate::color::pack_premul(rgb8(14, 17, 28));
    grid.pixels.fill(bg_px);
    for (idx, card) in rendered_cards.iter().enumerate() {
        let col = (idx % 2) as u32;
        let row = (idx / 2) as u32;
        blit_into(
            &mut grid,
            card,
            gap + col * (cell_w + gap),
            gap + row * (cell_h + gap),
        );
    }
    let oc_png = encode_png(&grid);
    if let Ok(path) = std::env::var("IOR_CUI_DUMP_OC_SIRI") {
        std::fs::write(path, &oc_png).expect("write opencoder siri");
    }

    // 8-frame Siri animation filmstrip across escalating vocal energy.
    let fw = 128u32;
    let fh = 112u32;
    let mut strip = new_canvas(fw * 4, fh * 2, 1.5);
    let mut strip_flat = flatten_over_bg(&strip, rgb8(11, 14, 24));
    let _ = &mut strip;
    for i in 0..8usize {
        let col = (i % 4) as f32;
        let row = (i / 4) as f32;
        let ox = col * (fw as f32);
        let oy = row * (fh as f32);
        let t = (i as f32) * 0.28;
        let rms = (0.12 + (i as f32) * 0.12).min(0.95);
        let phase = if i < 4 {
            SiriPhase::VoiceRecording
        } else if i < 6 {
            SiriPhase::VoicePolish
        } else {
            SiriPhase::OcTts
        };
        let pal = siri_palette_for(phase, true);
        let energy = AudioEnergy {
            rms,
            peak: (rms + 0.1).min(1.0),
            bands: [
                (rms * 0.9 + 0.1 * (t * 2.0).sin().abs()).min(1.0),
                (rms * 1.05).min(1.0),
                (rms * 0.8 + 0.15 * (t * 3.1).cos().abs()).min(1.0),
                (rms * 0.7).min(1.0),
            ],
            voiced: rms > 0.15,
            is_tts: phase == SiriPhase::OcTts,
        };
        draw_siri_orb(
            &mut strip_flat,
            ox + fw as f32 * 0.5,
            oy + 38.0,
            24.0,
            phase,
            t,
            energy,
            &pal,
            true,
        );
        draw_siri_wave(
            &mut strip_flat,
            rect(ox + 10.0, oy + 76.0, fw as f32 - 20.0, 26.0),
            phase,
            t,
            energy,
            &pal,
            true,
        );
    }
    let strip_png = encode_png(&strip_flat);
    if let Ok(path) = std::env::var("IOR_CUI_DUMP_FILMSTRIP") {
        std::fs::write(path, &strip_png).expect("write filmstrip");
    }
}

#[test]
fn benchmark_siri_voice_frame_render_speed() {
    let model = sample_voice_model();
    let scene = compute_layout(&model);
    let mut canvas = new_canvas(scene.logical_w, scene.logical_h, 1.0);
    let mut input = CuiFrameInput {
        theme: ThemeMode::Dark,
        opacity: 0.90,
        scale: 1.0,
        time_sec: 0.0,
        energy: AudioEnergy {
            rms: 0.65,
            peak: 0.80,
            bands: [0.6, 0.75, 0.55, 0.45],
            voiced: true,
            is_tts: false,
        },
        ..CuiFrameInput::default()
    };

    let mut cache = crate::render_cache::RenderCache::default();
    // Warm static base cache once (frame 0).
    crate::render_cache::render_scene_cached(&mut cache, &mut canvas, &scene, &input);
    let frames = 60u32;
    let start = Instant::now();
    for i in 0..frames {
        input.time_sec = (i as f32) * (1.0 / 60.0);
        crate::render_cache::render_scene_cached(&mut cache, &mut canvas, &scene, &input);
    }
    let ms_1x = start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);

    input.scale = 2.0;
    crate::render_cache::render_scene_cached(&mut cache, &mut canvas, &scene, &input);
    let start2 = Instant::now();
    for i in 0..frames {
        input.time_sec = (i as f32) * (1.0 / 60.0);
        crate::render_cache::render_scene_cached(&mut cache, &mut canvas, &scene, &input);
    }
    let ms_2x = start2.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);

    eprintln!(
        "siri_render_bench (cached 60fps): logical={}x{}, 1x={ms_1x:.2} ms/frame, 2x={ms_2x:.2} ms/frame",
        scene.logical_w, scene.logical_h
    );
    assert!(!canvas.pixels.is_empty());
}
