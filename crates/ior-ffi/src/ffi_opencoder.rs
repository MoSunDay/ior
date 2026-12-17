//! OpenCoder voice-control C ABI (ABI v3, additive; see `include/ior_engine.h`).

use std::ffi::c_char;

use crate::engine_state::IorEngine;
use crate::ffi::{as_mut, as_ref, empty_ptr};
use crate::opencoder;

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_hotkey_keysym(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| opencoder::hotkey(&e.opencoder).0)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_hotkey_mods(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| opencoder::hotkey(&e.opencoder).1)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_hotkey_name(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) if opencoder::hotkey(&e.opencoder).0 != 0 => {
            e.opencoder.settings.hotkey_label.as_ptr()
        }
        _ => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_state(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(opencoder::STATE_IDLE, |e| opencoder::phase(&e.opencoder))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_session_open(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(opencoder::is_session_open(&e.opencoder)))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_speaking(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(opencoder::is_speaking(&e.opencoder)))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_duplex_enabled(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(opencoder::is_duplex_enabled(&e.opencoder)))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_tts_playing(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| u32::from(opencoder::is_tts_playing(&e.opencoder)))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_turn_count(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| opencoder::turn_count(&e.opencoder))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_queued_count(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| opencoder::queued_count(&e.opencoder))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_barge_in_count(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| opencoder::barge_in_count(&e.opencoder))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_session_id(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.opencoder.view.session_id.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_live_transcript(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.opencoder.view.live_transcript.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_command_text(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.opencoder.view.command.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_output_text(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) => {
            if !e.opencoder.view.output.as_bytes().is_empty() {
                e.opencoder.view.output.as_ptr()
            } else {
                e.opencoder.view.progress.as_ptr()
            }
        }
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_tts_text(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.opencoder.view.tts_text.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_aec_mode(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.opencoder.view.aec_mode.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_last_error(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.opencoder.view.last_error.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_start(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(opencoder::STATE_IDLE, |e| {
        crate::lexicon_store::sync_engine_lexicon(e, true);
        opencoder::start(&mut e.opencoder, &e.voice.settings)
    })
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_stop(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(opencoder::STATE_IDLE, |e| opencoder::stop(&mut e.opencoder))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_cancel_turn(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| u32::from(opencoder::cancel_turn(&mut e.opencoder)))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_flush_utterance(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| {
        u32::from(opencoder::flush_utterance(&mut e.opencoder))
    })
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_poll(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| u32::from(opencoder::poll(&mut e.opencoder)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_state;
    use ::voice::hotkey::MOD_CTRL;
    use engine_core::dict::Dictionary;
    use std::ffi::CStr;

    fn read(ptr: *const c_char) -> String {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn null_engine_is_safe_for_every_opencoder_symbol() {
        unsafe {
            assert_eq!(ior_engine_opencoder_hotkey_keysym(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_hotkey_mods(std::ptr::null()), 0);
            assert_eq!(read(ior_engine_opencoder_hotkey_name(std::ptr::null())), "");
            assert_eq!(ior_engine_opencoder_state(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_session_open(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_speaking(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_duplex_enabled(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_tts_playing(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_turn_count(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_queued_count(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_barge_in_count(std::ptr::null()), 0);
            assert_eq!(read(ior_engine_opencoder_session_id(std::ptr::null())), "");
            assert_eq!(
                read(ior_engine_opencoder_live_transcript(std::ptr::null())),
                ""
            );
            assert_eq!(
                read(ior_engine_opencoder_command_text(std::ptr::null())),
                ""
            );
            assert_eq!(read(ior_engine_opencoder_output_text(std::ptr::null())), "");
            assert_eq!(read(ior_engine_opencoder_tts_text(std::ptr::null())), "");
            assert_eq!(read(ior_engine_opencoder_aec_mode(std::ptr::null())), "");
            assert_eq!(read(ior_engine_opencoder_last_error(std::ptr::null())), "");
            assert_eq!(ior_engine_opencoder_start(std::ptr::null_mut()), 0);
            assert_eq!(ior_engine_opencoder_stop(std::ptr::null_mut()), 0);
            assert_eq!(ior_engine_opencoder_cancel_turn(std::ptr::null_mut()), 0);
            assert_eq!(
                ior_engine_opencoder_flush_utterance(std::ptr::null_mut()),
                0
            );
            assert_eq!(ior_engine_opencoder_poll(std::ptr::null_mut()), 0);
        }
    }

    #[test]
    fn default_opencoder_hotkey_is_ctrl_k_and_missing_binary_fails_cleanly() {
        let mut cfg = ior_config::Config::default();
        cfg.opencoder.command = "ior-definitely-missing-opencoder-bin-xyz".to_string();
        cfg.opencoder.notify = false;
        let mut engine =
            engine_state::new_engine_with_user_config(cfg, Dictionary::builtin(), None);
        unsafe {
            assert_eq!(ior_engine_opencoder_hotkey_keysym(&engine), b'k' as u32);
            assert_eq!(ior_engine_opencoder_hotkey_mods(&engine), MOD_CTRL);
            assert_eq!(read(ior_engine_opencoder_hotkey_name(&engine)), "ctrl+k");
            assert_eq!(
                ior_engine_opencoder_start(&mut engine),
                opencoder::STATE_ERROR
            );
            assert_eq!(ior_engine_opencoder_session_open(&engine), 0);
            assert!(
                read(ior_engine_opencoder_last_error(&engine)).contains("not found"),
                "missing CLI must report clear error"
            );
            assert_eq!(ior_engine_opencoder_cancel_turn(&mut engine), 1);
            assert_eq!(ior_engine_opencoder_state(&engine), opencoder::STATE_IDLE);
        }
    }
}
