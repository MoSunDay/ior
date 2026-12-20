//! Static glass-card & text layer cache for zero-jank 60fps Siri animation.
//!
//! While a voice dictation or OpenCoder overlay is animating at 60fps, the
//! frosted glass card, multi-layer drop shadows, status chips, and Pango/CoreText
//! text rows stay identical across frames until new transcript tokens arrive or
//! a phase palette cross-fade advances. Caching the static base framebuffer
//! reduces steady-state 60fps work to a fast slice copy + compact Siri shaders.

use crate::canvas::{new_canvas, scale_canvas_alpha, Canvas};
use crate::color::Color;
use crate::layout::{LayoutKind, LayoutScene};
use crate::model::CuiFrameInput;
use crate::render::render_scene;
use crate::render_voice::{render_voice_dynamic, render_voice_static};
use crate::theme::{SiriPalette, ThemeMode};

#[derive(Debug, Clone, PartialEq)]
struct StaticKey {
    theme: ThemeMode,
    opacity_q: u16,
    scale_q: u16,
    palette_sig: Option<[u8; 16]>,
    scene: LayoutScene,
}

/// Reusable static framebuffer cache owned by a host CUI session.
#[derive(Debug, Clone, Default)]
pub struct RenderCache {
    key: Option<StaticKey>,
    base: Option<Canvas>,
}

/// Clears any cached static framebuffer (e.g. when hiding the panel or reloading config).
pub fn clear_cache(cache: &mut RenderCache) {
    cache.key = None;
}

fn q8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn color_sig(c: Color) -> [u8; 4] {
    [q8(c.r), q8(c.g), q8(c.b), q8(c.a)]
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

/// Renders `scene` into `out`, reusing `cache` for static glass & typography
/// layers on 60fps voice animation frames and smoothly applying `fade_alpha`.
pub fn render_scene_cached(
    cache: &mut RenderCache,
    out: &mut Canvas,
    scene: &LayoutScene,
    input: &CuiFrameInput,
) {
    let LayoutKind::Voice(ref voice) = scene.kind else {
        cache.key = None;
        render_scene(out, scene, input);
        return;
    };

    let want = StaticKey {
        theme: input.theme,
        opacity_q: (input.opacity.clamp(0.0, 1.0) * 1000.0).round() as u16,
        scale_q: (input.scale.clamp(0.75, 3.0) * 100.0).round() as u16,
        palette_sig: palette_signature(input.siri_palette_override),
        scene: scene.clone(),
    };

    let hit = cache.key.as_ref() == Some(&want) && cache.base.is_some();
    if !hit {
        let base = cache
            .base
            .get_or_insert_with(|| new_canvas(scene.logical_w, scene.logical_h, input.scale));
        render_voice_static(base, scene, voice, input);
        cache.key = Some(want);
    }

    if let Some(ref base) = cache.base {
        out.width = base.width;
        out.height = base.height;
        out.logical_w = base.logical_w;
        out.logical_h = base.logical_h;
        out.scale = base.scale;
        out.pixels.clear();
        out.pixels.extend_from_slice(&base.pixels);
        render_voice_dynamic(out, voice, input);
        scale_canvas_alpha(out, input.fade_alpha);
    }
}
