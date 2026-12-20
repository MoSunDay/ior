//! Bridges live [`IorEngine`] state to the shared pure-Rust [`ior_cui`]
//! liquid-glass + Siri animation renderer and caches rendered framebuffers.

use ior_config::{UiRenderer, UiTheme, VoiceDock};
use ior_cui::anim::{self, AnimState};
use ior_cui::canvas::{copy_bgra_bytes_exact, new_canvas, Canvas};
use ior_cui::layout::{compute_layout, hit_test, LayoutScene};
use ior_cui::model::{unpack_audio_energy, CuiFrameInput, CuiPanelModel, HitTarget};
use ior_cui::render_cache::{self, RenderCache};
use ior_cui::theme::ThemeMode;

use crate::cui_cards::build_panel_model;
use crate::engine_state::{self, IorEngine};
use crate::host_panel;
use crate::host_state::ACT_UPDATE_UI;
use crate::opencoder;
use crate::voice;

/// Per-engine CUI renderer & animation cache (owned by [`IorEngine`]).
pub struct CuiSessionState {
    pub canvas: Canvas,
    pub bytes_buf: Vec<u8>,
    pub cache: RenderCache,
    pub anim: AnimState,
    pub scene: LayoutScene,
    pub last_model: CuiPanelModel,
    pub hovered: HitTarget,
    last_static_sig: Option<(ThemeMode, u16, u16, u32, u32, HitTarget)>,
    last_dims: RenderedDims,
}

/// Dimensions of a freshly rendered or cached CUI framebuffer.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderedDims {
    pub width_px: u32,
    pub height_px: u32,
    pub logical_w: u32,
    pub logical_h: u32,
}

/// Initializes a clean idle [`CuiSessionState`] and warms up fontconfig/Pango
/// off the keystroke hot path so the very first typed character never stalls.
pub fn new_cui_state() -> CuiSessionState {
    let white = ior_cui::color::rgb8(255, 255, 255);
    for (sz, wt, mono) in [
        (15.0, ior_cui::text::FontWeight::Regular, false),
        (15.0, ior_cui::text::FontWeight::Medium, false),
        (15.0, ior_cui::text::FontWeight::SemiBold, false),
        (11.5, ior_cui::text::FontWeight::SemiBold, true),
    ] {
        let mut st = ior_cui::text::text_style(sz, wt, white);
        st.mono_digits = mono;
        let _ = ior_cui::text::measure_line("你好a1", st);
    }
    CuiSessionState {
        canvas: new_canvas(1, 1, 1.0),
        bytes_buf: Vec::new(),
        cache: RenderCache::default(),
        anim: anim::new_anim_state(),
        scene: compute_layout(&CuiPanelModel::Hidden),
        last_model: CuiPanelModel::Hidden,
        hovered: HitTarget::None,
        last_static_sig: None,
        last_dims: RenderedDims::default(),
    }
}

/// Configured user UI scale multiplier from `[ui].scale_percent` (`0.75..=2.5`).
pub fn user_scale(engine: &IorEngine) -> f32 {
    (engine.user_config.ui.scale_percent.clamp(75, 250) as f32) / 100.0
}

/// Invalidates static and layout caches after hot config reloads (`[ui]`).
pub fn invalidate_cache(engine: &mut IorEngine) {
    engine.cui.last_static_sig = None;
    engine.cui.last_model = CuiPanelModel::Hidden;
    render_cache::clear_cache(&mut engine.cui.cache);
}

/// True when `[ui].renderer == "cui"`.
pub fn is_cui_enabled(engine: &IorEngine) -> bool {
    engine.user_config.ui.renderer == UiRenderer::Cui
}

/// Returns `1` for `"bottom_center"`, `0` for `"caret"`.
pub fn voice_dock_code(engine: &IorEngine) -> u32 {
    match engine.user_config.ui.voice_dock {
        VoiceDock::Caret => 0,
        VoiceDock::BottomCenter => 1,
    }
}

/// True when a voice dictation or OpenCoder voice-control overlay is active.
pub fn is_voice_overlay_active(engine: &IorEngine) -> bool {
    opencoder::phase(&engine.opencoder) != opencoder::STATE_IDLE
        || voice::phase(&engine.voice) != voice::STATE_IDLE
}

/// True when the host shell should keep a 60fps animation timer armed.
pub fn needs_animation(engine: &IorEngine) -> bool {
    if !engine.host.panel_visible {
        return false;
    }
    let model = build_panel_model(engine);
    anim::needs_animation(&model, &engine.cui.anim)
}

/// Target animation FPS configured in `[ui].animation_fps` (`15..=120`).
pub fn animation_fps(engine: &IorEngine) -> u32 {
    engine.user_config.ui.animation_fps.clamp(15, 120)
}

/// Latest lock-free packed audio energy (`u64`) for the active voice session.
pub fn active_audio_level_packed(engine: &IorEngine) -> u64 {
    if opencoder::phase(&engine.opencoder) != opencoder::STATE_IDLE {
        return opencoder::audio_level_packed(&engine.opencoder);
    }
    if voice::phase(&engine.voice) != voice::STATE_IDLE {
        return voice::audio_level_packed(&engine.voice);
    }
    0
}

/// Resets cached transient hover/animation state when the floating overlay hides.
pub fn hide_overlay(engine: &mut IorEngine) {
    engine.cui.hovered = HitTarget::None;
    engine.cui.last_model = CuiPanelModel::Hidden;
    engine.cui.scene = compute_layout(&CuiPanelModel::Hidden);
    engine.cui.last_static_sig = None;
    engine.cui.last_dims = RenderedDims::default();
    anim::reset_anim(&mut engine.cui.anim);
    render_cache::clear_cache(&mut engine.cui.cache);
}

/// Renders the current engine panel into `engine.cui.bytes_buf` (premultiplied
/// `[B, G, R, A]`) with integer backing scale (`w_px = logical_w * backing`,
/// required by Wayland `wl_surface_set_buffer_scale` and macOS Retina).
pub fn render_frame(
    engine: &mut IorEngine,
    display_scale: f32,
    system_dark: bool,
    now_ms: u64,
) -> RenderedDims {
    render_frame_inner(engine, display_scale, false, system_dark, now_ms)
}

/// Renders the current engine panel at an exact (possibly fractional, e.g. 1.5x)
/// physical pixel scale while keeping `logical_w`/`logical_h` in user-scaled
/// logical DIP units (used by X11/XWayland so fractional-DPI monitors match
/// native Wayland physical size pixel-for-pixel).
pub fn render_frame_exact(
    engine: &mut IorEngine,
    pixel_scale: f32,
    system_dark: bool,
    now_ms: u64,
) -> RenderedDims {
    render_frame_inner(engine, pixel_scale, true, system_dark, now_ms)
}

fn render_frame_inner(
    engine: &mut IorEngine,
    display_scale: f32,
    exact_fractional: bool,
    system_dark: bool,
    now_ms: u64,
) -> RenderedDims {
    let model = build_panel_model(engine);
    if matches!(model, CuiPanelModel::Hidden) {
        hide_overlay(engine);
        engine.cui.bytes_buf.clear();
        return RenderedDims::default();
    }

    let theme = match engine.user_config.ui.theme {
        UiTheme::Auto => {
            if system_dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }
        }
        UiTheme::Dark => ThemeMode::Dark,
        UiTheme::Light => ThemeMode::Light,
    };
    let opacity = (engine.user_config.ui.opacity.clamp(50, 100) as f32) / 100.0;
    let u_scale = user_scale(engine);

    let model_changed = model != engine.cui.last_model;
    if model_changed {
        engine.cui.scene = compute_layout(&model);
        engine.cui.last_model = model.clone();
        engine.cui.last_static_sig = None;
        if !matches!(model, CuiPanelModel::Candidate(_)) {
            engine.cui.hovered = HitTarget::None;
        }
    }

    let out_logical_w = ((engine.cui.scene.logical_w as f32) * u_scale)
        .round()
        .max(1.0) as u32;
    let out_logical_h = ((engine.cui.scene.logical_h as f32) * u_scale)
        .round()
        .max(1.0) as u32;
    let (target_w_px, target_h_px) = if exact_fractional {
        let raw_px = if display_scale.is_finite() && display_scale > 0.25 {
            display_scale.clamp(0.75, 3.0)
        } else {
            1.0
        };
        let eff = (raw_px * u_scale).clamp(0.75, 3.0);
        (
            ((engine.cui.scene.logical_w as f32) * eff).round().max(1.0) as u32,
            ((engine.cui.scene.logical_h as f32) * eff).round().max(1.0) as u32,
        )
    } else {
        // Keep pixel dimensions an exact integer multiple of `out_backing`
        // (prevents Wayland `wl_surface.commit` invalid_size errors).
        let raw_backing = if display_scale.is_finite() && display_scale > 0.25 {
            display_scale.clamp(1.0, 3.0)
        } else {
            1.0
        };
        let max_backing = (3.0 / u_scale).floor().clamp(1.0, 3.0) as u32;
        let out_backing = (raw_backing.round() as u32).clamp(1, max_backing);
        (
            out_logical_w.saturating_mul(out_backing),
            out_logical_h.saturating_mul(out_backing),
        )
    };
    let render_scale =
        ((target_w_px as f32) / (engine.cui.scene.logical_w.max(1) as f32)).clamp(0.75, 3.0);

    let raw_energy = unpack_audio_energy(active_audio_level_packed(engine));
    let step = anim::step_anim(
        &mut engine.cui.anim,
        &model,
        raw_energy,
        now_ms,
        theme == ThemeMode::Dark,
    );

    let static_sig = (
        theme,
        (opacity * 1000.0).round() as u16,
        (render_scale * 100.0).round() as u16,
        target_w_px,
        target_h_px,
        engine.cui.hovered,
    );
    let is_static = !anim::needs_animation(&model, &engine.cui.anim);
    if is_static
        && !model_changed
        && engine.cui.last_static_sig == Some(static_sig)
        && !engine.cui.bytes_buf.is_empty()
    {
        return engine.cui.last_dims;
    }

    let frame_input = CuiFrameInput {
        theme,
        opacity,
        scale: render_scale,
        time_sec: step.time_sec,
        energy: step.energy,
        hovered: engine.cui.hovered,
        fade_alpha: step.fade_alpha,
        siri_palette_override: step.palette_override,
    };
    render_cache::render_scene_cached(
        &mut engine.cui.cache,
        &mut engine.cui.canvas,
        &engine.cui.scene,
        &frame_input,
    );
    copy_bgra_bytes_exact(
        &engine.cui.canvas,
        target_w_px,
        target_h_px,
        &mut engine.cui.bytes_buf,
    );
    let dims = RenderedDims {
        width_px: target_w_px,
        height_px: target_h_px,
        logical_w: out_logical_w,
        logical_h: out_logical_h,
    };
    engine.cui.last_dims = dims;
    engine.cui.last_static_sig = is_static.then_some(static_sig);

    dims
}

/// Updates pointer hover target in logical surface coordinates; returns `true`
/// if visual hover state changed and the host should repaint.
pub fn pointer_move(engine: &mut IorEngine, logical_x: f32, logical_y: f32) -> bool {
    let inv = 1.0 / user_scale(engine);
    let next = hit_test(&engine.cui.scene, logical_x * inv, logical_y * inv);
    if next != engine.cui.hovered {
        engine.cui.hovered = next;
        engine.cui.last_static_sig = None;
        true
    } else {
        false
    }
}

/// Clears hover target when the pointer exits the overlay surface.
pub fn pointer_leave(engine: &mut IorEngine) -> bool {
    if engine.cui.hovered != HitTarget::None {
        engine.cui.hovered = HitTarget::None;
        engine.cui.last_static_sig = None;
        true
    } else {
        false
    }
}

/// Dispatches a left-button click at `(logical_x, logical_y)` and returns the
/// resulting `IOR_HOST_ACT_*` action bitmask for the host shell to execute.
pub fn pointer_click(engine: &mut IorEngine, logical_x: f32, logical_y: f32) -> u32 {
    let inv = 1.0 / user_scale(engine);
    match hit_test(&engine.cui.scene, logical_x * inv, logical_y * inv) {
        HitTarget::Candidate(idx) => {
            engine.cui.hovered = HitTarget::None;
            host_panel::select_candidate(engine, idx)
        }
        HitTarget::PagePrev => {
            if engine_state::page_prev(engine) {
                engine.cui.last_static_sig = None;
                ACT_UPDATE_UI | host_panel::refresh_panel(engine)
            } else {
                0
            }
        }
        HitTarget::PageNext => {
            if engine_state::page_next(engine) {
                engine.cui.last_static_sig = None;
                ACT_UPDATE_UI | host_panel::refresh_panel(engine)
            } else {
                0
            }
        }
        HitTarget::None => 0,
    }
}
