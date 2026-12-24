//! Two-tier static framebuffer cache for CUI rendering:
//! - Candidate cards cache BOTH the Liquid Glass shell (`cand_shell`, reused
//!   across same-size typing frames) AND the full non-hovered card (`cand_base`,
//!   reused on mouse hover frames via a tiny single-item hover patch).
//! - Voice/OpenCoder overlays cache the full static glass+text base across 60fps
//!   Siri orb & silk wave animation frames, using partial dirty-rect restore
//!   (`top_shimmer` / `orb` / `wave` ~18-22% area) on consecutive steady frames.

use crate::canvas::{new_canvas, scale_canvas_alpha, Canvas, RectF};
use crate::color::Color;
use crate::layout::{LayoutKind, LayoutScene, VoiceScene};
use crate::model::{CuiFrameInput, HitTarget};
use crate::render::{
    render_candidate_hover_patch, render_candidate_overlay, render_candidate_shell, render_scene,
};
use crate::render_voice::{render_voice_dynamic, render_voice_static};
use crate::theme::{SiriPalette, ThemeMode};

#[derive(Debug, Clone, PartialEq)]
struct VoiceStaticKey {
    theme: ThemeMode,
    opacity_q: u16,
    scale_q: u16,
    palette_sig: Option<[u8; 16]>,
    scene: LayoutScene,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CandShellKey {
    theme: ThemeMode,
    opacity_q: u16,
    scale_q: u16,
    logical_w: u32,
    logical_h: u32,
    card_q: [i32; 4],
    mode_kind: u8,
}

#[derive(Debug, Clone, PartialEq)]
struct CandBaseKey {
    shell: CandShellKey,
    scene: LayoutScene,
}

/// Reusable two-tier static framebuffer cache owned by a host CUI session.
#[derive(Debug, Clone, Default)]
pub struct RenderCache {
    voice_key: Option<VoiceStaticKey>,
    voice_base: Option<Canvas>,
    voice_prev_valid: bool,
    voice_prev_out_ptr: usize,
    cand_shell_key: Option<CandShellKey>,
    cand_shell: Option<Canvas>,
    cand_base_key: Option<CandBaseKey>,
    cand_base: Option<Canvas>,
    last_dirty_rects: [[u32; 4]; 4],
    dirty_rect_count: u8,
}

/// Invalidates cached keys while retaining pre-allocated canvas backing memory.
pub fn clear_cache(cache: &mut RenderCache) {
    cache.voice_key = None;
    cache.voice_prev_valid = false;
    cache.voice_prev_out_ptr = 0;
    cache.cand_shell_key = None;
    cache.cand_base_key = None;
    cache.dirty_rect_count = 0;
}

/// Releases all cached static `Canvas` buffers back to the allocator (idle trim).
pub fn release_buffers(cache: &mut RenderCache) {
    clear_cache(cache);
    cache.voice_base = None;
    cache.cand_shell = None;
    cache.cand_base = None;
}

/// Physical pixel damage rectangles (`[x, y, w, h]`) modified by the most
/// recent [`render_scene_cached`] call (1..=3 partial rects on steady 60fps
/// voice frames, or full framebuffer rect otherwise).
pub fn last_dirty_rects(cache: &RenderCache) -> &[[u32; 4]] {
    &cache.last_dirty_rects[..usize::from(cache.dirty_rect_count)]
}

fn set_full_dirty(cache: &mut RenderCache, w: u32, h: u32) {
    if w > 0 && h > 0 {
        cache.last_dirty_rects[0] = [0, 0, w, h];
        cache.dirty_rect_count = 1;
    } else {
        cache.dirty_rect_count = 0;
    }
}

fn q8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn color_sig(c: Color) -> [u8; 4] {
    [q8(c.r), q8(c.g), q8(c.b), q8(c.a)]
}

fn rect_q(r: RectF) -> [i32; 4] {
    [
        (r.x * 16.0).round() as i32,
        (r.y * 16.0).round() as i32,
        (r.w * 16.0).round() as i32,
        (r.h * 16.0).round() as i32,
    ]
}

fn palette_signature(p: Option<SiriPalette>) -> Option<[u8; 16]> {
    let p = p?;
    let a = color_sig(p.c0);
    let b = color_sig(p.ambient_glow);
    let c = color_sig(p.badge_bg);
    let d = color_sig(p.badge_fg);
    Some([
        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1], d[2],
        d[3],
    ])
}

fn copy_canvas(dst: &mut Canvas, src: &Canvas) {
    dst.width = src.width;
    dst.height = src.height;
    dst.logical_w = src.logical_w;
    dst.logical_h = src.logical_h;
    dst.scale = src.scale;
    if dst.pixels.len() == src.pixels.len() {
        dst.pixels.copy_from_slice(&src.pixels);
    } else {
        dst.pixels.clear();
        dst.pixels.extend_from_slice(&src.pixels);
    }
}

fn copy_canvas_rect(dst: &mut Canvas, src: &Canvas, r: [u32; 4]) {
    let [x, y, w, h] = r;
    if w == 0 || h == 0 {
        return;
    }
    let cw = dst.width as usize;
    let x0 = x as usize;
    let span = w as usize;
    for py in y..(y + h) {
        let off = (py as usize) * cw + x0;
        dst.pixels[off..off + span].copy_from_slice(&src.pixels[off..off + span]);
    }
}

/// Computes exact physical pixel bounding rects (`[x, y, w, h]`) touched by
/// `render_voice_dynamic` (`top_shimmer`, `siri_orb`, `siri_wave`).
fn compute_voice_dirty_rects(
    scene: &VoiceScene,
    width: u32,
    height: u32,
    scale: f32,
) -> ([[u32; 4]; 4], u8) {
    let mut rects = [[0u32; 4]; 4];
    let mut n = 0usize;
    let wf = width as f32;
    let hf = height as f32;

    let mut push = |x0: u32, y0: u32, x1: u32, y1: u32| {
        if x1 > x0 && y1 > y0 && n < 4 {
            rects[n] = [x0, y0, x1 - x0, y1 - y0];
            n += 1;
        }
    };

    if !scene.is_error && scene.card.w > 20.0 {
        let x0 = ((scene.card.x + 2.0) * scale).floor().max(0.0) as u32;
        let x1 = ((scene.card.x + scene.card.w - 2.0) * scale).ceil().min(wf) as u32;
        let y0 = ((scene.card.y - 1.0) * scale).floor().max(0.0) as u32;
        let y1 = ((scene.card.y + 6.0) * scale).ceil().min(hf) as u32;
        push(x0, y0, x1, y1);
    }

    if scene.siri_orb && scene.orb_radius > 2.0 {
        let pcx = scene.orb_center.0 * scale;
        let pcy = scene.orb_center.1 * scale;
        let halo_r = scene.orb_radius * scale * 1.56;
        let x0 = (pcx - halo_r).floor().max(0.0) as u32;
        let y0 = (pcy - halo_r).floor().max(0.0) as u32;
        let x1 = (pcx + halo_r).ceil().min(wf) as u32;
        let y1 = (pcy + halo_r).ceil().min(hf) as u32;
        push(x0, y0, x1, y1);
    }

    if let Some(wr) = scene.wave_rect {
        if wr.w > 8.0 && wr.h > 4.0 {
            let x0 = (wr.x * scale).floor().max(0.0) as u32;
            let y0 = (wr.y * scale).floor().max(0.0) as u32;
            let x1 = ((wr.x + wr.w) * scale).ceil().min(wf) as u32;
            let y1 = ((wr.y + wr.h) * scale).ceil().min(hf) as u32;
            push(x0, y0, x1, y1);
        }
    }

    (rects, n as u8)
}

/// Renders `scene` into `out`, reusing `cache` for both candidate Liquid Glass
/// shells + non-hovered cards and 60fps voice static layers.
pub fn render_scene_cached(
    cache: &mut RenderCache,
    out: &mut Canvas,
    scene: &LayoutScene,
    input: &CuiFrameInput,
) {
    match &scene.kind {
        LayoutKind::Empty => {
            cache.voice_key = None;
            cache.voice_prev_valid = false;
            cache.voice_prev_out_ptr = 0;
            render_scene(out, scene, input);
            set_full_dirty(cache, out.width, out.height);
        }
        LayoutKind::Candidate(cand) => {
            cache.voice_key = None;
            cache.voice_prev_valid = false;
            cache.voice_prev_out_ptr = 0;
            if input.fade_alpha.clamp(0.0, 1.0) <= 0.001 {
                render_scene(out, scene, input);
                set_full_dirty(cache, out.width, out.height);
                return;
            }
            let mode_kind = if cand.delete_mode {
                1
            } else if cand.pin_mode {
                2
            } else {
                0
            };
            let shell_key = CandShellKey {
                theme: input.theme,
                opacity_q: (input.opacity.clamp(0.0, 1.0) * 1000.0).round() as u16,
                scale_q: (input.scale.clamp(0.75, 3.0) * 100.0).round() as u16,
                logical_w: scene.logical_w,
                logical_h: scene.logical_h,
                card_q: rect_q(cand.card),
                mode_kind,
            };
            let base_key = CandBaseKey {
                shell: shell_key,
                scene: scene.clone(),
            };
            let base_hit =
                cache.cand_base_key.as_ref() == Some(&base_key) && cache.cand_base.is_some();
            if !base_hit {
                let shell_hit =
                    cache.cand_shell_key == Some(shell_key) && cache.cand_shell.is_some();
                if !shell_hit {
                    let shell = cache.cand_shell.get_or_insert_with(|| {
                        new_canvas(scene.logical_w, scene.logical_h, input.scale)
                    });
                    render_candidate_shell(shell, scene, cand, input);
                    cache.cand_shell_key = Some(shell_key);
                }
                if let Some(ref shell) = cache.cand_shell {
                    let base = cache.cand_base.get_or_insert_with(|| {
                        new_canvas(scene.logical_w, scene.logical_h, input.scale)
                    });
                    copy_canvas(base, shell);
                    let neutral = CuiFrameInput {
                        hovered: HitTarget::None,
                        fade_alpha: 1.0,
                        ..*input
                    };
                    render_candidate_overlay(base, cand, &neutral);
                    cache.cand_base_key = Some(base_key);
                }
            }
            if let Some(ref base) = cache.cand_base {
                copy_canvas(out, base);
                render_candidate_hover_patch(out, cand, input);
                scale_canvas_alpha(out, input.fade_alpha);
            }
            set_full_dirty(cache, out.width, out.height);
        }
        LayoutKind::Voice(voice) => {
            let want = VoiceStaticKey {
                theme: input.theme,
                opacity_q: (input.opacity.clamp(0.0, 1.0) * 1000.0).round() as u16,
                scale_q: (input.scale.clamp(0.75, 3.0) * 100.0).round() as u16,
                palette_sig: palette_signature(input.siri_palette_override),
                scene: scene.clone(),
            };
            let hit = cache.voice_key.as_ref() == Some(&want) && cache.voice_base.is_some();
            if !hit {
                let base = cache.voice_base.get_or_insert_with(|| {
                    new_canvas(scene.logical_w, scene.logical_h, input.scale)
                });
                render_voice_static(base, scene, voice, input);
                cache.voice_key = Some(want);
                cache.voice_prev_valid = false;
            }
            let fade = input.fade_alpha.clamp(0.0, 1.0);
            if let Some(ref base) = cache.voice_base {
                let can_partial = hit
                    && cache.voice_prev_valid
                    && fade >= 0.999
                    && out.width == base.width
                    && out.height == base.height
                    && out.pixels.len() == base.pixels.len()
                    && cache.voice_prev_out_ptr == out.pixels.as_ptr() as usize;

                if can_partial {
                    let (rects, count) =
                        compute_voice_dirty_rects(voice, base.width, base.height, base.scale);
                    for &r in &rects[..usize::from(count)] {
                        copy_canvas_rect(out, base, r);
                    }
                    render_voice_dynamic(out, voice, input);
                    cache.last_dirty_rects = rects;
                    cache.dirty_rect_count = count;
                    cache.voice_prev_valid = true;
                    cache.voice_prev_out_ptr = out.pixels.as_ptr() as usize;
                } else {
                    copy_canvas(out, base);
                    render_voice_dynamic(out, voice, input);
                    scale_canvas_alpha(out, fade);
                    set_full_dirty(cache, out.width, out.height);
                    cache.voice_prev_valid = fade >= 0.999;
                    cache.voice_prev_out_ptr = out.pixels.as_ptr() as usize;
                }
            }
        }
    }
}
