//! Polish hotkey C ABI (ABI v3, 5 additive symbols; see `include/ior_engine.h`).

use std::ffi::c_char;

use crate::engine_state::IorEngine;
use crate::ffi::{as_mut, as_ref, empty_ptr};
use crate::voice;

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_polish_hotkey_keysym(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::polish_hotkey(&e.voice).0)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_polish_hotkey_mods(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::polish_hotkey(&e.voice).1)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_polish_hotkey_name(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(engine) if voice::polish_hotkey(&engine.voice).0 != 0 => {
            engine.voice.settings.polish_hotkey_label.as_ptr()
        }
        _ => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_polish(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| voice::polish(&mut e.voice))
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_polish_armed(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::polish_armed(&e.voice))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_state;
    use crate::ffi_voice::{ior_engine_voice_cancel, ior_engine_voice_start};
    use ::voice::hotkey::{MOD_CTRL, MOD_SHIFT};
    use engine_core::config::EngineConfig;
    use engine_core::dict::Dictionary;
    use std::ffi::CStr;

    const KEY_1: u32 = 0x0031;

    fn text(ptr: *const c_char) -> String {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    fn hermetic_voice_engine(config: &ior_config::Config) -> IorEngine {
        let settings = voice::settings::settings_from_config(config);
        engine_state::new_engine_with_voice(
            EngineConfig::default(),
            Dictionary::builtin(),
            None,
            settings,
        )
    }

    fn hermetic_config() -> ior_config::Config {
        let mut config = ior_config::Config::default();
        config.voice.capture_command = "cat /dev/null".to_string();
        config.asr.endpoint = "http://127.0.0.1:1/v1/audio/transcriptions".to_string();
        config.asr.timeout_ms = 500;
        config.llm.endpoint = "http://127.0.0.1:1/v1/chat/completions".to_string();
        config.llm.timeout_ms = 500;
        config
    }

    #[test]
    fn null_engine_is_safe() {
        unsafe {
            assert_eq!(ior_engine_voice_polish_hotkey_keysym(std::ptr::null()), 0);
            assert_eq!(ior_engine_voice_polish_hotkey_mods(std::ptr::null()), 0);
            assert_eq!(
                text(ior_engine_voice_polish_hotkey_name(std::ptr::null())),
                ""
            );
            assert_eq!(ior_engine_voice_polish(std::ptr::null_mut()), 0);
            assert_eq!(ior_engine_voice_polish_armed(std::ptr::null()), 0);
        }
    }

    #[test]
    fn polish_hotkey_defaults_to_ctrl_1() {
        let engine = hermetic_voice_engine(&hermetic_config());
        unsafe {
            assert_eq!(ior_engine_voice_polish_hotkey_keysym(&engine), KEY_1);
            assert_eq!(ior_engine_voice_polish_hotkey_mods(&engine), MOD_CTRL);
            assert_eq!(text(ior_engine_voice_polish_hotkey_name(&engine)), "ctrl+1");
        }
        let mut config = hermetic_config();
        config.voice.polish_hotkey = "shift+space".to_string();
        let engine = hermetic_voice_engine(&config);
        unsafe {
            assert_eq!(ior_engine_voice_polish_hotkey_keysym(&engine), 0x20);
            assert_eq!(ior_engine_voice_polish_hotkey_mods(&engine), MOD_SHIFT);
        }
    }

    #[test]
    fn polish_hotkey_is_dead_without_llm_or_voice() {
        for dead in ["llm", "voice", "spec"] {
            let mut config = hermetic_config();
            match dead {
                "llm" => config.llm.enabled = false,
                "voice" => config.voice.enabled = false,
                _ => config.voice.polish_hotkey = "none".to_string(),
            }
            let engine = hermetic_voice_engine(&config);
            unsafe {
                assert_eq!(ior_engine_voice_polish_hotkey_keysym(&engine), 0, "{dead}");
                assert_eq!(ior_engine_voice_polish_hotkey_mods(&engine), 0, "{dead}");
                assert_eq!(
                    text(ior_engine_voice_polish_hotkey_name(&engine)),
                    "",
                    "{dead}"
                );
            }
        }
    }

    #[test]
    fn polish_toggles_only_while_recording() {
        let mut engine = hermetic_voice_engine(&hermetic_config());
        unsafe {
            assert_eq!(ior_engine_voice_polish(&mut engine), 0);
            assert_eq!(ior_engine_voice_polish_armed(&engine), 0);
            assert_eq!(
                ior_engine_voice_start(&mut engine, std::ptr::null(), 0),
                voice::STATE_RECORDING
            );
            assert_eq!(ior_engine_voice_polish_armed(&engine), 0);
            assert_eq!(ior_engine_voice_polish(&mut engine), 1);
            assert_eq!(ior_engine_voice_polish_armed(&engine), 1);
            assert_eq!(ior_engine_voice_polish(&mut engine), 0);
            assert_eq!(ior_engine_voice_polish_armed(&engine), 0);
            let _ = ior_engine_voice_cancel(&mut engine);
            assert_eq!(ior_engine_voice_polish(&mut engine), 0);
            assert_eq!(ior_engine_voice_polish_armed(&engine), 0);
        }
    }
}
