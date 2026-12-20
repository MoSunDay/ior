//! Pure CUI overlay anchor placement calculator and zero-subprocess dark-theme
//! detector with 10-second TTL cache.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! 100% behavioral parity with `crates/fcitx5-addon/cpp/cui_overlay.cpp`.

use std::fs;
use std::path::PathBuf;

use crate::controller_types::FrontendKind;
use crate::cui_wl::CuiPlacement;

/// Selected presentation backend route for a rendered CUI frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CuiRouteTarget {
    PopupV2,
    PanelV1,
    X11,
    LayerShell,
    None,
}

/// Pure inputs determining which overlay surface carries the current frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CuiRouteInput {
    pub frontend: FrontendKind,
    pub is_x11_ic: bool,
    pub want_caret: bool,
    pub has_caret: bool,
    pub has_wayland: bool,
    pub has_popup_v2: bool,
    pub has_panel_v1: bool,
    pub has_layer_shell: bool,
    pub has_x11: bool,
}

/// Pure backend router enforcing `popup_v2 -> panel_v1 -> x11 -> layer_shell`.
pub fn select_cui_route(in_: CuiRouteInput) -> CuiRouteTarget {
    if in_.want_caret {
        if in_.has_wayland && in_.has_popup_v2 && in_.frontend == FrontendKind::WaylandV2 {
            return CuiRouteTarget::PopupV2;
        }
        if in_.has_wayland && in_.has_panel_v1 && in_.frontend == FrontendKind::WaylandV1 {
            return CuiRouteTarget::PanelV1;
        }
        if in_.has_x11 && (in_.is_x11_ic || (!in_.has_wayland && in_.has_caret)) {
            return CuiRouteTarget::X11;
        }
    }
    if in_.has_wayland && in_.has_layer_shell {
        CuiRouteTarget::LayerShell
    } else if in_.has_x11 {
        CuiRouteTarget::X11
    } else {
        CuiRouteTarget::None
    }
}

pub const CARET_GAP: i32 = 6;
pub const SCREEN_MARGIN: i32 = 8;
pub const VOICE_BOTTOM_MARGIN: i32 = 42;
pub const DARK_PROBE_TTL_MS: u64 = 10_000;

/// Inputs to [`compute_cui_anchor`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CuiAnchorInput {
    pub screen_w: i32,
    pub screen_h: i32,
    pub panel_w: u32,
    pub panel_h: u32,
    pub caret_x: i32,
    pub caret_y: i32,
    pub caret_w: i32,
    pub caret_h: i32,
    pub has_caret: bool,
    pub voice_mode: bool,
    pub voice_dock_bottom_center: bool,
    pub shadow_pad_x: f32,
    pub shadow_pad_top: f32,
    pub shadow_pad_bottom: f32,
}

/// 10-second TTL cache for Linux system dark/light theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DarkThemeCache {
    pub cached_dark: bool,
    pub probed_at_ms: u64,
}

impl Default for DarkThemeCache {
    fn default() -> Self {
        Self {
            cached_dark: true,
            probed_at_ms: 0,
        }
    }
}

/// Computes surface anchor position, bottom-edge flip, edge clamp, click-through
/// flag, and exact interactive card `input_rect` excluding shadow margins.
pub fn compute_cui_anchor(in_: &CuiAnchorInput) -> CuiPlacement {
    let pw = in_.panel_w.max(1) as i32;
    let ph = in_.panel_h.max(1) as i32;
    let pad_x = in_.shadow_pad_x.round() as i32;
    let pad_top = in_.shadow_pad_top.round() as i32;
    let pad_bot = in_.shadow_pad_bottom.round() as i32;

    let mut out = CuiPlacement {
        click_through: in_.voice_mode,
        ..CuiPlacement::default()
    };
    if !out.click_through {
        out.input_x = pad_x.max(0);
        out.input_y = pad_top.max(0);
        out.input_w = (pw - pad_x * 2).max(1);
        out.input_h = (ph - pad_top - pad_bot).max(1);
    }

    if (in_.voice_mode && in_.voice_dock_bottom_center) || !in_.has_caret {
        out.bottom_center = true;
        out.bottom_margin = VOICE_BOTTOM_MARGIN;
        return out;
    }

    let sw = in_.screen_w.max(320);
    let sh = in_.screen_h.max(240);

    // Align visual card left edge (caret_x - shadow_pad_x) with caret.
    let max_x = (sw - pw - SCREEN_MARGIN).max(0);
    let x = (in_.caret_x - pad_x).clamp(0, max_x);

    // Default below caret; flip above when visible card clips bottom edge.
    let caret_bottom = in_.caret_y + in_.caret_h.max(1);
    let mut y = caret_bottom + CARET_GAP - pad_top;
    if y + ph - pad_bot > sh - SCREEN_MARGIN {
        let above = in_.caret_y - CARET_GAP - ph + pad_bot;
        if above >= 0 {
            y = above;
        }
    }
    let max_y = (sh - ph - SCREEN_MARGIN).max(0);
    let y = y.clamp(0, max_y);

    out.bottom_center = false;
    out.x = x;
    out.y = y;
    out.bottom_margin = 0;
    out
}

/// Pure parser deciding dark/light mode from `GTK_THEME` env and GTK3 `settings.ini`.
/// Defaults to `true` (dark) when neither source specifies a preference.
pub fn parse_gtk_dark_pref(gtk_theme: Option<&str>, ini_content: Option<&str>) -> bool {
    if let Some(theme) = gtk_theme.filter(|s| !s.is_empty()) {
        let low = theme.to_ascii_lowercase();
        if low.contains("dark") {
            return true;
        }
        if low.contains("light") {
            return false;
        }
    }
    if let Some(ini) = ini_content {
        for line in ini.lines() {
            if line.contains("gtk-application-prefer-dark-theme") {
                let low = line.to_ascii_lowercase();
                if low.contains('1') || low.contains("true") {
                    return true;
                }
                if low.contains('0') || low.contains("false") {
                    return false;
                }
            }
        }
    }
    true
}

/// Probes Linux dark-theme preference with a 10-second TTL cache and zero subprocesses.
pub fn detect_linux_system_dark(cache: &mut DarkThemeCache, now_ms: u64) -> bool {
    if cache.probed_at_ms == 0 || now_ms >= cache.probed_at_ms.saturating_add(DARK_PROBE_TTL_MS) {
        let gtk_theme = std::env::var("GTK_THEME").ok();
        let ini = std::env::var_os("HOME").and_then(|h| {
            let mut p = PathBuf::from(h);
            p.push(".config/gtk-3.0/settings.ini");
            fs::read_to_string(p).ok()
        });
        cache.cached_dark = parse_gtk_dark_pref(gtk_theme.as_deref(), ini.as_deref());
        cache.probed_at_ms = now_ms.max(1);
    }
    cache.cached_dark
}
