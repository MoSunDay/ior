//! OpenCoder voice-control C ABI v3 compatibility stubs (`include/ior_engine.h`).
//!
//! Continuous `Ctrl+K` OpenCoder voice-control now lives in `xconsoler`
//! (`m0-xconsoler --opencoder-toggle` / `xconsoler --opencoder-toggle`) so it
//! activates globally inside any application or desktop session without needing
//! an IME text focus. These exported symbols remain as inert idle/disabled stubs
//! to preserve C ABI v3 binary compatibility with existing hosts.

use std::ffi::c_char;

use crate::engine_state::IorEngine;
use crate::ffi::empty_ptr;

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_hotkey_keysym(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_hotkey_mods(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_hotkey_name(
    _engine: *const IorEngine,
) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_state(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_session_open(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_speaking(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_duplex_enabled(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_tts_playing(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_turn_count(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_queued_count(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_barge_in_count(_engine: *const IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_session_id(
    _engine: *const IorEngine,
) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_live_transcript(
    _engine: *const IorEngine,
) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_command_text(
    _engine: *const IorEngine,
) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_output_text(
    _engine: *const IorEngine,
) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_tts_text(_engine: *const IorEngine) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_aec_mode(_engine: *const IorEngine) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_last_error(
    _engine: *const IorEngine,
) -> *const c_char {
    empty_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_start(_engine: *mut IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_stop(_engine: *mut IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_cancel_turn(_engine: *mut IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_flush_utterance(_engine: *mut IorEngine) -> u32 {
    0
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_opencoder_poll(_engine: *mut IorEngine) -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_state;
    use crate::host_keys;
    use ::voice::hotkey::MOD_CTRL;
    use engine_core::dict::Dictionary;
    use std::ffi::CStr;

    fn read(ptr: *const c_char) -> String {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn opencoder_abi_stubs_are_inert_and_ctrl_k_passes_through_unconsumed() {
        let mut engine = engine_state::new_engine_with_user_config(
            ior_config::Config::default(),
            Dictionary::builtin(),
            None,
        );
        unsafe {
            assert_eq!(ior_engine_opencoder_hotkey_keysym(std::ptr::null()), 0);
            assert_eq!(ior_engine_opencoder_hotkey_keysym(&engine), 0);
            assert_eq!(ior_engine_opencoder_hotkey_mods(&engine), 0);
            assert_eq!(read(ior_engine_opencoder_hotkey_name(&engine)), "");
            assert_eq!(ior_engine_opencoder_state(&engine), 0);
            assert_eq!(ior_engine_opencoder_session_open(&engine), 0);
            assert_eq!(ior_engine_opencoder_speaking(&engine), 0);
            assert_eq!(ior_engine_opencoder_duplex_enabled(&engine), 0);
            assert_eq!(ior_engine_opencoder_tts_playing(&engine), 0);
            assert_eq!(ior_engine_opencoder_turn_count(&engine), 0);
            assert_eq!(ior_engine_opencoder_queued_count(&engine), 0);
            assert_eq!(ior_engine_opencoder_barge_in_count(&engine), 0);
            assert_eq!(read(ior_engine_opencoder_session_id(&engine)), "");
            assert_eq!(read(ior_engine_opencoder_live_transcript(&engine)), "");
            assert_eq!(read(ior_engine_opencoder_command_text(&engine)), "");
            assert_eq!(read(ior_engine_opencoder_output_text(&engine)), "");
            assert_eq!(read(ior_engine_opencoder_tts_text(&engine)), "");
            assert_eq!(read(ior_engine_opencoder_aec_mode(&engine)), "");
            assert_eq!(read(ior_engine_opencoder_last_error(&engine)), "");
            assert_eq!(ior_engine_opencoder_start(&mut engine), 0);
            assert_eq!(ior_engine_opencoder_stop(&mut engine), 0);
            assert_eq!(ior_engine_opencoder_cancel_turn(&mut engine), 0);
            assert_eq!(ior_engine_opencoder_flush_utterance(&mut engine), 0);
            assert_eq!(ior_engine_opencoder_poll(&mut engine), 0);
        }
        // Ctrl+K is no longer intercepted by ior (delegated to xconsoler).
        let actions = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, false, false);
        assert_eq!(actions, 0);
    }
}
