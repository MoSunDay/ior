//! Liquid Glass CUI scene renderer: turns a [`LayoutScene`] + [`CuiFrameInput`]
//! into a complete HiDPI premultiplied BGRA8888 framebuffer.

use crate::canvas::{rect, reset_canvas, scale_canvas_alpha, Canvas};
use crate::color::with_alpha;
use crate::glass::{draw_faded_accent_bar, draw_liquid_glass_card, draw_luminous_pill};
use crate::layout::{CandidateScene, LayoutKind, LayoutScene};
use crate::model::{CuiFrameInput, HitTarget};
use crate::render_voice::render_voice_full;
use crate::sdf::{draw_chevron, draw_faded_divider, fill_rounded_rect, stroke_rounded_rect_vgrad};
use crate::text::{draw_line, measure_line, text_style, with_text_frame, FontWeight};
use crate::theme::{resolve_theme, ThemePalette};

/// Renders `scene` into `canvas` (resizing and clearing `canvas` to match
/// `scene.logical_w/h` × `input.scale`).
pub fn render_scene(canvas: &mut Canvas, scene: &LayoutScene, input: &CuiFrameInput) {
    reset_canvas(canvas, scene.logical_w, scene.logical_h, input.scale);
    let fade = input.fade_alpha.clamp(0.0, 1.0);
    if fade <= 0.001 {
        return;
    }
    let palette = resolve_theme(input.theme, input.opacity);
    match &scene.kind {
        LayoutKind::Empty => {}
        LayoutKind::Candidate(cand) => render_candidate(canvas, cand, &palette, input),
        LayoutKind::Voice(voice) => render_voice_full(canvas, voice, &palette, input),
    }
    scale_canvas_alpha(canvas, fade);
}

/// Renders only the Liquid Glass card shell (shadows + frosted body + dual rims)
/// for a candidate scene so `RenderCache` can reuse it across hover & typing frames.
pub(crate) fn render_candidate_shell(
    canvas: &mut Canvas,
    layout: &LayoutScene,
    scene: &CandidateScene,
    input: &CuiFrameInput,
) {
    reset_canvas(canvas, layout.logical_w, layout.logical_h, input.scale);
    let theme = resolve_theme(input.theme, input.opacity);
    draw_candidate_glass_shell(canvas, scene, &theme);
}

/// Renders all dynamic foreground elements of a candidate scene (preedit bar,
/// candidate pills, divider, chevrons, batched PangoCairo text) onto a canvas
/// already populated with the cached Liquid Glass shell.
pub(crate) fn render_candidate_overlay(
    canvas: &mut Canvas,
    scene: &CandidateScene,
    input: &CuiFrameInput,
) {
    let fade = input.fade_alpha.clamp(0.0, 1.0);
    if fade <= 0.001 {
        return;
    }
    let theme = resolve_theme(input.theme, input.opacity);
    render_candidate_foreground(canvas, scene, &theme, input);
    scale_canvas_alpha(canvas, fade);
}

/// Renders ONLY the single hovered candidate or pagination button highlight on
/// top of an already-rendered non-hovered candidate card (for near-zero-cost
/// mouse hover updates without re-rasterizing all Pango strings).
pub(crate) fn render_candidate_hover_patch(
    canvas: &mut Canvas,
    scene: &CandidateScene,
    input: &CuiFrameInput,
) {
    let theme = resolve_theme(input.theme, input.opacity);
    match input.hovered {
        HitTarget::None | HitTarget::Candidate(0) => {}
        HitTarget::Candidate(idx) => {
            if let Some(item) = scene.items.iter().find(|it| it.index == idx) {
                fill_rounded_rect(canvas, item.pill, 9.5, theme.hover_pill_bg);
                stroke_rounded_rect_vgrad(
                    canvas,
                    item.pill,
                    9.5,
                    0.85,
                    theme.hover_pill_border,
                    with_alpha(theme.hover_pill_border, 0.35),
                );
                fill_rounded_rect(canvas, item.num_box, 5.5, theme.hover_pill_bg);
                const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
                with_text_frame(canvas, |canvas| {
                    let num_str = DIGITS[((item.index + 1) % 10) as usize];
                    let mut num_st = text_style(11.5, FontWeight::SemiBold, theme.index_fg);
                    num_st.mono_digits = true;
                    draw_line(canvas, item.num_pos.0, item.num_pos.1, num_str, num_st);
                    draw_line(
                        canvas,
                        item.word_pos.0,
                        item.word_pos.1,
                        &item.word,
                        text_style(15.0, FontWeight::Regular, theme.text_primary),
                    );
                });
            }
        }
        HitTarget::PagePrev => {
            if let Some(prev) = scene.prev_rect {
                fill_rounded_rect(canvas, prev, 5.5, theme.hover_pill_bg);
                draw_chevron(
                    canvas,
                    prev.x + prev.w * 0.5,
                    prev.y + prev.h * 0.5,
                    8.5,
                    true,
                    theme.text_primary,
                );
            }
        }
        HitTarget::PageNext => {
            if let Some(next) = scene.next_rect {
                fill_rounded_rect(canvas, next, 5.5, theme.hover_pill_bg);
                draw_chevron(
                    canvas,
                    next.x + next.w * 0.5,
                    next.y + next.h * 0.5,
                    8.5,
                    false,
                    theme.text_primary,
                );
            }
        }
    }
    scale_canvas_alpha(canvas, input.fade_alpha);
}

fn draw_candidate_glass_shell(canvas: &mut Canvas, scene: &CandidateScene, theme: &ThemePalette) {
    let mut card_style = theme.card;
    let bounce_tint = if scene.delete_mode {
        card_style.ambient_glow = Some(with_alpha(theme.delete_pill_tl, 0.22));
        theme.delete_pill_tl
    } else if scene.pin_mode {
        card_style.ambient_glow = Some(with_alpha(theme.pin_pill_tl, 0.22));
        theme.pin_pill_tl
    } else {
        theme.active_pill_tl
    };
    draw_liquid_glass_card(canvas, scene.card, &card_style, theme.dark, bounce_tint);
}

fn render_candidate(
    canvas: &mut Canvas,
    scene: &CandidateScene,
    theme: &ThemePalette,
    input: &CuiFrameInput,
) {
    draw_candidate_glass_shell(canvas, scene, theme);
    render_candidate_foreground(canvas, scene, theme, input);
}

fn render_candidate_foreground(
    canvas: &mut Canvas,
    scene: &CandidateScene,
    theme: &ThemePalette,
    input: &CuiFrameInput,
) {
    // Phase 1: all vector primitives (pills, borders, divider, accent bar, chevrons).
    if !scene.preedit.is_empty() {
        let st = text_style(15.0, FontWeight::SemiBold, theme.preedit_fg);
        let sz = measure_line(&scene.preedit, st);
        let bar_y = scene.preedit_pos.1 + sz.height + 1.5;
        let bar_w = scene.preedit_w.max(sz.width).max(10.0);
        let (bar_tl, bar_br) = if scene.delete_mode {
            (theme.delete_pill_tl, theme.delete_pill_br)
        } else if scene.pin_mode {
            (theme.pin_pill_tl, theme.pin_pill_br)
        } else {
            (theme.active_pill_tl, theme.active_pill_br)
        };
        draw_faded_accent_bar(
            canvas,
            rect(scene.preedit_pos.0, bar_y, bar_w, 2.2),
            bar_tl,
            bar_br,
        );
    }

    if let Some(mp) = scene.mode_pill {
        let (bg, border) = if scene.delete_mode {
            (
                theme.delete_banner_bg,
                with_alpha(theme.delete_pill_tl, 0.55),
            )
        } else if scene.pin_mode {
            (theme.pin_banner_bg, with_alpha(theme.pin_pill_tl, 0.55))
        } else {
            (theme.chip_bg, theme.chip_border)
        };
        fill_rounded_rect(canvas, mp, 6.5, bg);
        stroke_rounded_rect_vgrad(canvas, mp, 6.5, 0.9, border, with_alpha(border, 0.45));
    }

    if !scene.aux.is_empty() {
        if let Some(banner) = scene.aux_banner {
            let (bg, rim) = if scene.delete_mode {
                (
                    theme.delete_banner_bg,
                    with_alpha(theme.delete_pill_tl, 0.45),
                )
            } else {
                (theme.pin_banner_bg, with_alpha(theme.pin_pill_tl, 0.45))
            };
            fill_rounded_rect(canvas, banner, 7.0, bg);
            stroke_rounded_rect_vgrad(canvas, banner, 7.0, 0.85, rim, with_alpha(rim, 0.35));
        }
    }

    if let Some(dy) = scene.divider_y {
        draw_faded_divider(
            canvas,
            scene.card.x + 12.0,
            dy,
            scene.card.w - 24.0,
            theme.divider,
        );
    }

    let hovered_idx = match input.hovered {
        HitTarget::Candidate(idx) => Some(idx),
        _ => None,
    };
    let active_idx = 0u32;
    for item in &scene.items {
        let is_active = item.index == active_idx;
        let is_hover = hovered_idx == Some(item.index) && !is_active;
        if is_active {
            let (tl, br) = if scene.delete_mode {
                (theme.delete_pill_tl, theme.delete_pill_br)
            } else if scene.pin_mode {
                (theme.pin_pill_tl, theme.pin_pill_br)
            } else {
                (theme.active_pill_tl, theme.active_pill_br)
            };
            draw_luminous_pill(
                canvas,
                item.pill,
                9.5,
                tl,
                br,
                theme.active_pill_rim,
                theme.dark,
            );
            fill_rounded_rect(canvas, item.num_box, 5.5, theme.active_index_bg);
            stroke_rounded_rect_vgrad(
                canvas,
                item.num_box,
                5.5,
                0.7,
                with_alpha(theme.active_pill_rim, 0.55),
                with_alpha(theme.active_pill_rim, 0.15),
            );
        } else if is_hover {
            fill_rounded_rect(canvas, item.pill, 9.5, theme.hover_pill_bg);
            stroke_rounded_rect_vgrad(
                canvas,
                item.pill,
                9.5,
                0.85,
                theme.hover_pill_border,
                with_alpha(theme.hover_pill_border, 0.35),
            );
            fill_rounded_rect(canvas, item.num_box, 5.5, theme.hover_pill_bg);
        } else {
            fill_rounded_rect(canvas, item.num_box, 5.5, theme.chip_bg);
            stroke_rounded_rect_vgrad(
                canvas,
                item.num_box,
                5.5,
                0.65,
                theme.chip_border,
                with_alpha(theme.chip_border, 0.25),
            );
        }
    }

    if !scene.page_text.is_empty() {
        if let Some(prev) = scene.prev_rect {
            let hot = input.hovered == HitTarget::PagePrev;
            if hot {
                fill_rounded_rect(canvas, prev, 5.5, theme.hover_pill_bg);
            }
            let c = if hot {
                theme.text_primary
            } else {
                theme.text_muted
            };
            draw_chevron(
                canvas,
                prev.x + prev.w * 0.5,
                prev.y + prev.h * 0.5,
                8.5,
                true,
                c,
            );
        }
        if let Some(next) = scene.next_rect {
            let hot = input.hovered == HitTarget::PageNext;
            if hot {
                fill_rounded_rect(canvas, next, 5.5, theme.hover_pill_bg);
            }
            let c = if hot {
                theme.text_primary
            } else {
                theme.text_muted
            };
            draw_chevron(
                canvas,
                next.x + next.w * 0.5,
                next.y + next.h * 0.5,
                8.5,
                false,
                c,
            );
        }
    }

    // Phase 2: single batched PangoCairo pass for every text element on the card.
    with_text_frame(canvas, |canvas| {
        if !scene.preedit.is_empty() {
            let st = text_style(15.0, FontWeight::SemiBold, theme.preedit_fg);
            draw_line(
                canvas,
                scene.preedit_pos.0,
                scene.preedit_pos.1,
                &scene.preedit,
                st,
            );
        }
        if scene.mode_pill.is_some() {
            let fg = if scene.delete_mode {
                theme.delete_fg
            } else if scene.pin_mode {
                theme.pin_fg
            } else {
                theme.chip_fg
            };
            draw_line(
                canvas,
                scene.mode_pos.0,
                scene.mode_pos.1,
                &scene.mode_tag,
                text_style(11.0, FontWeight::SemiBold, fg),
            );
        }
        if !scene.aux.is_empty() {
            let fg = if scene.delete_mode {
                theme.delete_fg
            } else if scene.pin_mode {
                theme.pin_fg
            } else {
                theme.text_secondary
            };
            draw_line(
                canvas,
                scene.aux_pos.0,
                scene.aux_pos.1,
                &scene.aux,
                text_style(12.0, FontWeight::Medium, fg),
            );
        }
        const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        for item in &scene.items {
            let is_active = item.index == active_idx;
            let num_str = DIGITS[((item.index + 1) % 10) as usize];
            let num_fg = if is_active {
                theme.active_index_fg
            } else {
                theme.index_fg
            };
            let mut num_st = text_style(11.5, FontWeight::SemiBold, num_fg);
            num_st.mono_digits = true;
            draw_line(canvas, item.num_pos.0, item.num_pos.1, num_str, num_st);

            let word_fg = if is_active {
                theme.active_fg
            } else {
                theme.text_primary
            };
            let word_wt = if is_active {
                FontWeight::Medium
            } else {
                FontWeight::Regular
            };
            draw_line(
                canvas,
                item.word_pos.0,
                item.word_pos.1,
                &item.word,
                text_style(15.0, word_wt, word_fg),
            );
        }
        if !scene.page_text.is_empty() {
            let mut pst = text_style(11.5, FontWeight::Medium, theme.text_muted);
            pst.mono_digits = true;
            draw_line(
                canvas,
                scene.page_pos.0,
                scene.page_pos.1,
                &scene.page_text,
                pst,
            );
        }
    });
}
