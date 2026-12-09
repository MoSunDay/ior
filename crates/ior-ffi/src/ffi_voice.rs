//! Voice-input C ABI (ABI v3, 12 symbols; see `include/ior_engine.h`).

use std::ffi::c_char;

use crate::engine_state::IorEngine;
use crate::ffi::{as_mut, as_ref, empty_ptr};
use crate::voice;

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_hotkey_keysym(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::hotkey(&e.voice).0)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_hotkey_mods(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::hotkey(&e.voice).1)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_hotkey_name(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => engine.voice.settings.hotkey_label.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_state(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::phase(&e.voice))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_start(
    engine: *mut IorEngine,
    surrounding: *const c_char,
    cursor: u32,
) -> u32 {
    let _ = surrounding;
    as_mut(engine).map_or(voice::STATE_IDLE, |e| {
        voice::start(&mut e.voice, None, cursor)
    })
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_finish(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(voice::STATE_IDLE, |e| voice::finish(&mut e.voice))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_cancel(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(voice::STATE_IDLE, |e| voice::cancel(&mut e.voice))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_poll(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| voice::poll(&mut e.voice))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_take_text(engine: *mut IorEngine) -> *const c_char {
    match as_mut(engine) {
        Some(engine) => voice::take_text(&mut engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_partial_text(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::answer_text(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_transcript_text(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::transcript_text(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_last_error(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::last_error(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

#[cfg(test)]
#[path = "ffi_voice_tests.rs"]
mod tests;
