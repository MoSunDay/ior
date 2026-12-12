//! Standalone personal-lexicon store C ABI (`IorLexiconStoreC`, ABI v3 additive).
//!
//! Lifecycle, reload, inspection (`count`, `list_tsv`, `tags`, `stats`), and
//! offline auto-annotation live here; mutating symbols (`upsert`, `update`,
//! `remove`, `set_enabled`, `add_alias`) live in [`mutate`].

mod mutate;

pub use mutate::{
    ior_lexicon_store_add_alias, ior_lexicon_store_import_text,
    ior_lexicon_store_register_misheard, ior_lexicon_store_remove, ior_lexicon_store_set_enabled,
    ior_lexicon_store_update, ior_lexicon_store_upsert,
};

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;

use engine_core::annotator::PinyinAnnotator;
use engine_core::lexicon::{self, Lexicon};

use crate::engine_state;
use crate::ffi::empty_ptr;
use crate::lexicon_store::{self, FileStamp};
use crate::paths::{self, RuntimePaths};

/// Opaque standalone lexicon-store handle (`IorLexiconStoreC` in C).
pub struct IorLexiconStore {
    pub(super) paths: RuntimePaths,
    pub(super) lexicon: Lexicon,
    pub(super) stamp: FileStamp,
    pub(super) annotator: Option<PinyinAnnotator>,
    path_buf: CString,
    list_buf: CString,
    tags_buf: CString,
    stats_buf: CString,
    annotate_buf: CString,
    pub(super) import_buf: CString,
    pub(super) last_error: CString,
}

pub(super) fn c_str_opt(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller passes null or a live NUL-terminated UTF-8 string.
    let s = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    (!s.is_empty()).then_some(s)
}

pub(super) fn c_str_lossy(ptr: *const c_char) -> String {
    c_str_opt(ptr).unwrap_or_default()
}

pub(super) fn as_ref<'a>(ptr: *const IorLexiconStore) -> Option<&'a IorLexiconStore> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: null-checked; pointer originates from `ior_lexicon_store_open`.
        Some(unsafe { &*ptr })
    }
}

pub(super) fn as_mut<'a>(ptr: *mut IorLexiconStore) -> Option<&'a mut IorLexiconStore> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: null-checked; exclusive single-thread handle.
        Some(unsafe { &mut *ptr })
    }
}

pub(super) fn ensure_annotator(store: &mut IorLexiconStore) -> &PinyinAnnotator {
    let paths = &store.paths;
    store
        .annotator
        .get_or_insert_with(|| lexicon_store::build_annotator_for(paths))
}

pub(super) fn persist(store: &mut IorLexiconStore) -> i32 {
    let Some(path) = store.paths.lexicon_path.clone() else {
        store.last_error = engine_state::to_cstring("unable to resolve lexicon.tsv path");
        return 2;
    };
    match lexicon_store::save_lexicon_atomic(&path, &store.lexicon) {
        Ok(stamp) => {
            store.stamp = stamp;
            store.last_error = engine_state::to_cstring("");
            0
        }
        Err(err) => {
            store.last_error = engine_state::to_cstring(&err);
            2
        }
    }
}

pub(super) fn set_err(store: &mut IorLexiconStore, err: &str) {
    store.last_error = engine_state::to_cstring(err);
}

/// Opens a standalone personal lexicon store (`data_dir`/`bundle_data_dir` may
/// be null for platform defaults).
///
/// # Safety
///
/// String pointers must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_open(
    data_dir: *const c_char,
    bundle_data_dir: *const c_char,
) -> *mut IorLexiconStore {
    let resolved = paths::resolve_runtime_paths(
        None,
        c_str_opt(data_dir).map(PathBuf::from),
        c_str_opt(bundle_data_dir).map(PathBuf::from),
    );
    let (lex, tracker) = lexicon_store::startup_lexicon_from(&resolved);
    let path_str = tracker
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    Box::into_raw(Box::new(IorLexiconStore {
        paths: resolved,
        lexicon: lex,
        stamp: tracker.last_stamp,
        annotator: None,
        path_buf: engine_state::to_cstring(&path_str),
        list_buf: engine_state::to_cstring(""),
        tags_buf: engine_state::to_cstring(""),
        stats_buf: engine_state::to_cstring(""),
        annotate_buf: engine_state::to_cstring(""),
        import_buf: engine_state::to_cstring(""),
        last_error: engine_state::to_cstring(&tracker.last_error),
    }))
}

/// Frees a handle returned by `ior_lexicon_store_open` (null is a no-op).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_free(store: *mut IorLexiconStore) {
    if !store.is_null() {
        // SAFETY: pointer originated from `Box::into_raw` in `open`.
        drop(unsafe { Box::from_raw(store) });
    }
}

/// Re-reads `lexicon.tsv` from disk (keeping previous state on parse error).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_reload(store: *mut IorLexiconStore) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let Some(path) = store.paths.lexicon_path.clone() else {
        set_err(store, "");
        return 0;
    };
    match lexicon_store::load_lexicon_file(&path) {
        Ok((lex, stamp)) => {
            store.lexicon = lex;
            store.stamp = stamp;
            set_err(store, "");
            0
        }
        Err(err) => {
            set_err(store, &err);
            1
        }
    }
}

/// Filesystem path of `lexicon.tsv`.
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_path(store: *const IorLexiconStore) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.path_buf.as_ptr())
}

/// Last validation or IO error message (`""` when ok).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_last_error(
    store: *const IorLexiconStore,
) -> *const c_char {
    as_ref(store).map_or(empty_ptr(), |s| s.last_error.as_ptr())
}

/// Total number of supplemented entries (enabled + disabled).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_count(store: *const IorLexiconStore) -> u32 {
    as_ref(store).map_or(0, |s| lexicon::len(&s.lexicon) as u32)
}

/// Returns filtered entries (`query` / `tag`, null/empty = all) as `# ior lexicon v1` TSV.
///
/// # Safety
///
/// `store` and string pointers must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_list_tsv(
    store: *mut IorLexiconStore,
    query: *const c_char,
    tag: *const c_char,
) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return empty_ptr();
    };
    let rendered =
        lexicon_store::render_filtered_tsv(&store.lexicon, &c_str_lossy(query), &c_str_lossy(tag));
    store.list_buf = engine_state::to_cstring(&rendered);
    store.list_buf.as_ptr()
}

/// Returns `|`-separated sorted distinct tags across supplemented entries.
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_tags(store: *mut IorLexiconStore) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return empty_ptr();
    };
    let joined = lexicon::list_tags(&store.lexicon).join("|");
    store.tags_buf = engine_state::to_cstring(&joined);
    store.tags_buf.as_ptr()
}

/// Returns tab-separated `key=value` summary counts.
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_stats(store: *mut IorLexiconStore) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return empty_ptr();
    };
    let summary = lexicon_store::format_stats(&store.lexicon);
    store.stats_buf = engine_state::to_cstring(&summary);
    store.stats_buf.as_ptr()
}

/// Offline auto-annotates `term`, returning `|`-separated top-4 canonical keys.
///
/// # Safety
///
/// `store` and `term` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_annotate(
    store: *mut IorLexiconStore,
    term: *const c_char,
) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return empty_ptr();
    };
    let term_str = c_str_lossy(term);
    let (pipe, err) = lexicon_store::annotate_with(ensure_annotator(store), &term_str);
    store.annotate_buf = engine_state::to_cstring(&pipe);
    set_err(store, &err);
    store.annotate_buf.as_ptr()
}

/// Returns high-frequency self-learned unlogged phrases (`term<TAB>pinyin<TAB>freq`
/// lines) from `userdb.tsv` that are not yet in the installed dictionary or personal
/// lexicon. Passing `min_freq == 0` uses the default threshold (`3`).
///
/// # Safety
///
/// `store` must be null or a live pointer from `ior_lexicon_store_open`.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_recommendations(
    store: *mut IorLexiconStore,
    min_freq: u32,
) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return empty_ptr();
    };
    let user = lexicon_store::load_userdb_for(&store.paths);
    let dict = crate::startup::startup_dictionary_from(&store.paths);
    let recs = engine_core::user_dict::recommend_promotions(&user, &dict, &store.lexicon, min_freq);
    let rendered = lexicon_store::format_recommendations(&recs);
    store.list_buf = engine_state::to_cstring(&rendered);
    store.list_buf.as_ptr()
}
