//! Mutating C ABI entry points for [`IorLexiconStore`]: upsert, in-place edit
//! (including term rename), remove, enable toggle, and ASR alias addition.

use std::ffi::c_char;

use engine_core::lexicon::{self, LexiconEntry};

use super::{as_mut, c_str_lossy, ensure_annotator, persist, set_err, IorLexiconStore};
use crate::lexicon_store::{self, EntryInput};

fn parse_c_entry(
    store: &mut IorLexiconStore,
    fields: &[*const c_char; 6],
    priority: u32,
) -> Result<LexiconEntry, String> {
    let vals: Vec<String> = fields.iter().map(|&p| c_str_lossy(p)).collect();
    let input = EntryInput {
        term: &vals[0],
        pinyins_pipe: &vals[1],
        aliases_pipe: &vals[2],
        tags_pipe: &vals[3],
        description: &vals[4],
        priority,
        flags_csv: &vals[5],
    };
    let ann = vals[1]
        .trim()
        .is_empty()
        .then(|| ensure_annotator(store).clone());
    lexicon_store::parse_entry_input(&input, ann.as_ref())
}

/// Inserts or updates an entry (auto-annotates if `pinyins_pipe` is empty) and
/// atomically writes `lexicon.tsv` (`0600`). Returns `0` ok, `-1` null, `1` invalid, `2` IO.
///
/// # Safety
///
/// `store` and all string pointers must be null or live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_upsert(
    store: *mut IorLexiconStore,
    term: *const c_char,
    pinyins_pipe: *const c_char,
    aliases_pipe: *const c_char,
    tags_pipe: *const c_char,
    description: *const c_char,
    priority: u32,
    flags_csv: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let fields = [
        term,
        pinyins_pipe,
        aliases_pipe,
        tags_pipe,
        description,
        flags_csv,
    ];
    match parse_c_entry(store, &fields, priority)
        .and_then(|entry| lexicon::upsert(&mut store.lexicon, entry).map(|_| ()))
    {
        Ok(()) => persist(store),
        Err(err) => {
            set_err(store, &err);
            1
        }
    }
}

/// Edits an existing entry in place (including renaming `old_term` to `new_term`)
/// and atomically writes `lexicon.tsv` (`0600`). Returns `0` ok, `-1` null, `1` invalid, `2` IO.
///
/// # Safety
///
/// `store` and all string pointers must be null or live NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_update(
    store: *mut IorLexiconStore,
    old_term: *const c_char,
    new_term: *const c_char,
    pinyins_pipe: *const c_char,
    aliases_pipe: *const c_char,
    tags_pipe: *const c_char,
    description: *const c_char,
    priority: u32,
    flags_csv: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let old_t = c_str_lossy(old_term);
    let fields = [
        new_term,
        pinyins_pipe,
        aliases_pipe,
        tags_pipe,
        description,
        flags_csv,
    ];
    match parse_c_entry(store, &fields, priority)
        .and_then(|entry| lexicon::update_entry(&mut store.lexicon, &old_t, entry))
    {
        Ok(()) => persist(store),
        Err(err) => {
            set_err(store, &err);
            1
        }
    }
}

/// Removes `term` and atomically writes `lexicon.tsv`. Returns `0` ok, `1` missing, `2` IO.
///
/// # Safety
///
/// `store` and `term` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_remove(
    store: *mut IorLexiconStore,
    term: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let t = c_str_lossy(term);
    if !lexicon::remove(&mut store.lexicon, &t) {
        set_err(
            store,
            &format!("lexicon entry `{}` does not exist", t.trim()),
        );
        return 1;
    }
    persist(store)
}

/// Toggles `enabled` for `term` and atomically writes `lexicon.tsv`.
///
/// # Safety
///
/// `store` and `term` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_set_enabled(
    store: *mut IorLexiconStore,
    term: *const c_char,
    enabled: u32,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let t = c_str_lossy(term);
    if !lexicon::set_enabled(&mut store.lexicon, &t, enabled != 0) {
        set_err(
            store,
            &format!("lexicon entry `{}` does not exist", t.trim()),
        );
        return 1;
    }
    persist(store)
}

/// Appends one ASR misrecognition / alias to `term` and atomically writes `lexicon.tsv`.
///
/// # Safety
///
/// `store`, `term`, and `alias` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_add_alias(
    store: *mut IorLexiconStore,
    term: *const c_char,
    alias: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    if let Err(err) =
        lexicon::add_alias(&mut store.lexicon, &c_str_lossy(term), &c_str_lossy(alias))
    {
        set_err(store, &err);
        return 1;
    }
    persist(store)
}

/// Registers a user-confirmed voice misrecognition (`misheard -> term`) with an
/// optional semantic `description`, auto-creating and auto-annotating `term` if
/// new, and atomically writes `lexicon.tsv` (`0600`). Returns `0` ok, `-1` null,
/// `1` invalid input, `2` IO error.
///
/// # Safety
///
/// `store` and all string pointers must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_register_misheard(
    store: *mut IorLexiconStore,
    term: *const c_char,
    misheard: *const c_char,
    description: *const c_char,
) -> i32 {
    let Some(store) = as_mut(store) else {
        return -1;
    };
    let term_s = c_str_lossy(term);
    let misheard_s = c_str_lossy(misheard);
    let desc_s = c_str_lossy(description);
    let needs_pinyins = lexicon::get(&store.lexicon, &term_s).is_none_or(|e| e.pinyins.is_empty());
    let default_pinyins: Vec<String> = if needs_pinyins {
        let ann = ensure_annotator(store);
        engine_core::annotator::annotate_term(ann, &term_s, 1)
            .primary
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    if let Err(err) = lexicon::register_misheard(
        &mut store.lexicon,
        &term_s,
        &misheard_s,
        default_pinyins,
        &desc_s,
        &[],
    ) {
        set_err(store, &err);
        return 1;
    }
    persist(store)
}

/// Imports external vocabulary text (TSV, Rime `.dict.yaml`, `ior-lexicon-v1`,
/// or plain-text / Markdown wordlists with auto-annotation) into the store.
///
/// `strategy`: `"skip"`, `"overwrite"`, or `"boost"` (empty -> `"skip"`).
/// When `dry_run != 0`, evaluates without mutating the store or writing disk.
/// Returns a NUL-terminated multi-line report string (`format=...`, `added=...`,
/// `conflicts=...`, `failed=...`, optional `warning=...`, plus failure/preview
/// lines) borrowed from `store`, or empty string on invalid strategy/IO error
/// (check `ior_lexicon_store_last_error`).
///
/// # Safety
///
/// `store` and all string pointers must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ior_lexicon_store_import_text(
    store: *mut IorLexiconStore,
    raw_text: *const c_char,
    strategy: *const c_char,
    default_tag: *const c_char,
    default_priority: u32,
    dry_run: u32,
) -> *const c_char {
    let Some(store) = as_mut(store) else {
        return crate::ffi::empty_ptr();
    };
    let strat_raw = c_str_lossy(strategy);
    let parsed_strategy = if strat_raw.trim().is_empty() {
        engine_core::lexicon_import::ImportStrategy::Skip
    } else {
        match engine_core::lexicon_import::ImportStrategy::parse(&strat_raw) {
            Ok(s) => s,
            Err(err) => {
                set_err(store, &err);
                return crate::ffi::empty_ptr();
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
    let ann = ensure_annotator(store).clone();
    let report = engine_core::lexicon_import::import_into_lexicon(
        &mut store.lexicon,
        &text,
        Some(&ann),
        &opts,
    );
    if !opts.dry_run && persist(store) != 0 {
        return crate::ffi::empty_ptr();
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
    store.import_buf = crate::engine_state::to_cstring(&lines.join("\n"));
    store.import_buf.as_ptr()
}
