//! Voice dictation and OpenCoder Liquid Glass overlay renderer (static glass
//! card/text layer + dynamic 60fps Siri fluid orb & silk wave layer).

use crate::canvas::{reset_canvas, Canvas};
use crate::color::{lerp_color, with_alpha};
use crate::glass::{draw_animated_top_shimmer, draw_liquid_glass_card, draw_mini_keycap};
use crate::layout::{LayoutScene, VoiceScene};
use crate::model::CuiFrameInput;
use crate::sdf::{fill_rounded_rect, stroke_rounded_rect_vgrad};
use crate::siri_orb::draw_siri_orb;
use crate::siri_wave::draw_siri_wave;
use crate::text::{draw_line, text_style, with_text_frame, FontWeight};
use crate::theme::{resolve_theme, siri_palette_for, ThemePalette};

pub(crate) fn render_voice_full(
    canvas: &mut Canvas,
    scene: &VoiceScene,
    theme: &ThemePalette,
    input: &CuiFrameInput,
) {
    render_voice_static_with_theme(canvas, scene, theme, input);
    render_voice_dynamic_with_theme(canvas, scene, theme, input);
}

pub(crate) fn render_voice_static(
    canvas: &mut Canvas,
    layout: &LayoutScene,
    scene: &VoiceScene,
    input: &CuiFrameInput,
) {
    reset_canvas(canvas, layout.logical_w, layout.logical_h, input.scale);
    let theme = resolve_theme(input.theme, input.opacity);
    render_voice_static_with_theme(canvas, scene, &theme, input);
}

pub(crate) fn render_voice_dynamic(canvas: &mut Canvas, scene: &VoiceScene, input: &CuiFrameInput) {
    let fade = input.fade_alpha.clamp(0.0, 1.0);
    if fade <= 0.001 {
        return;
    }
    let theme = resolve_theme(input.theme, input.opacity);
    render_voice_dynamic_with_theme(canvas, scene, &theme, input);
}

fn render_voice_static_with_theme(
    canvas: &mut Canvas,
    scene: &VoiceScene,
    theme: &ThemePalette,
    input: &CuiFrameInput,
) {
    let siri = input
        .siri_palette_override
        .unwrap_or_else(|| siri_palette_for(scene.phase, theme.dark));
    let mut card_style = theme.card;
    card_style.radius = 12.0;
    card_style.ambient_glow = Some(siri.ambient_glow);
    card_style.border_top = lerp_color(card_style.border_top, siri.c0, 0.28);
    draw_liquid_glass_card(canvas, scene.card, &card_style, theme.dark, siri.c0);

    // Phase 1: all vector shells (glass card, badge, hint chips, subcards).
    fill_rounded_rect(canvas, scene.badge_rect, 12.0, siri.badge_bg);
    stroke_rounded_rect_vgrad(
        canvas,
        scene.badge_rect,
        12.0,
        1.0,
        siri.badge_border,
        with_alpha(siri.badge_border, 0.42),
    );
    for chip in &scene.chips {
        if let Some((krect, _, _)) = chip.keycap {
            draw_mini_keycap(
                canvas,
                krect,
                theme.chip_bg,
                theme.chip_border,
                with_alpha(theme.chip_border, 0.35),
                theme.dark,
            );
        } else {
            fill_rounded_rect(canvas, chip.rect, 6.5, theme.chip_bg);
            stroke_rounded_rect_vgrad(
                canvas,
                chip.rect,
                6.5,
                0.8,
                theme.chip_border,
                with_alpha(theme.chip_border, 0.35),
            );
        }
    }
    for blk in &scene.blocks {
        fill_rounded_rect(canvas, blk.card, 11.0, theme.subcard_bg);
        stroke_rounded_rect_vgrad(
            canvas,
            blk.card,
            11.0,
            0.85,
            theme.subcard_border,
            with_alpha(theme.subcard_border, 0.35),
        );
    }

    // Phase 2: single batched PangoCairo pass for badge, hints, and transcript lines.
    with_text_frame(canvas, |canvas| {
        draw_line(
            canvas,
            scene.badge_pos.0,
            scene.badge_pos.1,
            &scene.badge,
            text_style(13.0, FontWeight::SemiBold, siri.badge_fg),
        );

        let mut key_st = text_style(10.5, FontWeight::SemiBold, theme.text_primary);
        key_st.mono_digits = true;
        for chip in &scene.chips {
            if let Some((_, ref ktext, kpos)) = chip.keycap {
                draw_line(canvas, kpos.0, kpos.1, ktext, key_st);
                draw_line(
                    canvas,
                    chip.text_pos.0,
                    chip.text_pos.1,
                    &chip.text,
                    text_style(11.0, FontWeight::Medium, theme.text_muted),
                );
            } else {
                draw_line(
                    canvas,
                    chip.text_pos.0,
                    chip.text_pos.1,
                    &chip.text,
                    text_style(11.0, FontWeight::Medium, theme.chip_fg),
                );
            }
        }

        for blk in &scene.blocks {
            if !blk.label.is_empty() {
                let label_fg = if scene.is_error {
                    theme.error_fg
                } else {
                    siri.badge_fg
                };
                draw_line(
                    canvas,
                    blk.label_pos.0,
                    blk.label_pos.1,
                    &blk.label,
                    text_style(13.0, FontWeight::SemiBold, label_fg),
                );
            }
            let body_fg = if scene.is_error {
                theme.error_fg
            } else if blk.primary {
                theme.text_primary
            } else {
                theme.text_secondary
            };
            for (line, lx, ly) in &blk.lines {
                draw_line(
                    canvas,
                    *lx,
                    *ly,
                    line,
                    text_style(14.0, FontWeight::Regular, body_fg),
                );
            }
        }
    });
}

fn render_voice_dynamic_with_theme(
    canvas: &mut Canvas,
    scene: &VoiceScene,
    theme: &ThemePalette,
    input: &CuiFrameInput,
) {
    let siri = input
        .siri_palette_override
        .unwrap_or_else(|| siri_palette_for(scene.phase, theme.dark));
    if !scene.is_error {
        draw_animated_top_shimmer(
            canvas,
            scene.card,
            12.0,
            input.time_sec,
            (siri.c0, siri.c2),
            input.energy.rms,
            theme.dark,
        );
    }
    if scene.siri_orb {
        draw_siri_orb(
            canvas,
            scene.orb_center.0,
            scene.orb_center.1,
            scene.orb_radius,
            scene.phase,
            input.time_sec,
            input.energy,
            &siri,
            theme.dark,
        );
    }
    if let Some(wr) = scene.wave_rect {
        draw_siri_wave(
            canvas,
            wr,
            scene.phase,
            input.time_sec,
            input.energy,
            &siri,
            theme.dark,
        );
    }
}
