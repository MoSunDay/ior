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

/// Active `[dict].layers` formatted as a `|`-separated list.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_config_dict_layers(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(e) => e.model_config_bufs.dict_layers.as_ptr(),
        None => empty_ptr(),
    }
}

/// Validates, persists (`0600`), and hot-reloads `[dict].layers` (`|`-separated).
/// Returns `0` ok, `-1` null, `1` invalid, `2` IO.
///
/// # Safety
///
/// `engine` and `layers_pipe` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_set_dict_layers(
    engine: *mut IorEngine,
    layers_pipe: *const c_char,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    config_store::set_dict_layers(engine, &c_str_lossy(layers_pipe))
}

/// Lists installed `*.ior` dictionary packs (`name<TAB>size_bytes<TAB>enabled<TAB>path`
/// lines) discovered from `engine`'s configured data and extra directories.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_available_dict_packs(engine: *mut IorEngine) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let rendered =
        config_store::format_available_dict_packs(&engine.paths, &engine.user_config.dict);
    engine.lexicon_stats_buf = crate::engine_state::to_cstring(&rendered);
    engine.lexicon_stats_buf.as_ptr()
}

/// Imports external vocabulary text (TSV, Rime `.dict.yaml`, `ior-lexicon-v1`,
/// or plain-text / Markdown wordlists with auto-annotation) directly into a
/// live [`IorEngine`], persists atomically (`0600`) when `dry_run == 0`, and
/// refreshes both pinyin and voice snapshots immediately.
///
/// # Safety
///
/// `engine` and all string pointers must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_import_text(
    engine: *mut IorEngine,
    raw_text: *const c_char,
    strategy: *const c_char,
    default_tag: *const c_char,
    default_priority: u32,
    dry_run: u32,
) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let strat_raw = c_str_lossy(strategy);
    let parsed_strategy = if strat_raw.trim().is_empty() {
        engine_core::lexicon_import::ImportStrategy::Skip
    } else {
        match engine_core::lexicon_import::ImportStrategy::parse(&strat_raw) {
            Ok(s) => s,
            Err(err) => {
                engine.lexicon_tracker.last_error = err.clone();
                engine.lexicon_error_buf = crate::engine_state::to_cstring(&err);
                return empty_ptr();
            }
        }
    };
    let opts = engine_core::lexicon_import::ImportOptions {
        strategy: parsed_strategy,
        default_tag: c_str_lossy(default_tag),
        default_priority,
        dry_run: dry_run != 0,
    };
    let text = c_str_lossy(raw_text);
    let ann = std::sync::Arc::clone(engine.lexicon_annotator.get_or_insert_with(|| {
        std::sync::Arc::new(engine_core::annotator::build_annotator(
            &engine.session.dict,
        ))
    }));
    let report = engine_core::lexicon_import::import_into_lexicon(
        &mut engine.session.lexicon,
        &text,
        Some(&ann),
        &opts,
    );
    if !opts.dry_run {
        if let Err(err) = crate::lexicon_store::persist_engine_lexicon(engine) {
            let msg = match err {
                crate::lexicon_store::LexiconSaveError::Invalid(m)
                | crate::lexicon_store::LexiconSaveError::Io(m) => m,
            };
            engine.lexicon_tracker.last_error = msg.clone();
            engine.lexicon_error_buf = crate::engine_state::to_cstring(&msg);
            return empty_ptr();
        }
    }
    let mut lines = vec![format!(
        "format={}\ttotal={}\tadded={}\tconflicts={}\tfailed={}\tdry_run={}",
        report.format.map_or("unknown", |f| f.name()),
        report.total_rows,
        report.added.len(),
        report.conflicts.len(),
        report.failed.len(),
        u32::from(opts.dry_run),
    )];
    if let Some(warn) = &report.large_list_warning {
        lines.push(format!("warning\t{warn}"));
    }
    for f in report.failed.iter().take(20) {
        lines.push(format!("failed\t{}\t{}\t{}", f.line, f.reason, f.raw));
    }
    engine.lexicon_list_buf = crate::engine_state::to_cstring(&lines.join("\n"));
    engine.lexicon_list_buf.as_ptr()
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
            let next_layers = CString::new("core.ior|domain-it-ai.ior").unwrap();
            assert_eq!(ior_engine_set_dict_layers(engine, next_layers.as_ptr()), 0);
            assert_eq!(
                read(ior_engine_config_dict_layers(engine)),
                "core.ior|domain-it-ai.ior"
            );
            let packs = read(ior_engine_available_dict_packs(engine));
            assert!(
                packs.lines().any(|line| {
                    let cols: Vec<&str> = line.split('\t').collect();
                    cols.len() >= 3 && cols[0] == "domain-it-ai.ior" && cols[2] == "1"
                }),
                "{packs}"
            );
            let imp_raw = CString::new("- Qwen3\n").unwrap();
            let imp_strat = CString::new("skip").unwrap();
            let imp_tag = CString::new("AI").unwrap();
            let dry = read(ior_engine_lexicon_import_text(
                engine,
                imp_raw.as_ptr(),
                imp_strat.as_ptr(),
                imp_tag.as_ptr(),
                100,
                1,
            ));
            assert!(
                dry.contains("added=1") && dry.contains("dry_run=1"),
                "{dry}"
            );
            let applied = read(ior_engine_lexicon_import_text(
                engine,
                imp_raw.as_ptr(),
                imp_strat.as_ptr(),
                imp_tag.as_ptr(),
                100,
                0,
            ));
            assert!(
                applied.contains("added=1") && applied.contains("dry_run=0"),
                "{applied}"
            );
            assert!(dir.join("lexicon.tsv").exists());
            ior_engine_free(engine);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
