//! Cross-platform personal lexicon persistence (`0600` atomic write),
//! dual-mechanism real-time reload (explicit reload + throttled mtime/size
//! change detection), inspection formatting, and offline auto-annotation.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use engine_core::annotator::{self, AnnotationResult, PinyinAnnotator, DEFAULT_ANNOTATION_LIMIT};
use engine_core::lexicon::{
    self, default_scope, Lexicon, LexiconEntry, LexiconScope, DEFAULT_PRIORITY,
};
use engine_core::lexicon_store as core_store;

use crate::engine_state::{self, IorEngine};
use crate::paths::RuntimePaths;
use crate::startup::startup_dictionary_from;

/// Minimum interval between automatic filesystem metadata probes on keystrokes.
const AUTO_SYNC_INTERVAL: Duration = Duration::from_millis(250);

/// Lightweight file metadata fingerprint for change detection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileStamp {
    pub exists: bool,
    pub len: u64,
    pub mtime_nanos: u128,
}

/// Tracks the on-disk `lexicon.tsv` state so external edits take effect live
/// without restarting the input method.
#[derive(Debug, Clone, Default)]
pub struct LexiconTracker {
    pub path: Option<PathBuf>,
    pub last_stamp: FileStamp,
    pub last_check: Option<Instant>,
    pub last_error: String,
}

/// Raw string-typed fields arriving from C ABI / UI / CLI callers.
#[derive(Debug, Clone)]
pub struct EntryInput<'a> {
    pub term: &'a str,
    pub pinyins_pipe: &'a str,
    pub aliases_pipe: &'a str,
    pub tags_pipe: &'a str,
    pub description: &'a str,
    pub priority: u32,
    pub flags_csv: &'a str,
}

/// Error kind mapped onto C ABI return codes (`1` invalid/not-found, `2` IO).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LexiconSaveError {
    Invalid(String),
    Io(String),
}

/// Probes `path` metadata without reading file contents.
pub fn file_stamp(path: &Path) -> FileStamp {
    match fs::metadata(path) {
        Ok(meta) => {
            let mtime_nanos = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            FileStamp {
                exists: true,
                len: meta.len(),
                mtime_nanos,
            }
        }
        Err(_) => FileStamp::default(),
    }
}

/// Loads `lexicon.tsv` from `path`; a missing file yields an empty [`Lexicon`].
pub fn load_lexicon_file(path: &Path) -> Result<(Lexicon, FileStamp), String> {
    let stamp = file_stamp(path);
    if !stamp.exists {
        return Ok((lexicon::new(), stamp));
    }
    let bytes = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
    let lex = core_store::from_tsv(&bytes).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok((lex, file_stamp(path)))
}

/// Atomically writes `lex` to `path` with `0600` permissions and `sync_all`.
pub fn save_lexicon_atomic(path: &Path, lex: &Lexicon) -> Result<FileStamp, String> {
    let bytes = core_store::to_tsv(lex);
    write_private_atomic(path, &bytes).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(file_stamp(path))
}

/// Builds a fresh [`Lexicon`] + [`LexiconTracker`] for engine startup.
pub fn startup_lexicon_from(resolved: &RuntimePaths) -> (Lexicon, LexiconTracker) {
    let Some(path) = resolved.lexicon_path.clone() else {
        return (lexicon::new(), LexiconTracker::default());
    };
    match load_lexicon_file(&path) {
        Ok((lex, stamp)) => (
            lex,
            LexiconTracker {
                path: Some(path),
                last_stamp: stamp,
                last_check: Some(Instant::now()),
                last_error: String::new(),
            },
        ),
        Err(err) => {
            eprintln!("ior: lexicon: {err}");
            (
                lexicon::new(),
                LexiconTracker {
                    path: Some(path.clone()),
                    last_stamp: file_stamp(&path),
                    last_check: Some(Instant::now()),
                    last_error: err,
                },
            )
        }
    }
}

/// Builds an offline [`PinyinAnnotator`] from `resolved`'s installed dictionary.
pub fn build_annotator_for(resolved: &RuntimePaths) -> PinyinAnnotator {
    let dict = startup_dictionary_from(resolved);
    annotator::build_annotator(&dict)
}

/// Parses C ABI string fields into a normalized [`LexiconEntry`]. When
/// `pinyins_pipe` is blank and an annotator is supplied, auto-annotates `term`.
pub fn parse_entry_input(
    input: &EntryInput<'_>,
    annotator: Option<&PinyinAnnotator>,
) -> Result<LexiconEntry, String> {
    let mut pinyins = split_pipe(input.pinyins_pipe);
    if pinyins.is_empty() {
        if let Some(ann) = annotator {
            let auto = annotator::annotate_term(ann, input.term, 1);
            if let Some(primary) = auto.primary {
                pinyins.push(primary);
            }
        }
    }
    let (enabled, pinned, always_llm, scope) = parse_flags_csv(input.flags_csv)?;
    let priority = if input.priority == 0 {
        DEFAULT_PRIORITY
    } else {
        input.priority
    };
    lexicon::normalize_entry(LexiconEntry {
        term: input.term.to_string(),
        pinyins,
        aliases: split_pipe(input.aliases_pipe),
        tags: split_pipe(input.tags_pipe),
        description: input.description.to_string(),
        priority,
        pinned,
        always_llm,
        scope,
        enabled,
    })
}

/// Formats filtered entries (`query` + optional `tag`) as canonical TSV text
/// so UIs and CLIs can inspect all user-supplemented entries losslessly.
pub fn render_filtered_tsv(lex: &Lexicon, query: &str, tag: &str) -> String {
    let q = query.trim();
    let t = tag.trim().to_lowercase();
    let matched: Vec<LexiconEntry> = lexicon::search(lex, q)
        .into_iter()
        .filter(|e| t.is_empty() || e.tags.iter().any(|x| x.to_lowercase() == t))
        .cloned()
        .collect();
    match lexicon::from_entries(matched) {
        Ok(sub) => String::from_utf8(core_store::to_tsv(&sub)).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Formats summary statistics as key=value tab-separated fields.
pub fn format_stats(lex: &Lexicon) -> String {
    let st = lexicon::stats(lex);
    format!(
        "total={}\tenabled={}\tpinyin={}\tvoice_asr={}\tvoice_llm={}\tpinned={}",
        st.total, st.enabled, st.pinyin_active, st.voice_asr_active, st.voice_llm_active, st.pinned
    )
}

/// Formats an [`AnnotationResult`] into `candidates_pipe` plus optional warning.
pub fn format_annotation(res: &AnnotationResult) -> (String, String) {
    let pipe = res.candidates.join("|");
    let err = if !res.unresolved.is_empty() {
        let chars: String = res.unresolved.iter().collect();
        format!("unresolved characters: {chars}")
    } else {
        String::new()
    };
    (pipe, err)
}

/// Annotates `term` with default top-4 candidate limit.
pub fn annotate_with(ann: &PinyinAnnotator, term: &str) -> (String, String) {
    format_annotation(&annotator::annotate_term(
        ann,
        term,
        DEFAULT_ANNOTATION_LIMIT,
    ))
}

/// Rebuilds the voice-pipeline lexicon snapshot without interrupting active recordings.
pub fn sync_voice_lexicon(engine: &mut IorEngine) {
    crate::voice::lexicon_snapshot::sync_engine_voice_lexicon(engine);
}

/// Explicitly reloads `lexicon.tsv` into a live [`IorEngine`]. Keeps the
/// previous valid lexicon if disk parsing fails. Returns `0` ok, `1` parse/IO error.
pub fn reload_engine_lexicon(engine: &mut IorEngine) -> i32 {
    if !engine.user_config.dict.personal_lexicon {
        engine_core::session::set_lexicon(&mut engine.session, lexicon::new());
        engine.lexicon_tracker.last_error.clear();
        engine.lexicon_error_buf = engine_state::to_cstring("");
        sync_voice_lexicon(engine);
        engine_state::refresh(engine);
        return 0;
    }
    let Some(path) = engine.lexicon_tracker.path.clone() else {
        engine.lexicon_tracker.last_error.clear();
        engine.lexicon_error_buf = engine_state::to_cstring("");
        sync_voice_lexicon(engine);
        return 0;
    };
    engine.lexicon_tracker.last_check = Some(Instant::now());
    match load_lexicon_file(&path) {
        Ok((lex, stamp)) => {
            engine_core::session::set_lexicon(&mut engine.session, lex);
            engine.lexicon_tracker.last_stamp = stamp;
            engine.lexicon_tracker.last_error.clear();
            engine.lexicon_error_buf = engine_state::to_cstring("");
            sync_voice_lexicon(engine);
            engine_state::refresh(engine);
            0
        }
        Err(err) => {
            eprintln!("ior: lexicon reload failed ({err}); keeping previous lexicon");
            engine.lexicon_tracker.last_stamp = file_stamp(&path);
            engine.lexicon_tracker.last_error = err.clone();
            engine.lexicon_error_buf = engine_state::to_cstring(&err);
            1
        }
    }
}

/// Checks whether `lexicon.tsv` changed on disk (throttled unless `force` is
/// true) and hot-reloads the live [`IorEngine`] automatically when changed.
/// Returns `true` if a reload occurred.
pub fn sync_engine_lexicon(engine: &mut IorEngine, force: bool) -> bool {
    if !engine.user_config.dict.personal_lexicon {
        return false;
    }
    let Some(path) = engine.lexicon_tracker.path.as_ref() else {
        return false;
    };
    let now = Instant::now();
    if !force {
        if let Some(prev) = engine.lexicon_tracker.last_check {
            if now.duration_since(prev) < AUTO_SYNC_INTERVAL {
                return false;
            }
        }
    }
    engine.lexicon_tracker.last_check = Some(now);
    let current = file_stamp(path);
    if current == engine.lexicon_tracker.last_stamp {
        return false;
    }
    reload_engine_lexicon(engine) == 0
}

/// Persists `engine.session.lexicon` atomically to its configured `lexicon.tsv`
/// path and refreshes display buffers.
pub fn persist_engine_lexicon(engine: &mut IorEngine) -> Result<(), LexiconSaveError> {
    if let Some(path) = engine.lexicon_tracker.path.clone() {
        let stamp =
            save_lexicon_atomic(&path, &engine.session.lexicon).map_err(LexiconSaveError::Io)?;
        engine.lexicon_tracker.last_stamp = stamp;
        engine.lexicon_tracker.last_check = Some(Instant::now());
    }
    engine.lexicon_tracker.last_error.clear();
    engine.lexicon_error_buf = engine_state::to_cstring("");
    sync_voice_lexicon(engine);
    engine_state::refresh(engine);
    Ok(())
}

/// Formats promotion recommendations as deterministic `term<TAB>pinyin<TAB>freq` lines.
pub fn format_recommendations(items: &[engine_core::user_dict::PromotionCandidate]) -> String {
    items
        .iter()
        .map(|item| format!("{}\t{}\t{}", item.term, item.pinyin, item.freq))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Loads `userdb.tsv` from `resolved.userdb_path` (empty if missing or unreadable).
pub fn load_userdb_for(resolved: &RuntimePaths) -> engine_core::user_dict::UserDict {
    let Some(path) = resolved.userdb_path.as_ref() else {
        return engine_core::user_dict::new();
    };
    let Ok(bytes) = fs::read(path) else {
        return engine_core::user_dict::new();
    };
    engine_core::user_dict::from_snapshot(&bytes).unwrap_or_else(|_| engine_core::user_dict::new())
}

/// Splits a `|`-separated parameter string (ignoring empty segments).
fn split_pipe(raw: &str) -> Vec<String> {
    raw.split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// Parses comma-separated flags; blank string yields defaults (all enabled).
fn parse_flags_csv(raw: &str) -> Result<(bool, bool, bool, LexiconScope), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((true, false, false, default_scope()));
    }
    let mut enabled = false;
    let mut pinned = false;
    let mut always_llm = false;
    let mut scope = LexiconScope {
        pinyin: false,
        voice_asr: false,
        voice_llm: false,
    };
    if trimmed.eq_ignore_ascii_case("none") {
        return Ok((enabled, pinned, always_llm, scope));
    }
    for token in trimmed.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match token {
            "enabled" => enabled = true,
            "pinned" => pinned = true,
            "always_llm" => always_llm = true,
            "pinyin" => scope.pinyin = true,
            "voice_asr" => scope.voice_asr = true,
            "voice_llm" => scope.voice_llm = true,
            "none" => {}
            other => return Err(format!("unknown lexicon flag `{other}`")),
        }
    }
    Ok((enabled, pinned, always_llm, scope))
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tsv.tmp.{}-{seq}", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)
}
