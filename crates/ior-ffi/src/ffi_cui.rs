//! Cross-platform CUI rendering, pointer interaction, and audio-level C ABI v3
//! entry points (purely additive, consumed by Linux Wayland/X11 and macOS IMK).

use std::ptr;

use crate::cui_bridge;
use crate::engine_state::IorEngine;
use crate::ffi::{as_mut, as_ref};

/// Returns `1` when `[ui].renderer == "cui"` (default), `0` for `"native"`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_is_enabled(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(cui_bridge::is_cui_enabled(e)))
}

/// Returns `1` only when the host shell should keep a 60fps animation timer
/// running (active Siri voice / OpenCoder motion or fade-in); `0` when idle or
/// displaying a settled pinyin candidate panel (0% CPU).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_needs_animation(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(cui_bridge::needs_animation(e)))
}

/// Returns configured `[ui].animation_fps` (`15..=120`, default `60`).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_animation_fps(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(60, cui_bridge::animation_fps)
}

/// Returns voice overlay dock mode (`0` = caret, `1` = bottom_center).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_voice_dock_mode(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(1, cui_bridge::voice_dock_code)
}

/// Returns `1` when a voice dictation or OpenCoder overlay is currently active.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_is_voice_mode(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(cui_bridge::is_voice_overlay_active(e)))
}

/// Horizontal logical shadow padding (DIP) around the CUI glass card so hosts
/// can align the card's crisp visual edge directly with the text caret.
#[no_mangle]
pub extern "C" fn ior_cui_shadow_pad_x() -> f32 {
    ior_cui::layout::SHADOW_PAD_X
}

/// Top logical shadow padding (DIP) above the CUI glass card.
#[no_mangle]
pub extern "C" fn ior_cui_shadow_pad_top() -> f32 {
    ior_cui::layout::SHADOW_PAD_TOP
}

/// Bottom logical shadow padding (DIP) below the CUI glass card.
#[no_mangle]
pub extern "C" fn ior_cui_shadow_pad_bottom() -> f32 {
    ior_cui::layout::SHADOW_PAD_BOTTOM
}

/// Configured `[ui].scale_percent` multiplier (`0.75..=2.5`, default `1.0`).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_user_scale(engine: *const IorEngine) -> f32 {
    as_ref(engine).map_or(1.0, cui_bridge::user_scale)
}

/// Latest lock-free packed 4-band audio energy telemetry (`0` when idle/silent).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_audio_level_packed(engine: *const IorEngine) -> u64 {
    as_ref(engine).map_or(0, cui_bridge::active_audio_level_packed)
}

/// Renders the active CUI panel into the engine-owned premultiplied BGRA8888
/// pixel buffer (`[B, G, R, A]` little-endian bytes, `4 * out_w_px * out_h_px`
/// bytes) and returns a pointer valid until the next `ior_cui_*` call on the
/// same engine. Returns NULL when the panel is hidden.
///
/// # Safety
///
/// `engine` and non-null output pointers must be valid and writable.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_render(
    engine: *mut IorEngine,
    scale_factor: f64,
    system_dark: u32,
    now_ms: u64,
    out_w_px: *mut u32,
    out_h_px: *mut u32,
    out_logical_w: *mut u32,
    out_logical_h: *mut u32,
) -> *const u8 {
    let write_dims = |w: u32, h: u32, lw: u32, lh: u32| {
        if !out_w_px.is_null() {
            *out_w_px = w;
        }
        if !out_h_px.is_null() {
            *out_h_px = h;
        }
        if !out_logical_w.is_null() {
            *out_logical_w = lw;
        }
        if !out_logical_h.is_null() {
            *out_logical_h = lh;
        }
    };

    let Some(engine) = as_mut(engine) else {
        write_dims(0, 0, 0, 0);
        return ptr::null();
    };
    let dims = cui_bridge::render_frame(engine, scale_factor as f32, system_dark != 0, now_ms);
    write_dims(
        dims.width_px,
        dims.height_px,
        dims.logical_w,
        dims.logical_h,
    );
    if dims.width_px == 0 || dims.height_px == 0 || engine.cui.bytes_buf.is_empty() {
        ptr::null()
    } else {
        engine.cui.bytes_buf.as_ptr()
    }
}

/// Renders the active CUI panel at an exact (possibly fractional, e.g. 1.5x)
/// physical pixel scale while keeping `out_logical_w`/`out_logical_h` in DIP
/// units (for X11/XWayland pixel-exact fractional DPI parity with Wayland).
///
/// # Safety
///
/// `engine` and non-null output pointers must be valid and writable.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_render_exact(
    engine: *mut IorEngine,
    pixel_scale: f64,
    system_dark: u32,
    now_ms: u64,
    out_w_px: *mut u32,
    out_h_px: *mut u32,
    out_logical_w: *mut u32,
    out_logical_h: *mut u32,
) -> *const u8 {
    let write_dims = |w: u32, h: u32, lw: u32, lh: u32| {
        if !out_w_px.is_null() {
            *out_w_px = w;
        }
        if !out_h_px.is_null() {
            *out_h_px = h;
        }
        if !out_logical_w.is_null() {
            *out_logical_w = lw;
        }
        if !out_logical_h.is_null() {
            *out_logical_h = lh;
        }
    };

    let Some(engine) = as_mut(engine) else {
        write_dims(0, 0, 0, 0);
        return ptr::null();
    };
    let dims = cui_bridge::render_frame_exact(engine, pixel_scale as f32, system_dark != 0, now_ms);
    write_dims(
        dims.width_px,
        dims.height_px,
        dims.logical_w,
        dims.logical_h,
    );
    if dims.width_px == 0 || dims.height_px == 0 || engine.cui.bytes_buf.is_empty() {
        ptr::null()
    } else {
        engine.cui.bytes_buf.as_ptr()
    }
}

/// Notifies the CUI renderer that the floating overlay was hidden, clearing
/// hover state and static/animation caches.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_hide(engine: *mut IorEngine) {
    if let Some(engine) = as_mut(engine) {
        cui_bridge::hide_overlay(engine);
    }
}

/// Forwards pointer motion in logical surface coordinates; returns `1` if the
/// hover highlight changed and the host should re-render immediately.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_pointer_move(
    engine: *mut IorEngine,
    logical_x: f32,
    logical_y: f32,
) -> u32 {
    as_mut(engine).map_or(0, |e| {
        u32::from(cui_bridge::pointer_move(e, logical_x, logical_y))
    })
}

/// Clears pointer hover state when the cursor leaves the overlay; returns `1`
/// if a repaint is needed.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_pointer_leave(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| u32::from(cui_bridge::pointer_leave(e)))
}

/// Dispatches a left-button click in logical surface coordinates and returns an
/// `IOR_HOST_ACT_*` bitmask (e.g. candidate commit, delete, pin, or page flip).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_cui_pointer_click(
    engine: *mut IorEngine,
    logical_x: f32,
    logical_y: f32,
) -> u32 {
    as_mut(engine).map_or(0, |e| cui_bridge::pointer_click(e, logical_x, logical_y))
}

#[cfg(test)]
#[path = "ffi_cui_tests.rs"]
mod tests;
