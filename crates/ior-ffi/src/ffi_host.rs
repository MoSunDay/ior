//! Unified cross-platform host-controller C ABI (additive under ABI v3).
//!
//! Both Linux (`crates/fcitx5-addon/cpp`) and macOS (`crates/macos-imk`)
//! call these entry points instead of duplicating Shift toggle, voice
//! hotkey/repeat handling, delete mode, panel formatting, or userdb decay.

use std::ffi::{c_char, CStr};

use crate::engine_state::{self, IorEngine};
use crate::ffi::{as_mut, as_ref, c_path, empty_ptr};
use crate::host_keys;
use crate::host_panel;
use crate::host_state;
use crate::opencoder;
use crate::voice;

/// Creates an engine with optional directory overrides (null or empty =
/// platform default). macOS IMK passes `Application Support/ior` and
/// `Bundle.main.resourcePath` so bundled `core.ior` / `core.gram` load
/// zero-config.
///
/// # Safety
///
/// Non-null pointers must be live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_new_with_dirs(
    config_dir: *const c_char,
    data_dir: *const c_char,
    bundle_data_dir: *const c_char,
) -> *mut IorEngine {
    let engine = engine_state::new_engine_with_dirs(
        c_path(config_dir),
        c_path(data_dir),
        c_path(bundle_data_dir),
    );
    Box::into_raw(Box::new(engine))
}

/// Loads the default platform `userdb.tsv` and applies 30-day mtime decay.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_load_default_userdb(engine: *mut IorEngine) -> i32 {
    as_mut(engine).map_or(-1, host_state::load_default_userdb)
}

/// Saves the learned dictionary to the default platform `userdb.tsv`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_save_default_userdb(engine: *const IorEngine) -> i32 {
    as_ref(engine).map_or(-1, host_state::save_default_userdb)
}

/// Processes one translated platform key event; returns an `IOR_HOST_ACT_*` bitmask.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_key_event(
    engine: *mut IorEngine,
    keysym: u32,
    mods: u32,
    is_release: u32,
    is_repeat: u32,
) -> u32 {
    as_mut(engine).map_or(0, |e| {
        host_keys::handle_key_event(e, keysym, mods, is_release != 0, is_repeat != 0)
    })
}

/// Clicks candidate `page_local_index` (commits or deletes in delete mode).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_select_candidate(
    engine: *mut IorEngine,
    page_local_index: u32,
) -> u32 {
    as_mut(engine).map_or(0, |e| host_panel::select_candidate(e, page_local_index))
}

/// Toggles full-width input mode and arms the 1s mode hint.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_toggle_full_width(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::toggle_full_width)
}

/// Toggles one-shot delete-learned-word mode.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_toggle_delete_mode(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::toggle_delete_mode)
}

/// Toggles one-shot "pin candidate to personal lexicon" mode.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_toggle_pin_mode(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::toggle_pin_mode)
}

/// Promotes the candidate at `page_local_index` into the personal lexicon
/// (pinned, non-decaying, shared with pinyin + voice) and writes `lexicon.tsv`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_pin_candidate(
    engine: *mut IorEngine,
    page_local_index: u32,
) -> u32 {
    as_mut(engine).map_or(0, |e| host_panel::pin_candidate(e, page_local_index))
}

/// Resets composition and cancels active voice on focus loss / client switch.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_reset(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::reset)
}

/// Polls the voice worker (called from the host's 50ms timer).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_poll_voice(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::poll_voice)
}

/// Clears the transient mode hint when the host's one-shot hint timer fires.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_clear_hint(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::clear_hint)
}

/// Dismisses a shown voice error when the host's 8s error timer fires.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_dismiss_voice_error(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, host_panel::dismiss_voice_error)
}

/// Consumes pending commit text produced by any `ior_host_*` call (pinyin,
/// candidate click, Shift toggle, or finished voice ASR/LLM).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_take_commit(engine: *mut IorEngine) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let text = host_state::take_commit(&mut engine.host);
    if text.is_empty() {
        empty_ptr()
    } else {
        engine.host.commit_buf.as_ptr()
    }
}

/// Unified panel preedit text (pinyin composition or voice preview/error).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_panel_preedit(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.host.panel_preedit_buf.as_ptr(),
        None => empty_ptr(),
    }
}

/// Unified panel auxiliary line (voice hint / delete prompt / mode hint).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_panel_aux(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.host.panel_aux_buf.as_ptr(),
        None => empty_ptr(),
    }
}

/// 1 when the input panel should be visible, else 0.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_panel_visible(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(e.host.panel_visible))
}

/// 1 when candidate rows should be displayed (0 while voice is active).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_panel_candidates_visible(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(e.host.candidates_visible))
}

/// Duration (ms) for the most recently armed transient hint timer.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_hint_duration_ms(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| e.host.hint_duration_ms)
}

/// 1 while one-shot delete-learned-word mode is active, else 0.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_delete_mode(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(e.host.delete_mode))
}

/// 1 while one-shot pin-to-personal-lexicon mode is active, else 0.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_pin_mode(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(e.host.pin_mode))
}

/// Enables/disables native host PCM capture (macOS `AVAudioEngine`) for
/// `voice.capture_command = "auto"`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_voice_set_host_capture(engine: *mut IorEngine, enable: u32) {
    if let Some(engine) = as_mut(engine) {
        voice::set_host_capture(&mut engine.voice, enable != 0);
        opencoder::set_host_capture(&mut engine.opencoder, enable != 0);
    }
}

/// 1 when the engine expects the host to stream PCM via `ior_host_voice_push_pcm`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_voice_uses_host_capture(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(voice::uses_host_capture(&e.voice)))
}

/// Appends raw s16le mono PCM bytes from the host microphone. Returns 1 while
/// the stream is accepting audio, 0 once closed or on null inputs.
///
/// # Safety
///
/// `engine` must be null or a live pointer; if `len > 0`, `data` must point
/// to at least `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn ior_host_voice_push_pcm(
    engine: *const IorEngine,
    data: *const u8,
    len: usize,
) -> u32 {
    let Some(engine) = as_ref(engine) else {
        return 0;
    };
    if data.is_null() || len == 0 {
        return 1;
    }
    // SAFETY: caller guarantees `data` is readable for `len` bytes.
    let slice = unsafe { std::slice::from_raw_parts(data, len) };
    if opencoder::is_session_open(&engine.opencoder) {
        u32::from(opencoder::push_pcm(&engine.opencoder, slice))
    } else {
        u32::from(voice::push_pcm(&engine.voice, slice))
    }
}

/// Closes the active host PCM capture stream (or fails it with `error_utf8`).
///
/// # Safety
///
/// `engine` must be null or live; non-null `error_utf8` must be NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn ior_host_voice_host_capture_eof(
    engine: *const IorEngine,
    error_utf8: *const c_char,
) {
    let Some(engine) = as_ref(engine) else {
        return;
    };
    let err = if error_utf8.is_null() {
        None
    } else {
        // SAFETY: caller passes a NUL-terminated UTF-8 error message.
        let s = unsafe { CStr::from_ptr(error_utf8) }.to_string_lossy();
        (!s.is_empty()).then(|| s.into_owned())
    };
    if opencoder::is_session_open(&engine.opencoder) {
        opencoder::host_capture_eof(&engine.opencoder, err.as_deref());
    } else {
        voice::host_capture_eof(&engine.voice, err.as_deref());
    }
}

/// Configured voice capture sample rate in Hz (e.g. 16000) so the macOS host
/// resamples `AVAudioEngine` hardware input to match `[voice] sample_rate`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_host_voice_sample_rate(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(16_000, |e| e.voice.settings.sample_rate)
}

#[cfg(test)]
#[path = "ffi_host_tests.rs"]
mod tests;
