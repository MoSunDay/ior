//! Voice-input C ABI (ABI v3, additive; see `include/ior_engine.h`).

use std::ffi::{c_char, CStr};

use engine_core::annotator;
use engine_core::lexicon;

use crate::engine_state::{self, IorEngine};
use crate::ffi::{as_mut, as_ref, empty_ptr};
use crate::lexicon_store::{self, LexiconSaveError};
use crate::voice;

fn c_str_lossy(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: caller passes null or a live NUL-terminated UTF-8 string.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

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
        crate::lexicon_store::sync_engine_lexicon(e, true);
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

/// RAM-only copy of the most recently committed voice text in this focused
/// session (never persisted to disk; cleared automatically on focus loss /
/// `ior_host_reset`).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_last_committed(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::last_committed_text(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// Explicitly clears the RAM-only last committed voice text buffer.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_clear_last_committed(engine: *mut IorEngine) {
    if let Some(engine) = as_mut(engine) {
        voice::clear_last_committed(&mut engine.voice);
    }
}

/// Registers a user-confirmed voice misrecognition (`misheard -> term`) into
/// the live engine's personal lexicon, writes `lexicon.tsv` atomically
/// (`0600`), and hot-reloads both pinyin and voice snapshots immediately.
/// Returns `0` ok, `-1` null, `1` invalid input, `2` IO error.
///
/// # Safety
///
/// `engine` and all string pointers must be null or valid NUL-terminated UTF-8.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_register_misheard(
    engine: *mut IorEngine,
    term: *const c_char,
    misheard: *const c_char,
    description: *const c_char,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    let term_s = c_str_lossy(term);
    let misheard_s = c_str_lossy(misheard);
    let desc_s = c_str_lossy(description);
    let needs_pinyins =
        lexicon::get(&engine.session.lexicon, &term_s).is_none_or(|e| e.pinyins.is_empty());
    let default_pinyins: Vec<String> = if needs_pinyins {
        let ann = engine.lexicon_annotator.get_or_insert_with(|| {
            std::sync::Arc::new(annotator::build_annotator(&engine.session.dict))
        });
        annotator::annotate_term(ann, &term_s, 1)
            .primary
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    if let Err(err) = lexicon::register_misheard(
        &mut engine.session.lexicon,
        &term_s,
        &misheard_s,
        default_pinyins,
        &desc_s,
        &[],
    ) {
        engine.lexicon_tracker.last_error = err.clone();
        engine.lexicon_error_buf = engine_state::to_cstring(&err);
        return 1;
    }
    match lexicon_store::persist_engine_lexicon(engine) {
        Ok(()) => 0,
        Err(LexiconSaveError::Invalid(err)) => {
            engine.lexicon_tracker.last_error = err.clone();
            engine.lexicon_error_buf = engine_state::to_cstring(&err);
            1
        }
        Err(LexiconSaveError::Io(err)) => {
            engine.lexicon_tracker.last_error = err.clone();
            engine.lexicon_error_buf = engine_state::to_cstring(&err);
            2
        }
    }
}

#[cfg(test)]
#[path = "ffi_voice_tests.rs"]
mod tests;
