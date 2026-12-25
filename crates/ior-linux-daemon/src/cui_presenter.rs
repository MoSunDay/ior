//! Unified Linux CUI overlay coordinator bridging `ior_ffi::cui_bridge` with
//! `cui_wl` (`popup_v2` / `panel_v1` / `layer_shell`) and `cui_x11` (ARGB32).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Renders directly into `engine.cui.bytes_buf` with zero extra pixel copies,
//! routes pointer hover/click events back into `DaemonController`, and computes
//! exact one-shot animation timer intervals for `sys_loop`.

use ior_cui::layout::{SHADOW_PAD_BOTTOM, SHADOW_PAD_TOP, SHADOW_PAD_X};
use ior_engine::cui_bridge;

use crate::controller;
use crate::controller_types::{
    has_valid_cursor_rect, ControllerEffect, CursorRect, DaemonController, FrontendKind, IcId,
};
use crate::cui_anchor::{self, CuiAnchorInput, DarkThemeCache};
use crate::cui_wl::{self, CuiFrame, CuiPixelSource, CuiPlacement, CuiPointerEvent, CuiWlState};
use crate::cui_wl_shm;
use crate::cui_x11::{self, CuiX11State, X11ScaleInput};
use crate::wl_im_v2;
use crate::wl_session::{self, WlSession};

pub use crate::cui_anchor::{select_cui_route, CuiRouteInput, CuiRouteTarget};

/// Result of one [`present_for_ic`] render + submit cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentOutcome {
    pub presented: bool,
    pub route: CuiRouteTarget,
    pub next_anim_ms: Option<u64>,
}

/// Owned unified Wayland + X11 CUI overlay coordinator.
pub struct CuiPresenter {
    pub wl: Box<CuiWlState>,
    pub x11: Option<CuiX11State>,
    pub dark_cache: DarkThemeCache,
    pub visible: bool,
    pub anim_interval_ms: Option<u64>,
    pub has_wayland: bool,
    pub wl_output_w: i32,
    pub wl_output_h: i32,
    pub wl_output_logical_w: i32,
    pub wl_output_logical_h: i32,
    pub wl_output_scale: i32,
    pub wl_output_exact_scale: f64,
    pub last_presented: Option<(u64, CuiRouteTarget, usize, CuiPlacement)>,
}

impl Drop for CuiPresenter {
    fn drop(&mut self) {
        destroy_presenter(self);
    }
}

/// Allocates a headless idle `CuiPresenter`.
pub fn new_presenter() -> CuiPresenter {
    CuiPresenter {
        wl: cui_wl::new_cui_wl(),
        x11: None,
        dark_cache: DarkThemeCache::default(),
        visible: false,
        anim_interval_ms: None,
        has_wayland: false,
        wl_output_w: 1920,
        wl_output_h: 1080,
        wl_output_logical_w: 0,
        wl_output_logical_h: 0,
        wl_output_scale: 1,
        wl_output_exact_scale: 0.0,
        last_presented: None,
    }
}

/// Attaches the Wayland overlay backend to an existing `WlSession`.
///
/// # Safety
/// `sess` must outlive `pres` (call [`destroy_presenter`] before `destroy_session`).
pub unsafe fn attach_wayland(pres: &mut CuiPresenter, sess: &WlSession) {
    if sess.display.is_null() {
        return;
    }
    cui_wl::bind_from_session(&mut pres.wl, sess.display, &sess.globals);
    pres.has_wayland = true;
    pres.last_presented = None;
    sync_output_metrics(pres, sess);
}

/// Attaches an optional X11/XWayland overlay backend.
pub fn attach_x11(pres: &mut CuiPresenter, x11: Option<CuiX11State>) {
    pres.x11 = x11;
    pres.last_presented = None;
}

/// Refreshes cached Wayland physical output dimensions, integer & exact
/// fractional HiDPI scale, and seat pointer attachment.
pub fn sync_output_metrics(pres: &mut CuiPresenter, sess: &WlSession) {
    let prev = (
        pres.wl_output_w,
        pres.wl_output_h,
        pres.wl_output_logical_w,
        pres.wl_output_logical_h,
        pres.wl_output_scale,
        pres.wl_output_exact_scale.to_bits(),
    );
    if let Some(out) = sess.outputs.first() {
        pres.wl_output_scale = out.scale.max(1);
        pres.wl_output_w = if out.width > 0 { out.width } else { 1920 };
        pres.wl_output_h = if out.height > 0 { out.height } else { 1080 };
        pres.wl_output_logical_w = out.logical_width;
        pres.wl_output_logical_h = out.logical_height;
        pres.wl_output_exact_scale = wl_session::output_exact_scale(out);
    } else {
        let (lw, lh, sc) = wl_session::primary_output_metrics(sess);
        pres.wl_output_scale = sc.max(1);
        pres.wl_output_w = lw * pres.wl_output_scale;
        pres.wl_output_h = lh * pres.wl_output_scale;
        pres.wl_output_logical_w = 0;
        pres.wl_output_logical_h = 0;
        pres.wl_output_exact_scale = 0.0;
    }
    let next = (
        pres.wl_output_w,
        pres.wl_output_h,
        pres.wl_output_logical_w,
        pres.wl_output_logical_h,
        pres.wl_output_scale,
        pres.wl_output_exact_scale.to_bits(),
    );
    if next != prev {
        pres.last_presented = None;
    }
    if pres.has_wayland && !sess.globals.seat.is_null() {
        unsafe { cui_wl::sync_seat_pointer(&mut pres.wl, sess.globals.seat_caps) };
    }
}

/// Renders the current panel for `ic` via `ior_ffi::cui_bridge` (zero extra copy)
/// and presents it to the optimal Wayland or X11 overlay backend.
pub fn present_for_ic(
    pres: &mut CuiPresenter,
    ctrl: &mut DaemonController,
    ic: IcId,
    sess: Option<&WlSession>,
    now_ms: u64,
) -> PresentOutcome {
    if !cui_bridge::is_cui_enabled(&ctrl.engine) {
        hide_presenter(pres, ctrl);
        return empty_outcome();
    }
    let (frontend, is_x11_ic, cursor) = ctrl.ics.get(&ic).map_or(
        (FrontendKind::WaylandV1, false, CursorRect::default()),
        |r| (r.frontend, r.is_x11, r.cursor),
    );
    let has_caret = has_valid_cursor_rect(cursor);
    let voice_mode = cui_bridge::is_voice_overlay_active(&ctrl.engine);
    let voice_bottom = cui_bridge::voice_dock_code(&ctrl.engine) == 1;
    let want_caret = !voice_mode || !voice_bottom;

    let im_v2_proxy = sess
        .map(|s| wl_im_v2::im_v2_proxy(&s.im_v2))
        .unwrap_or(std::ptr::null_mut());
    let route = select_cui_route(CuiRouteInput {
        frontend,
        is_x11_ic,
        want_caret,
        has_caret,
        has_wayland: pres.has_wayland,
        has_popup_v2: !im_v2_proxy.is_null(),
        has_panel_v1: !pres.wl.input_panel_v1.is_null(),
        has_layer_shell: !pres.wl.layer_shell_v1.is_null(),
        has_x11: pres.x11.is_some(),
    });
    if route == CuiRouteTarget::None {
        pres.visible = false;
        pres.anim_interval_ms = None;
        pres.last_presented = None;
        return empty_outcome();
    }

    let use_x11 = route == CuiRouteTarget::X11;
    if use_x11 {
        if let Some(x11) = pres.x11.as_mut() {
            cui_x11::refresh_xft_dpi_if_unset(x11);
        }
    }
    let (screen_w, screen_h, scale) = compute_render_metrics(pres, use_x11, cursor.scale_factor);
    let sys_dark = if ctrl.engine.user_config.ui.theme == ior_config::UiTheme::Auto {
        cui_anchor::detect_linux_system_dark(&mut pres.dark_cache, now_ms)
    } else {
        ctrl.engine.user_config.ui.theme == ior_config::UiTheme::Dark
    };
    let dims = if use_x11 {
        cui_bridge::render_frame_exact_canvas(&mut ctrl.engine, scale as f32, sys_dark, now_ms)
    } else {
        cui_bridge::render_frame_canvas(&mut ctrl.engine, scale as f32, sys_dark, now_ms)
    };
    if dims.width_px == 0
        || dims.height_px == 0
        || dims.logical_w == 0
        || dims.logical_h == 0
        || ctrl.engine.cui.canvas.pixels.is_empty()
    {
        hide_presenter(pres, ctrl);
        return empty_outcome();
    }

    let anchor = build_anchor_input(
        pres,
        &ctrl.engine,
        dims,
        cursor,
        has_caret,
        voice_mode,
        voice_bottom,
        use_x11,
        screen_w,
        screen_h,
    );
    let placement = cui_anchor::compute_cui_anchor(&anchor);
    let present_key = (dims.generation, route, im_v2_proxy as usize, placement);
    if pres.visible && dims.generation != 0 && pres.last_presented == Some(present_key) {
        let next_anim_ms = if cui_bridge::needs_animation(&ctrl.engine) {
            let fps = cui_bridge::animation_fps(&ctrl.engine).clamp(15, 120);
            Some((1_000u64 / u64::from(fps)).max(8))
        } else {
            None
        };
        pres.anim_interval_ms = next_anim_ms;
        return PresentOutcome {
            presented: true,
            route,
            next_anim_ms,
        };
    }

    let frame = CuiFrame {
        pixels: CuiPixelSource::CanvasU32 {
            pixels: &ctrl.engine.cui.canvas.pixels,
            width: ctrl.engine.cui.canvas.width,
            height: ctrl.engine.cui.canvas.height,
        },
        width_px: dims.width_px,
        height_px: dims.height_px,
        logical_w: dims.logical_w,
        logical_h: dims.logical_h,
        dirty_rects: &dims.dirty_rects[..usize::from(dims.dirty_count)],
    };

    let (ok, actual_route) = dispatch_present(pres, route, im_v2_proxy, frame, placement);
    pres.visible = ok;
    pres.last_presented = if ok && dims.generation != 0 {
        Some((
            dims.generation,
            actual_route,
            im_v2_proxy as usize,
            placement,
        ))
    } else {
        None
    };
    let next_anim_ms = if ok && cui_bridge::needs_animation(&ctrl.engine) {
        let fps = cui_bridge::animation_fps(&ctrl.engine).clamp(15, 120);
        Some((1_000u64 / u64::from(fps)).max(8))
    } else {
        None
    };
    pres.anim_interval_ms = next_anim_ms;
    PresentOutcome {
        presented: ok,
        route: actual_route,
        next_anim_ms,
    }
}

/// Hides Wayland + X11 surfaces, clears `cui_bridge` cache, and disarms animation.
pub fn hide_presenter(pres: &mut CuiPresenter, ctrl: &mut DaemonController) {
    if pres.has_wayland {
        cui_wl::hide_cui_wl(&mut pres.wl);
    }
    if let Some(x11) = pres.x11.as_mut() {
        cui_x11::hide_cui_x11(x11);
    }
    cui_bridge::hide_overlay(&mut ctrl.engine);
    pres.visible = false;
    pres.anim_interval_ms = None;
    pres.last_presented = None;
}

/// Reclaims idle CUI heap buffers (`RenderCache`, `Canvas`, `bytes_buf`, text
/// caches, X11 `last_frame`, and non-busy Wayland SHM slots) without touching
/// any compositor-owned busy buffer. Returns reclaimed SHM slot count.
pub fn reclaim_idle_memory(pres: &mut CuiPresenter, ctrl: &mut DaemonController) -> usize {
    if !pres.visible {
        cui_bridge::trim_idle_memory(&mut ctrl.engine);
        if let Some(x11) = pres.x11.as_mut() {
            if !x11.mapped {
                x11.last_frame.clear();
                x11.last_frame.shrink_to_fit();
            }
        }
    }
    cui_wl_shm::reclaim_idle_slots(&mut pres.wl.shm_buf)
}

/// Drains pointer hover/leave/click events from Wayland & X11 into `ctrl`.
pub fn pump_pointer_events(
    pres: &mut CuiPresenter,
    ctrl: &mut DaemonController,
) -> Vec<ControllerEffect> {
    let mut raw = cui_wl::drain_pointer_events(&mut pres.wl);
    if let Some(x11) = pres.x11.as_mut() {
        raw.extend(cui_x11::drain_pointer_events(x11));
    }
    let mut effects = Vec::new();
    for ev in raw {
        match ev {
            CuiPointerEvent::Move { x, y } => effects.extend(controller::pointer_move(ctrl, x, y)),
            CuiPointerEvent::Leave => effects.extend(controller::pointer_leave(ctrl)),
            CuiPointerEvent::Click { x, y } => {
                effects.extend(controller::pointer_click(ctrl, x, y))
            }
        }
    }
    effects
}

/// Destroys Wayland and X11 overlay resources safely.
pub fn destroy_presenter(pres: &mut CuiPresenter) {
    cui_wl::destroy_cui_wl(&mut pres.wl);
    if let Some(mut x11) = pres.x11.take() {
        cui_x11::destroy_cui_x11(&mut x11);
    }
    pres.has_wayland = false;
    pres.visible = false;
    pres.anim_interval_ms = None;
    pres.last_presented = None;
}

fn empty_outcome() -> PresentOutcome {
    PresentOutcome {
        presented: false,
        route: CuiRouteTarget::None,
        next_anim_ms: None,
    }
}

fn compute_render_metrics(pres: &CuiPresenter, use_x11: bool, ic_scale: f64) -> (i32, i32, f64) {
    if use_x11 {
        if let Some(x11) = pres.x11.as_ref() {
            let scale = cui_x11::compute_x11_pixel_scale(X11ScaleInput {
                has_wayland: pres.has_wayland,
                wayland_output_w: pres.wl_output_w,
                wayland_output_scale: pres.wl_output_scale,
                wayland_exact_scale: pres.wl_output_exact_scale,
                x11_screen_w: x11.screen_w,
                x11_dpi_scale: x11.dpi_scale,
                ic_scale_factor: ic_scale,
            });
            return (x11.screen_w.max(320), x11.screen_h.max(240), scale);
        }
    }
    if pres.has_wayland {
        let sc = pres.wl_output_scale.max(1);
        let scale = f64::from(sc).max(ic_scale).round().max(1.0);
        let lw = if pres.wl_output_logical_w > 0 {
            pres.wl_output_logical_w
        } else {
            pres.wl_output_w / sc
        };
        let lh = if pres.wl_output_logical_h > 0 {
            pres.wl_output_logical_h
        } else {
            pres.wl_output_h / sc
        };
        return (lw.max(320), lh.max(240), scale);
    }
    (1920, 1080, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn build_anchor_input(
    pres: &CuiPresenter,
    engine: &ior_engine::engine_state::IorEngine,
    dims: cui_bridge::RenderedDims,
    cursor: CursorRect,
    has_caret: bool,
    voice_mode: bool,
    voice_bottom: bool,
    use_x11: bool,
    mut screen_w: i32,
    mut screen_h: i32,
) -> CuiAnchorInput {
    let u_scale = cui_bridge::user_scale(engine).max(0.75);
    let (panel_w, panel_h, pad_mult) = if use_x11 {
        let px_ratio = dims.width_px as f32 / dims.logical_w.max(1) as f32;
        (dims.width_px, dims.height_px, u_scale * px_ratio)
    } else {
        (dims.logical_w, dims.logical_h, u_scale)
    };
    if has_caret && !use_x11 && pres.has_wayland {
        if cursor.x > screen_w - 32 {
            screen_w = screen_w.max(pres.wl_output_w);
        }
        if cursor.y > screen_h - 32 {
            screen_h = screen_h.max(pres.wl_output_h);
        }
    }
    CuiAnchorInput {
        screen_w,
        screen_h,
        panel_w,
        panel_h,
        caret_x: cursor.x,
        caret_y: cursor.y,
        caret_w: cursor.width,
        caret_h: cursor.height,
        has_caret,
        voice_mode,
        voice_dock_bottom_center: voice_bottom,
        shadow_pad_x: SHADOW_PAD_X * pad_mult,
        shadow_pad_top: SHADOW_PAD_TOP * pad_mult,
        shadow_pad_bottom: SHADOW_PAD_BOTTOM * pad_mult,
    }
}

fn dispatch_present(
    pres: &mut CuiPresenter,
    route: CuiRouteTarget,
    im_v2_proxy: *mut crate::wl_proto::WlProxy,
    frame: CuiFrame<'_>,
    placement: crate::cui_wl::CuiPlacement,
) -> (bool, CuiRouteTarget) {
    let primary_ok = match route {
        CuiRouteTarget::PopupV2 => {
            if let Some(x11) = pres.x11.as_mut() {
                cui_x11::hide_cui_x11(x11);
            }
            unsafe { cui_wl::present_popup_v2(&mut pres.wl, im_v2_proxy, frame, placement) }
        }
        CuiRouteTarget::PanelV1 => {
            if let Some(x11) = pres.x11.as_mut() {
                cui_x11::hide_cui_x11(x11);
            }
            cui_wl::present_panel_v1(&mut pres.wl, frame, placement)
        }
        CuiRouteTarget::X11 => {
            if pres.has_wayland {
                cui_wl::hide_cui_wl(&mut pres.wl);
            }
            pres.x11
                .as_mut()
                .is_some_and(|x11| cui_x11::present_cui_x11(x11, frame, placement))
        }
        CuiRouteTarget::LayerShell => {
            if let Some(x11) = pres.x11.as_mut() {
                cui_x11::hide_cui_x11(x11);
            }
            cui_wl::present_layer_shell(&mut pres.wl, frame, placement)
        }
        CuiRouteTarget::None => false,
    };
    if primary_ok {
        return (true, route);
    }
    if route != CuiRouteTarget::LayerShell
        && pres.has_wayland
        && !pres.wl.layer_shell_v1.is_null()
        && cui_wl::present_layer_shell(&mut pres.wl, frame, placement)
    {
        return (true, CuiRouteTarget::LayerShell);
    }
    (false, CuiRouteTarget::None)
}
