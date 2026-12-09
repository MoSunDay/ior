//! Model & polish-prompt configuration UI + hot-reload C ABI (10 symbols,
//! ABI v3 additive). Shared by Linux `fcitx5-configtool` (`config_ui.cpp`)
//! and macOS `PreferencesWindow.swift`.

use std::ffi::{c_char, CStr, CString};
use std::sync::OnceLock;

use crate::config_store::{self, ModelConfig};
use crate::engine_state::IorEngine;
use crate::ffi::{as_mut, as_ref, empty_ptr};

fn c_str_lossy(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: caller passes a live NUL-terminated UTF-8 string (or null).
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// Returns the built-in polish system prompt (`llm::prompt::SYSTEM_PROMPT`).
#[no_mangle]
pub extern "C" fn ior_engine_config_default_llm_system_prompt() -> *const c_char {
    static PROMPT: OnceLock<CString> = OnceLock::new();
    PROMPT
        .get_or_init(|| CString::new(llm::prompt::SYSTEM_PROMPT).expect("prompt has no NUL"))
        .as_ptr()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_asr_endpoint(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.asr_endpoint.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_asr_model(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.asr_model.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_asr_api_key(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.asr_api_key.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_llm_endpoint(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.llm_endpoint.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_llm_model(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.llm_model.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_llm_api_key(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.llm_api_key.as_ptr(),
        None => empty_ptr(),
    }
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_llm_system_prompt(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.llm_system_prompt.as_ptr(),
        None => empty_ptr(),
    }
}

/// Validates, persists (`0600`), and hot-reloads `[asr]` / `[llm]` settings.
/// Returns `0` = ok, `-1` = null engine, `1` = validation error, `2` = IO error.
///
/// # Safety
///
/// `engine` and all string pointers must be null or live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_set_model_config(
    engine: *mut IorEngine,
    asr_endpoint: *const c_char,
    asr_model: *const c_char,
    asr_api_key: *const c_char,
    llm_endpoint: *const c_char,
    llm_model: *const c_char,
    llm_api_key: *const c_char,
    llm_system_prompt: *const c_char,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    let update = ModelConfig {
        asr_endpoint: c_str_lossy(asr_endpoint),
        asr_model: c_str_lossy(asr_model),
        asr_api_key: c_str_lossy(asr_api_key),
        llm_endpoint: c_str_lossy(llm_endpoint),
        llm_model: c_str_lossy(llm_model),
        llm_api_key: c_str_lossy(llm_api_key),
        llm_system_prompt: c_str_lossy(llm_system_prompt),
    };
    config_store::set_model_config(engine, &update)
}

/// Reloads `config.toml` from disk and applies it live without restarting.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_reload_config(engine: *mut IorEngine) -> i32 {
    as_mut(engine).map_or(-1, config_store::reload_config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::ior_engine_free;
    use crate::ffi_host::ior_engine_new_with_dirs;

    fn read(ptr: *const c_char) -> String {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn set_model_config_persists_with_0600_and_hot_reloads() {
        let dir = std::env::temp_dir().join(format!("ior-cfg-ffi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let c_dir = CString::new(dir.to_string_lossy().as_bytes()).expect("dir");
        let asr_ep = CString::new("https://api.example.com/v1/audio/transcriptions").unwrap();
        let asr_m = CString::new("whisper-1").unwrap();
        let asr_k = CString::new("sk-asr-test").unwrap();
        let llm_ep = CString::new("https://api.example.com/v1/chat/completions").unwrap();
        let llm_m = CString::new("gpt-4o-mini").unwrap();
        let llm_k = CString::new("sk-llm-test").unwrap();
        let prompt = CString::new("自定义润色规则").unwrap();
        let bad_ep = CString::new("ftp://invalid").unwrap();

        unsafe {
            assert!(!read(ior_engine_config_default_llm_system_prompt()).is_empty());
            let engine = ior_engine_new_with_dirs(c_dir.as_ptr(), c_dir.as_ptr(), std::ptr::null());
            assert_eq!(
                ior_engine_set_model_config(
                    engine,
                    asr_ep.as_ptr(),
                    asr_m.as_ptr(),
                    asr_k.as_ptr(),
                    llm_ep.as_ptr(),
                    llm_m.as_ptr(),
                    llm_k.as_ptr(),
                    prompt.as_ptr(),
                ),
                0
            );
            assert_eq!(read(ior_engine_config_asr_model(engine)), "whisper-1");
            assert_eq!(read(ior_engine_config_llm_model(engine)), "gpt-4o-mini");
            assert_eq!(
                read(ior_engine_config_llm_system_prompt(engine)),
                "自定义润色规则"
            );
            // Rejected edit keeps previous validated config untouched.
            assert_eq!(
                ior_engine_set_model_config(
                    engine,
                    bad_ep.as_ptr(),
                    asr_m.as_ptr(),
                    asr_k.as_ptr(),
                    llm_ep.as_ptr(),
                    llm_m.as_ptr(),
                    llm_k.as_ptr(),
                    prompt.as_ptr(),
                ),
                1
            );
            assert_eq!(
                read(ior_engine_config_asr_endpoint(engine)),
                "https://api.example.com/v1/audio/transcriptions"
            );
            assert_eq!(ior_engine_reload_config(engine), 0);
            assert_eq!(read(ior_engine_config_asr_model(engine)), "whisper-1");
            assert!(
                dir.join("config.toml").exists(),
                "custom config_dir must stay hermetic and write inside itself"
            );
            ior_engine_free(engine);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
