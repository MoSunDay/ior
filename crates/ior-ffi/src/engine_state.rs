//! Internal engine state behind the C ABI ([`crate::ffi`]).
//!
//! [`IorEngine`] owns an engine-core [`Session`], the C-string buffers
//! backing FFI return pointers, the voice runtime, resolved platform paths,
//! and the shared cross-platform host controller state ([`crate::host_state`]).

use std::ffi::CString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use engine_core::annotator::PinyinAnnotator;
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use engine_core::lm::GramModel;
use engine_core::reorder::ReorderOutcome;
use engine_core::session::{self, ProcessResult, Session};
use engine_core::user_dict::{self, UserDict};
use ior_config as user_config;

use crate::config_store::{self, ModelConfigBufs};
use crate::cui_bridge::{self, CuiSessionState};
use crate::host_state::{self, HostState};
use crate::lexicon_store::{self, LexiconTracker};
use crate::paths::{self, RuntimePaths};
use crate::startup::{
    startup_dictionary_for, startup_lm_from, startup_user_config_from, to_engine_config,
};
use crate::voice;

/// Opaque engine handed to C hosts (Linux fcitx5 and macOS IMK).
pub struct IorEngine {
    pub session: Session,
    pub preedit_buf: CString,
    pub commit_buf: CString,
    pub commit_taken: bool,
    pub candidates_buf: Vec<CString>,
    pub page_keys: crate::keysym::PageKeys,
    pub voice: voice::VoiceRuntime,
    pub paths: RuntimePaths,
    pub host: HostState,
    pub cui: CuiSessionState,
    pub user_config: user_config::Config,
    pub model_config_bufs: ModelConfigBufs,
    pub lexicon_tracker: LexiconTracker,
    pub lexicon_annotator: Option<Arc<PinyinAnnotator>>,
    pub voice_dict_arc: Option<Arc<Dictionary>>,
    pub lexicon_list_buf: CString,
    pub lexicon_tags_buf: CString,
    pub lexicon_stats_buf: CString,
    pub lexicon_annotate_buf: CString,
    pub lexicon_path_buf: CString,
    pub lexicon_error_buf: CString,
}

/// Builds an engine using default platform paths (Linux XDG / macOS App Support).
pub fn new_engine() -> IorEngine {
    new_engine_with_dirs(None, None, None)
}

/// Builds an engine with optional host-provided directory overrides
/// (e.g. macOS IMK passes `Application Support/ior` and `Bundle.resourcePath`).
pub fn new_engine_with_dirs(
    config_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    bundle_data_dir: Option<PathBuf>,
) -> IorEngine {
    let resolved = paths::resolve_runtime_paths(config_dir, data_dir, bundle_data_dir);
    let user = startup_user_config_from(&resolved);
    let (lex, tracker) = lexicon_store::startup_lexicon_from(&resolved);
    let lex_path = tracker
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let lex_err = tracker.last_error.clone();
    let dict = startup_dictionary_for(&resolved, &user.dict);
    let use_lexicon = user.dict.personal_lexicon;
    let mut engine = new_engine_with_user_config(user, dict, startup_lm_from(&resolved));
    if use_lexicon {
        session::set_lexicon(&mut engine.session, lex);
    }
    engine.lexicon_tracker = tracker;
    engine.lexicon_path_buf = to_cstring(&lex_path);
    engine.lexicon_error_buf = to_cstring(&lex_err);
    engine.paths = resolved;
    lexicon_store::sync_voice_lexicon(&mut engine);
    refresh(&mut engine);
    engine
}

/// Builds an engine from an explicit parsed `ior_config::Config`, dictionary
/// and optional language model.
pub fn new_engine_with_user_config(
    user: user_config::Config,
    dict: Dictionary,
    lm_model: Option<GramModel>,
) -> IorEngine {
    let voice_settings = voice::settings::settings_from_config(&user);
    let mut engine = new_engine_with_voice(to_engine_config(&user), dict, lm_model, voice_settings);
    let voice_hk = voice::hotkey(&engine.voice);
    let polish_hk = voice::polish_hotkey(&engine.voice);
    engine.host.quick_add_hotkey =
        host_state::resolve_quick_add_hotkey(&user.dict.quick_add_hotkey, voice_hk, polish_hk);
    engine.model_config_bufs = config_store::model_config_bufs(&user);
    engine.user_config = user;
    engine
}

/// Builds an engine over caller-supplied config + dictionary without a
/// language model. Tests use this to stay independent of host data.
pub fn new_engine_with(engine_config: EngineConfig, dict: Dictionary) -> IorEngine {
    new_engine_with_lm(engine_config, dict, None)
}

/// Builds an engine over caller-supplied config, dictionary and optional LM.
pub fn new_engine_with_lm(
    engine_config: EngineConfig,
    dict: Dictionary,
    lm_model: Option<GramModel>,
) -> IorEngine {
    new_engine_with_voice(
        engine_config,
        dict,
        lm_model,
        voice::settings::settings_from_config(&user_config::Config::default()),
    )
}

/// [`new_engine_with_lm`] plus explicit voice settings.
pub fn new_engine_with_voice(
    engine_config: EngineConfig,
    dict: Dictionary,
    lm_model: Option<GramModel>,
    voice_settings: voice::VoiceSettings,
) -> IorEngine {
    let page_keys = crate::keysym::resolve(&engine_config);
    let mut session = session::new_session_with(engine_config, dict);
    session::set_lm(&mut session, lm_model);
    let default_user = user_config::Config::default();
    let voice_rt = voice::new_runtime(voice_settings);
    let mut engine = IorEngine {
        session,
        preedit_buf: CString::new("").expect("empty CString"),
        commit_buf: CString::new("").expect("empty CString"),
        commit_taken: false,
        candidates_buf: Vec::new(),
        page_keys,
        voice: voice_rt,
        paths: RuntimePaths {
            config_candidates: Vec::new(),
            data_dirs: Vec::new(),
            userdb_path: None,
            lexicon_path: None,
        },
        host: host_state::new_host_state(),
        cui: cui_bridge::new_cui_state(),
        model_config_bufs: config_store::model_config_bufs(&default_user),
        user_config: default_user,
        lexicon_tracker: LexiconTracker::default(),
        lexicon_annotator: None,
        voice_dict_arc: None,
        lexicon_list_buf: CString::new("").expect("empty CString"),
        lexicon_tags_buf: CString::new("").expect("empty CString"),
        lexicon_stats_buf: CString::new("").expect("empty CString"),
        lexicon_annotate_buf: CString::new("").expect("empty CString"),
        lexicon_path_buf: CString::new("").expect("empty CString"),
        lexicon_error_buf: CString::new("").expect("empty CString"),
    };
    refresh(&mut engine);
    engine
}

/// Feeds one mapped character to the session and refreshes display buffers.
pub fn process_key(engine: &mut IorEngine, ch: char) -> i32 {
    lexicon_store::sync_engine_lexicon(engine, false);
    if engine.session.ascii_mode && !engine.session.full_width && ch.is_ascii_alphabetic() {
        return 0;
    }
    let result = session::process_key(&mut engine.session, ch);
    apply_result(engine, result)
}

/// Runs the core Shift transition and refreshes buffers.
pub fn process_shift(engine: &mut IorEngine) -> i32 {
    let result = session::process_shift(&mut engine.session);
    apply_result(engine, result)
}

/// Clears the editing buffer (and page) and refreshes display buffers.
pub fn reset(engine: &mut IorEngine) {
    session::reset(&mut engine.session);
    refresh(engine);
}

/// Advances one candidate page (wrapping).
pub fn page_next(engine: &mut IorEngine) -> bool {
    let changed = session::next_page(&mut engine.session);
    refresh(engine);
    changed
}

/// Goes back one candidate page (wrapping).
pub fn page_prev(engine: &mut IorEngine) -> bool {
    let changed = session::prev_page(&mut engine.session);
    refresh(engine);
    changed
}

/// -1/1/0: whether `keysym` is a configured prev/next page key.
pub fn page_key_direction(engine: &IorEngine, keysym: u32) -> i32 {
    crate::keysym::direction(&engine.page_keys, keysym)
}

/// Packed `(current_page + 1) << 16 | page_count` (0 when no candidates).
pub fn page_info(engine: &IorEngine) -> u32 {
    let count = session::page_count(&engine.session);
    if count == 0 {
        0
    } else {
        ((engine.session.page as u32 + 1) << 16) | count as u32
    }
}

/// Commits the candidate at `page_local_index` of the current page.
pub fn select_page_local(engine: &mut IorEngine, page_local_index: u32) -> bool {
    let size = engine.session.config.page_size.max(1);
    if page_local_index as usize >= size {
        return false;
    }
    let flat_index = engine.session.page * size + page_local_index as usize;
    let result = session::select_flat(&mut engine.session, flat_index);
    apply_result(engine, result) == 2
}

/// Removes the learned entry behind the candidate at `page_local_index`.
pub fn delete_page_local(engine: &mut IorEngine, page_local_index: u32) -> i32 {
    let size = engine.session.config.page_size.max(1);
    if page_local_index as usize >= size {
        return 2;
    }
    let flat_index = engine.session.page * size + page_local_index as usize;
    match session::delete_flat(&mut engine.session, flat_index) {
        session::DeleteOutcome::Deleted => {
            refresh(engine);
            0
        }
        session::DeleteOutcome::NotUserWord => 1,
        session::DeleteOutcome::OutOfRange => 2,
    }
}

/// Promotes the candidate at `page_local_index` of the current page to rank #1.
pub fn promote_page_local(engine: &mut IorEngine, page_local_index: u32) -> ReorderOutcome {
    let size = engine.session.config.page_size.max(1);
    if page_local_index as usize >= size {
        return ReorderOutcome::OutOfRange;
    }
    let flat_index = engine.session.page * size + page_local_index as usize;
    let outcome = session::promote_flat(&mut engine.session, flat_index);
    if matches!(outcome, ReorderOutcome::Moved { .. }) {
        refresh(engine);
    }
    outcome
}

/// Moves the candidate at `page_local_index` by one slot (`delta < 0`: earlier,
/// `delta > 0`: later) within its key group.
pub fn move_page_local(
    engine: &mut IorEngine,
    page_local_index: u32,
    delta: i32,
) -> ReorderOutcome {
    let size = engine.session.config.page_size.max(1);
    if page_local_index as usize >= size {
        return ReorderOutcome::OutOfRange;
    }
    let flat_index = engine.session.page * size + page_local_index as usize;
    let outcome = session::move_flat(&mut engine.session, flat_index, delta);
    if matches!(outcome, ReorderOutcome::Moved { .. }) {
        refresh(engine);
    }
    outcome
}

/// Whether the session is in English (ASCII) mode.
pub fn ascii_mode(engine: &IorEngine) -> bool {
    engine.session.ascii_mode
}

/// Forces Chinese/English mode via the core Shift transition.
pub fn set_ascii_mode(engine: &mut IorEngine, enable: bool) -> bool {
    if enable != engine.session.ascii_mode {
        process_shift(engine);
    }
    engine.session.ascii_mode
}

/// Writes the learned dictionary to `path` as a deterministic snapshot.
pub fn save_userdb(engine: &IorEngine, path: &Path) -> i32 {
    let bytes = user_dict::to_snapshot(&engine.session.user_dict);
    match fs::write(path, bytes) {
        Ok(()) => 0,
        Err(_) => 2,
    }
}

/// Reads a userdb file and merges it into the live dictionary.
pub fn load_userdb(engine: &mut IorEngine, path: &Path) -> i32 {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return 1,
        Err(_) => return 2,
    };
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(_) => return 3,
    };
    let loaded = match parse_userdb(text) {
        Some(loaded) => loaded,
        None => return 3,
    };
    user_dict::absorb(&mut engine.session.user_dict, &loaded);
    refresh(engine);
    0
}

/// Ages learned frequencies by whole halvings of `half_life_secs`.
pub fn decay_userdb(engine: &mut IorEngine, elapsed_secs: u32, half_life_secs: u32) -> i32 {
    user_dict::decay(
        &mut engine.session.user_dict,
        u64::from(elapsed_secs),
        u64::from(half_life_secs),
    );
    refresh(engine);
    0
}

fn parse_userdb(text: &str) -> Option<UserDict> {
    let has_header = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| line.starts_with("# ior userdb"));
    let has_log_records = text.lines().any(|line| line.starts_with("L\t"));
    if has_header {
        user_dict::from_snapshot(text.as_bytes()).ok()
    } else if has_log_records {
        user_dict::replay(text).ok()
    } else {
        user_dict::from_snapshot(text.as_bytes()).ok()
    }
}

fn apply_result(engine: &mut IorEngine, result: ProcessResult) -> i32 {
    refresh(engine);
    match result {
        ProcessResult::Forwarded => 0,
        ProcessResult::Editing => 1,
        ProcessResult::Committed(text) => {
            engine.commit_buf = to_cstring(&text);
            engine.commit_taken = false;
            2
        }
    }
}

/// Recomputes preedit and current-page candidate buffers from session state.
pub fn refresh(engine: &mut IorEngine) {
    engine.preedit_buf = to_cstring(&session::preedit(&engine.session));
    engine.candidates_buf = session::current_page(&engine.session)
        .iter()
        .map(|cand| to_cstring(&cand.text))
        .collect();
}

/// Hands out pending commit text once.
pub fn take_commit(engine: &mut IorEngine) -> bool {
    let pending = !engine.commit_taken && !engine.commit_buf.as_bytes().is_empty();
    engine.commit_taken = true;
    pending
}

/// NUL-terminates a Rust string for C without ever panicking.
pub(crate) fn to_cstring(s: &str) -> CString {
    CString::new(s).unwrap_or_else(|_| {
        let cleaned: String = s.chars().filter(|c| *c != '\0').collect();
        CString::new(cleaned).expect("NUL bytes already removed")
    })
}

#[cfg(test)]
#[path = "engine_state_tests.rs"]
mod tests;
