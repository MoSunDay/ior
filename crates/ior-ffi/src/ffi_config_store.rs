//! Lightweight standalone configuration-store C ABI for external settings UIs
//! (`ior-settings` on Linux, future standalone tools) without loading pinyin
//! dictionaries or probing remote ASR endpoints on startup.

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;

use crate::config_store::{self, ConfigSaveError, ModelConfig, ModelConfigBufs};
use crate::engine_state;
use crate::ffi::empty_ptr;
use crate::paths::{self, RuntimePaths};
use crate::startup::startup_user_config_from;

/// Opaque configuration-store handle (`IorConfigStoreC` in C).
pub struct IorConfigStore {
    paths: RuntimePaths,
    path_buf: CString,
    bufs: ModelConfigBufs,
    dict_packs_buf: CString,
    last_error: CString,
}

fn c_str_opt(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller passes null or a live NUL-terminated UTF-8 C string.
    let s = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    (!s.is_empty()).then_some(s)
}

fn c_str_lossy(ptr: *const c_char) -> String {
    c_str_opt(ptr).unwrap_or_default()
}

fn as_ref<'a>(ptr: *const IorConfigStore) -> Option<&'a IorConfigStore> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: null-checked; handle comes from `ior_config_store_open`.
        Some(unsafe { &*ptr })
    }
}

fn as_mut<'a>(ptr: *mut IorConfigStore) -> Option<&'a mut IorConfigStore> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: null-checked; exclusive single-thread handle.
        Some(unsafe { &mut *ptr })
    }
}

fn refresh_from_disk(store: &mut IorConfigStore) {
    let cfg = startup_user_config_from(&store.paths);
    store.bufs = config_store::model_config_bufs(&cfg);
    let path = paths::active_config_path(&store.paths)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    store.path_buf = engine_state::to_cstring(&path);
    store.last_error = engine_state::to_cstring("");
}

/// Opens a lightweight config store for `config_dir` (null/empty = platform
/// default). Never loads dictionaries or contacts the network.
///
/// # Safety
///
/// `config_dir` must be null or a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_open(config_dir: *const c_char) -> *mut IorConfigStore {
    let resolved =
        paths::resolve_runtime_paths(c_str_opt(config_dir).map(PathBuf::from), None, None);
    let cfg = startup_user_config_from(&resolved);
    let path = paths::active_config_path(&resolved)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Box::into_raw(Box::new(IorConfigStore {
        paths: resolved,
        path_buf: engine_state::to_cstring(&path),
        bufs: config_store::model_config_bufs(&cfg),
        dict_packs_buf: engine_state::to_cstring(""),
        last_error: engine_state::to_cstring(""),
    }))
}

/// Frees a handle returned by `ior_config_store_open` (null is a no-op).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_free(store: *mut IorConfigStore) {
    if !store.is_null() {
        // SAFETY: pointer originated from `Box::into_raw` in `open`.
        drop(unsafe { Box::from_raw(store) });
    }
}

/// Re-reads `config.toml` from disk. Returns `0` ok, `-1` null.
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_reload(store: *mut IorConfigStore) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    refresh_from_disk(store);
    0
}

/// Active `config.toml` filesystem path (for display in settings UI).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_path(store: *const IorConfigStore) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.path_buf.as_ptr())
}

/// Last validation or IO error message from `save_model` (`""` when ok).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_last_error(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.last_error.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_asr_endpoint(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.asr_endpoint.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_asr_model(store: *const IorConfigStore) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.asr_model.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_asr_api_key(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.asr_api_key.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_llm_endpoint(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.llm_endpoint.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_llm_model(store: *const IorConfigStore) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.llm_model.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_llm_api_key(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.llm_api_key.as_ptr())
}

/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_llm_system_prompt(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.llm_system_prompt.as_ptr())
}

/// Validates and atomically persists `[asr]` / `[llm]` model fields (mode
/// `0600`, preserving comments and other sections). Returns `0` ok, `-1` null,
/// `1` validation error, `2` IO error; detailed text is stored in `last_error`.
///
/// # Safety
///
/// `store` and all string pointers must be null or live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_save_model(
    store: *mut IorConfigStore,
    asr_endpoint: *const c_char,
    asr_model: *const c_char,
    asr_api_key: *const c_char,
    llm_endpoint: *const c_char,
    llm_model: *const c_char,
    llm_api_key: *const c_char,
    llm_system_prompt: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let Some(path) = paths::active_config_path(&store.paths) else {
        store.last_error = engine_state::to_cstring("unable to resolve config.toml path");
        return 2;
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
    match config_store::save_model_config_to(&path, &update) {
        Ok(_) => {
            refresh_from_disk(store);
            0
        }
        Err(ConfigSaveError::Invalid(err)) => {
            store.last_error = engine_state::to_cstring(&err);
            1
        }
        Err(ConfigSaveError::Io(err)) => {
            store.last_error = engine_state::to_cstring(&err);
            2
        }
    }
}

/// Active `[dict].layers` formatted as a `|`-separated list (e.g. `"core.ior|domain-it-ai.ior"`).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_config_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_dict_layers(
    store: *const IorConfigStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.bufs.dict_layers.as_ptr())
}

/// Validates and atomically persists `[dict].layers` (`|`-separated) with mode `0600`.
/// Returns `0` ok, `-1` null, `1` invalid, `2` IO.
///
/// # Safety
///
/// `store` and `layers_pipe` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_save_dict_layers(
    store: *mut IorConfigStore,
    layers_pipe: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let Some(path) = paths::active_config_path(&store.paths) else {
        store.last_error = engine_state::to_cstring("unable to resolve config.toml path");
        return 2;
    };
    let parsed = match config_store::parse_layers_pipe(&c_str_lossy(layers_pipe)) {
        Ok(list) => list,
        Err(err) => {
            store.last_error = engine_state::to_cstring(&err);
            return 1;
        }
    };
    match config_store::save_dict_layers_to(&path, &parsed) {
        Ok(_) => {
            refresh_from_disk(store);
            0
        }
        Err(ConfigSaveError::Invalid(err)) => {
            store.last_error = engine_state::to_cstring(&err);
            1
        }
        Err(ConfigSaveError::Io(err)) => {
            store.last_error = engine_state::to_cstring(&err);
            2
        }
    }
}

/// Lists installed `*.ior` dictionary packs (`name<TAB>size_bytes<TAB>enabled<TAB>path`
/// lines) using `data_dir` override (when non-empty) plus platform search dirs.
///
/// # Safety
///
/// `store` and `data_dir` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_config_store_available_dict_packs(
    store: *mut IorConfigStore,
    data_dir: *const c_char,
) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return empty_ptr();
    };
    let cfg = startup_user_config_from(&store.paths);
    let scan_paths = match c_str_opt(data_dir) {
        Some(dir) => paths::resolve_runtime_paths(None, Some(PathBuf::from(dir)), None),
        None => store.paths.clone(),
    };
    let rendered = config_store::format_available_dict_packs(&scan_paths, &cfg.dict);
    store.dict_packs_buf = engine_state::to_cstring(&rendered);
    store.dict_packs_buf.as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(ptr: *const c_char) -> String {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn standalone_store_roundtrips_and_reports_validation_errors() {
        let dir = std::env::temp_dir().join(format!("ior-cfg-store-ffi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let c_dir = CString::new(dir.to_string_lossy().as_bytes()).unwrap();
        let asr_ep = CString::new("https://asr.example.com/v1/audio/transcriptions").unwrap();
        let asr_m = CString::new("whisper-1").unwrap();
        let asr_k = CString::new("sk-asr").unwrap();
        let llm_ep = CString::new("https://llm.example.com/v1/chat/completions").unwrap();
        let llm_m = CString::new("qwen3").unwrap();
        let llm_k = CString::new("sk-llm").unwrap();
        let prompt = CString::new("第一行\n第二行").unwrap();
        let bad_ep = CString::new("ftp://invalid").unwrap();

        unsafe {
            assert_eq!(read(ior_config_store_path(std::ptr::null())), "");
            let store = ior_config_store_open(c_dir.as_ptr());
            assert!(read(ior_config_store_path(store)).ends_with("config.toml"));
            assert!(!read(ior_config_store_llm_system_prompt(store)).is_empty());

            let rc = ior_config_store_save_model(
                store,
                asr_ep.as_ptr(),
                asr_m.as_ptr(),
                asr_k.as_ptr(),
                llm_ep.as_ptr(),
                llm_m.as_ptr(),
                llm_k.as_ptr(),
                prompt.as_ptr(),
            );
            assert_eq!(rc, 0, "err={}", read(ior_config_store_last_error(store)));
            assert_eq!(read(ior_config_store_last_error(store)), "");
            assert_eq!(
                read(ior_config_store_llm_system_prompt(store)),
                "第一行\n第二行"
            );

            let bad_rc = ior_config_store_save_model(
                store,
                bad_ep.as_ptr(),
                asr_m.as_ptr(),
                asr_k.as_ptr(),
                llm_ep.as_ptr(),
                llm_m.as_ptr(),
                llm_k.as_ptr(),
                prompt.as_ptr(),
            );
            assert_eq!(bad_rc, 1);
            assert!(!read(ior_config_store_last_error(store)).is_empty());
            assert_eq!(ior_config_store_reload(store), 0);
            assert_eq!(read(ior_config_store_asr_model(store)), "whisper-1");

            // Dict layers & installed .ior pack discovery + comment-preserving save.
            assert_eq!(read(ior_config_store_dict_layers(store)), "core.ior");
            std::fs::write(dir.join("domain-it-ai.ior"), b"dummy-ior").expect("pack");
            let packs = read(ior_config_store_available_dict_packs(store, c_dir.as_ptr()));
            assert!(packs.contains("domain-it-ai.ior\t9\t0\t"), "{packs}");
            let next_layers = CString::new("core.ior|domain-it-ai.ior").unwrap();
            assert_eq!(
                ior_config_store_save_dict_layers(store, next_layers.as_ptr()),
                0
            );
            assert_eq!(
                read(ior_config_store_dict_layers(store)),
                "core.ior|domain-it-ai.ior"
            );
            let packs2 = read(ior_config_store_available_dict_packs(store, c_dir.as_ptr()));
            assert!(packs2.contains("domain-it-ai.ior\t9\t1\t"), "{packs2}");
            let empty_layers = CString::new("   ").unwrap();
            assert_eq!(
                ior_config_store_save_dict_layers(store, empty_layers.as_ptr()),
                1
            );
            ior_config_store_free(store);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
