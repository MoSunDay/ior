//! Live-engine personal-lexicon C ABI (ABI v3 additive).
//!
//! Used by embedded host UIs (e.g. macOS `PreferencesWindow.swift`) and live
//! fcitx5/IMK shells to inspect, edit, auto-annotate, and hot-reload personal
//! lexicon entries in real time with zero restart.

use std::ffi::{c_char, CStr};

use engine_core::annotator::{self, PinyinAnnotator};
use engine_core::lexicon;

use crate::engine_state::{self, IorEngine};
use crate::ffi::{as_mut, as_ref, empty_ptr};
use crate::lexicon_store::{self, EntryInput, LexiconSaveError};

fn c_str_lossy(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: caller passes null or a live NUL-terminated UTF-8 string.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn ensure_engine_annotator(engine: &mut IorEngine) -> &PinyinAnnotator {
    if engine.lexicon_annotator.is_none() {
        engine.lexicon_annotator = Some(std::sync::Arc::new(annotator::build_annotator(
            &engine.session.dict,
        )));
    }
    engine
        .lexicon_annotator
        .as_deref()
        .expect("annotator initialized")
}

fn set_err(engine: &mut IorEngine, msg: &str) {
    engine.lexicon_tracker.last_error = msg.to_string();
    engine.lexicon_error_buf = engine_state::to_cstring(msg);
}

fn save_live(engine: &mut IorEngine) -> i32 {
    match lexicon_store::persist_engine_lexicon(engine) {
        Ok(()) => 0,
        Err(LexiconSaveError::Invalid(err)) => {
            set_err(engine, &err);
            1
        }
        Err(LexiconSaveError::Io(err)) => {
            set_err(engine, &err);
            2
        }
    }
}

/// Explicitly reloads `lexicon.tsv` from disk into `engine` without restarting.
/// Returns `0` ok, `-1` null, `1` parse/IO error (keeps previous valid lexicon).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_reload_lexicon(engine: *mut IorEngine) -> i32 {
    as_mut(engine).map_or(-1, lexicon_store::reload_engine_lexicon)
}

/// Checks `lexicon.tsv` file metadata and hot-reloads if changed on disk.
/// Returns `1` if reloaded, `0` if unchanged, `-1` if null.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_sync_lexicon(engine: *mut IorEngine) -> i32 {
    as_mut(engine).map_or(-1, |e| {
        i32::from(lexicon_store::sync_engine_lexicon(e, true))
    })
}

/// Active `lexicon.tsv` path on disk.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_path(engine: *const IorEngine) -> *const c_char {
    as_ref(engine).map_or(empty_ptr(), |e| e.lexicon_path_buf.as_ptr())
}

/// Last lexicon error message (`""` when ok).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_last_error(engine: *const IorEngine) -> *const c_char {
    as_ref(engine).map_or(empty_ptr(), |e| e.lexicon_error_buf.as_ptr())
}

/// Total number of supplemented entries currently loaded in `engine`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_count(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| lexicon::len(&e.session.lexicon) as u32)
}

/// Returns filtered supplemented entries (`query` / `tag`, null/empty = all)
/// as canonical `# ior lexicon v1` TSV text.
///
/// # Safety
///
/// `engine`, `query`, and `tag` must be null or live NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_list_tsv(
    engine: *mut IorEngine,
    query: *const c_char,
    tag: *const c_char,
) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    lexicon_store::sync_engine_lexicon(engine, false);
    let rendered = lexicon_store::render_filtered_tsv(
        &engine.session.lexicon,
        &c_str_lossy(query),
        &c_str_lossy(tag),
    );
    engine.lexicon_list_buf = engine_state::to_cstring(&rendered);
    engine.lexicon_list_buf.as_ptr()
}

/// Returns `|`-separated sorted distinct tags in `engine`'s personal lexicon.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_tags(engine: *mut IorEngine) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let joined = lexicon::list_tags(&engine.session.lexicon).join("|");
    engine.lexicon_tags_buf = engine_state::to_cstring(&joined);
    engine.lexicon_tags_buf.as_ptr()
}

/// Returns tab-separated `key=value` summary counts for `engine`'s personal lexicon.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_stats(engine: *mut IorEngine) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let summary = lexicon_store::format_stats(&engine.session.lexicon);
    engine.lexicon_stats_buf = engine_state::to_cstring(&summary);
    engine.lexicon_stats_buf.as_ptr()
}

/// Offline auto-annotates `term` using `engine`'s loaded dictionary.
///
/// # Safety
///
/// `engine` and `term` must be null or live NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_annotate(
    engine: *mut IorEngine,
    term: *const c_char,
) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let term_str = c_str_lossy(term);
    let (pipe, err) = lexicon_store::annotate_with(ensure_engine_annotator(engine), &term_str);
    engine.lexicon_annotate_buf = engine_state::to_cstring(&pipe);
    set_err(engine, &err);
    engine.lexicon_annotate_buf.as_ptr()
}

/// Inserts or updates a personal lexicon entry on the live engine, persists
/// atomically (`0600`), and refreshes immediately. Returns `0` ok, `-1` null, `1` invalid, `2` IO.
///
/// # Safety
///
/// `engine` and all string pointers must be null or live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_upsert(
    engine: *mut IorEngine,
    term: *const c_char,
    pinyins_pipe: *const c_char,
    aliases_pipe: *const c_char,
    tags_pipe: *const c_char,
    description: *const c_char,
    priority: u32,
    flags_csv: *const c_char,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    let t = c_str_lossy(term);
    let py = c_str_lossy(pinyins_pipe);
    let al = c_str_lossy(aliases_pipe);
    let tg = c_str_lossy(tags_pipe);
    let desc = c_str_lossy(description);
    let fl = c_str_lossy(flags_csv);
    let input = EntryInput {
        term: &t,
        pinyins_pipe: &py,
        aliases_pipe: &al,
        tags_pipe: &tg,
        description: &desc,
        priority,
        flags_csv: &fl,
    };
    let ann = py
        .trim()
        .is_empty()
        .then(|| ensure_engine_annotator(engine).clone());
    let entry = match lexicon_store::parse_entry_input(&input, ann.as_ref()) {
        Ok(e) => e,
        Err(err) => {
            set_err(engine, &err);
            return 1;
        }
    };
    if let Err(err) = lexicon::upsert(&mut engine.session.lexicon, entry) {
        set_err(engine, &err);
        return 1;
    }
    save_live(engine)
}

/// Edits an existing entry in place (including term rename), persists atomically
/// (`0600`), and refreshes immediately. Returns `0` ok, `-1` null, `1` invalid, `2` IO.
///
/// # Safety
///
/// `engine` and all string pointers must be null or live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_update(
    engine: *mut IorEngine,
    old_term: *const c_char,
    new_term: *const c_char,
    pinyins_pipe: *const c_char,
    aliases_pipe: *const c_char,
    tags_pipe: *const c_char,
    description: *const c_char,
    priority: u32,
    flags_csv: *const c_char,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    let old_t = c_str_lossy(old_term);
    let new_t = c_str_lossy(new_term);
    let py = c_str_lossy(pinyins_pipe);
    let al = c_str_lossy(aliases_pipe);
    let tg = c_str_lossy(tags_pipe);
    let desc = c_str_lossy(description);
    let fl = c_str_lossy(flags_csv);
    let input = EntryInput {
        term: &new_t,
        pinyins_pipe: &py,
        aliases_pipe: &al,
        tags_pipe: &tg,
        description: &desc,
        priority,
        flags_csv: &fl,
    };
    let ann = py
        .trim()
        .is_empty()
        .then(|| ensure_engine_annotator(engine).clone());
    let entry = match lexicon_store::parse_entry_input(&input, ann.as_ref()) {
        Ok(e) => e,
        Err(err) => {
            set_err(engine, &err);
            return 1;
        }
    };
    if let Err(err) = lexicon::update_entry(&mut engine.session.lexicon, &old_t, entry) {
        set_err(engine, &err);
        return 1;
    }
    save_live(engine)
}

/// Removes `term` from the live engine, persists atomically, and refreshes.
///
/// # Safety
///
/// `engine` and `term` must be null or live NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_remove(
    engine: *mut IorEngine,
    term: *const c_char,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    let t = c_str_lossy(term);
    if !lexicon::remove(&mut engine.session.lexicon, &t) {
        set_err(
            engine,
            &format!("lexicon entry `{}` does not exist", t.trim()),
        );
        return 1;
    }
    save_live(engine)
}

/// Toggles `enabled` on `term`, persists atomically, and refreshes.
///
/// # Safety
///
/// `engine` and `term` must be null or live NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_set_enabled(
    engine: *mut IorEngine,
    term: *const c_char,
    enabled: u32,
) -> i32 {
    let Some(engine) = as_mut(engine) else {
        return -1;
    };
    let t = c_str_lossy(term);
    if !lexicon::set_enabled(&mut engine.session.lexicon, &t, enabled != 0) {
        set_err(
            engine,
            &format!("lexicon entry `{}` does not exist", t.trim()),
        );
        return 1;
    }
    save_live(engine)
}

/// Returns high-frequency self-learned unlogged phrases (`term<TAB>pinyin<TAB>freq`
/// lines) recommended for promotion into the personal lexicon. Passing `min_freq == 0`
/// uses the default threshold (`3`).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new*`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_lexicon_recommendations(
    engine: *mut IorEngine,
    min_freq: u32,
) -> *const c_char {
    let Some(engine) = as_mut(engine) else {
        return empty_ptr();
    };
    let recs = engine_core::user_dict::recommend_promotions(
        &engine.session.user_dict,
        &engine.session.dict,
        &engine.session.lexicon,
        min_freq,
    );
    let rendered = lexicon_store::format_recommendations(&recs);
    engine.lexicon_list_buf = engine_state::to_cstring(&rendered);
    engine.lexicon_list_buf.as_ptr()
}
