//! Personal lexicon: structured, non-decaying user vocabulary shared across
//! pinyin decoding and voice (ASR hotwords / phonetic correction / LLM polish).
//!
//! Unlike [`crate::user_dict`] (passive frequency learning with 30-day decay),
//! [`Lexicon`] holds explicit user-curated entries that are:
//! - **Inspectable**: deterministic listing, tag filtering, search, stats & diff;
//! - **Editable**: in-place updates including term renaming (`update_entry`),
//!   enable/disable toggles, priority/pinning, and alias management;
//! - **Live-reload friendly**: pure data + derived lookup indexes rebuilt
//!   deterministically on every mutation.
//!
//! `engine-core` stays I/O-free: text serialization lives in
//! [`crate::lexicon_store`]; atomic persistence and live reload belong to the
//! host (`ior-ffi`).

mod decode;
mod feedback;
mod merge;
mod query;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};

pub use decode::{
    direct_candidates, lookup_variants, push_direct_triggers, push_initials_candidates,
};
pub use feedback::{register_misheard, MisheardOutcome};
pub use merge::{
    merge_three_way, merge_two_way, ConflictKind, MergeConflict, MergePolicy, MergeResult,
};
pub use query::{
    diff, filter_by_tag, get, is_empty, len, list_all, list_tags, lookup_initials, lookup_pinyin,
    lookup_prefix, search, stats, voice_asr_entries, voice_llm_entries,
};

/// Default priority assigned to newly added personal lexicon entries.
pub const DEFAULT_PRIORITY: u32 = 100;

/// Channels where a [`LexiconEntry`] is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexiconScope {
    /// Active in pinyin / double-pinyin / jianpin / beam-search decoding.
    pub pinyin: bool,
    /// Active in voice ASR hotwords and deterministic phonetic/alias correction.
    pub voice_asr: bool,
    /// Active in voice LLM polish Lexicon-RAG context injection.
    pub voice_llm: bool,
}

impl Default for LexiconScope {
    fn default() -> Self {
        default_scope()
    }
}

/// Default scope: active across pinyin, voice ASR, and voice LLM polish.
pub const fn default_scope() -> LexiconScope {
    LexiconScope {
        pinyin: true,
        voice_asr: true,
        voice_llm: true,
    }
}

/// One user-supplemented vocabulary entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexiconEntry {
    /// Canonical surface form (Chinese, English, or mixed, e.g. `"Opencoder"`).
    pub term: String,
    /// Canonical lowercase trigger keys (`'`-separated pinyin syllables or
    /// ASCII keys, e.g. `["xian'meng'wen'dao"]`, `["opencoder", "ou'peng'kou'de"]`).
    pub pinyins: Vec<String>,
    /// Spoken aliases or common ASR misrecognitions (e.g. `["先蒙问道"]`).
    pub aliases: Vec<String>,
    /// User-defined category tags (e.g. `["AI", "项目"]`).
    pub tags: Vec<String>,
    /// Optional short context/meaning note for LLM semantic understanding.
    pub description: String,
    /// Relative ranking priority (higher ranks earlier; never decays).
    pub priority: u32,
    /// Pin above normal dictionary and userdb candidates for matching keys.
    pub pinned: bool,
    /// Always include in LLM polish context (within budget) even without hit.
    pub always_llm: bool,
    /// Target pipelines where this entry applies.
    pub scope: LexiconScope,
    /// Master toggle; disabled entries stay inspectable & editable on disk.
    pub enabled: bool,
}

/// Summary counts for inspecting a [`Lexicon`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LexiconStats {
    pub total: usize,
    pub enabled: usize,
    pub pinyin_active: usize,
    pub voice_asr_active: usize,
    pub voice_llm_active: usize,
    pub pinned: usize,
}

/// Term-level diff between two [`Lexicon`] snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LexiconDiff {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
}

/// Indexed personal lexicon keyed deterministically by canonical `term`.
#[derive(Debug, Default, Clone)]
pub struct Lexicon {
    pub(crate) entries: BTreeMap<String, LexiconEntry>,
    pub(crate) pinyin_index: HashMap<String, Vec<String>>,
    pub(crate) initials_index: BTreeMap<String, Vec<String>>,
    pub(crate) prefix_keys: Vec<String>,
    pub(crate) revision: u64,
}

impl PartialEq for Lexicon {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Eq for Lexicon {}

/// Creates an empty personal lexicon.
pub fn new() -> Lexicon {
    Lexicon::default()
}

/// Builds a new [`LexiconEntry`] with sensible defaults (all scopes active,
/// enabled, priority [`DEFAULT_PRIORITY`]).
pub fn new_entry(term: &str, pinyins: Vec<String>) -> LexiconEntry {
    LexiconEntry {
        term: term.to_string(),
        pinyins,
        aliases: Vec::new(),
        tags: Vec::new(),
        description: String::new(),
        priority: DEFAULT_PRIORITY,
        pinned: false,
        always_llm: false,
        scope: default_scope(),
        enabled: true,
    }
}

/// Constructs a [`Lexicon`] from a batch of entries (later duplicate terms win).
pub fn from_entries(entries: Vec<LexiconEntry>) -> Result<Lexicon, String> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let clean = normalize_entry(entry)?;
        map.insert(clean.term.clone(), clean);
    }
    let mut lex = Lexicon {
        entries: map,
        pinyin_index: HashMap::new(),
        initials_index: BTreeMap::new(),
        prefix_keys: Vec::new(),
        revision: 0,
    };
    query::rebuild_indexes(&mut lex);
    Ok(lex)
}

/// Normalizes and validates one [`LexiconEntry`]. Rejects empty terms,
/// control characters in `term`, and invalid pinyin keys.
pub fn normalize_entry(entry: LexiconEntry) -> Result<LexiconEntry, String> {
    let term = entry.term.trim().to_string();
    if term.is_empty() {
        return Err("lexicon entry term must not be empty".to_string());
    }
    if term.chars().any(char::is_control) {
        return Err(format!("lexicon term `{term}` contains control characters"));
    }

    let mut pinyins_set = BTreeSet::new();
    for raw in entry.pinyins {
        if raw.trim().is_empty() {
            continue;
        }
        pinyins_set.insert(normalize_pinyin_key(&raw)?);
    }

    let mut aliases_set = BTreeSet::new();
    for raw in entry.aliases {
        let alias = collapse_inline(&raw);
        if !alias.is_empty() && alias != term {
            aliases_set.insert(alias);
        }
    }

    let mut tags_set = BTreeSet::new();
    for raw in entry.tags {
        let tag = collapse_inline(&raw);
        if !tag.is_empty() {
            tags_set.insert(tag);
        }
    }

    Ok(LexiconEntry {
        term,
        pinyins: pinyins_set.into_iter().collect(),
        aliases: aliases_set.into_iter().collect(),
        tags: tags_set.into_iter().collect(),
        description: collapse_inline(&entry.description),
        priority: entry.priority,
        pinned: entry.pinned,
        always_llm: entry.always_llm,
        scope: entry.scope,
        enabled: entry.enabled,
    })
}

/// Normalizes one pinyin/trigger key: lowercased, spaces/quotes collapsed to
/// `'`, ASCII `[a-z0-9']` only (allowing both Chinese pinyin and mixed keys
/// such as `qwen3`).
pub fn normalize_pinyin_key(raw: &str) -> Result<String, String> {
    let lowered = raw.trim().to_ascii_lowercase();
    let segs: Vec<&str> = lowered
        .split(['\'', ' '])
        .filter(|seg| !seg.is_empty())
        .collect();
    if segs.is_empty() {
        return Err("lexicon pinyin key must not be empty".to_string());
    }
    for seg in &segs {
        if !seg.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(format!("invalid lexicon pinyin key `{raw}`"));
        }
    }
    Ok(segs.join("'"))
}

/// Inserts a new entry or updates an existing entry with the same `term`.
/// Returns `Ok(true)` if inserted new, `Ok(false)` if an existing term was replaced.
pub fn upsert(lex: &mut Lexicon, entry: LexiconEntry) -> Result<bool, String> {
    let clean = normalize_entry(entry)?;
    let inserted = lex.entries.insert(clean.term.clone(), clean).is_none();
    query::rebuild_indexes(lex);
    Ok(inserted)
}

/// Edits an existing entry in place, including renaming `old_term` to
/// `new_entry.term` without leaving stale keys behind. Rejects missing
/// `old_term` or renaming onto another already-existing term.
pub fn update_entry(
    lex: &mut Lexicon,
    old_term: &str,
    new_entry: LexiconEntry,
) -> Result<(), String> {
    let old_key = old_term.trim();
    if !lex.entries.contains_key(old_key) {
        return Err(format!("lexicon entry `{old_key}` does not exist"));
    }
    let clean = normalize_entry(new_entry)?;
    if clean.term != old_key && lex.entries.contains_key(&clean.term) {
        return Err(format!(
            "cannot rename `{old_key}` to `{}`: target term already exists",
            clean.term
        ));
    }
    lex.entries.remove(old_key);
    lex.entries.insert(clean.term.clone(), clean);
    query::rebuild_indexes(lex);
    Ok(())
}

/// Removes the entry for `term`. Returns `true` when it existed.
pub fn remove(lex: &mut Lexicon, term: &str) -> bool {
    let removed = lex.entries.remove(term.trim()).is_some();
    if removed {
        query::rebuild_indexes(lex);
    }
    removed
}

/// Toggles whether `term` is enabled at runtime (disabled entries remain
/// viewable and editable). Returns `true` when `term` existed.
pub fn set_enabled(lex: &mut Lexicon, term: &str, enabled: bool) -> bool {
    let Some(entry) = lex.entries.get_mut(term.trim()) else {
        return false;
    };
    entry.enabled = enabled;
    query::rebuild_indexes(lex);
    true
}

/// Updates `priority` and `pinned` for `term`. Returns `true` when it existed.
pub fn set_priority(lex: &mut Lexicon, term: &str, priority: u32, pinned: bool) -> bool {
    let Some(entry) = lex.entries.get_mut(term.trim()) else {
        return false;
    };
    entry.priority = priority;
    entry.pinned = pinned;
    query::rebuild_indexes(lex);
    true
}

/// Appends one ASR misrecognition / alias to `term` (deduplicated).
/// Returns `Ok(true)` if newly added, `Ok(false)` if already present.
pub fn add_alias(lex: &mut Lexicon, term: &str, alias: &str) -> Result<bool, String> {
    let key = term.trim();
    let clean_alias = collapse_inline(alias);
    if clean_alias.is_empty() {
        return Err("alias must not be empty".to_string());
    }
    let Some(entry) = lex.entries.get_mut(key) else {
        return Err(format!("lexicon entry `{key}` does not exist"));
    };
    if clean_alias == entry.term || entry.aliases.iter().any(|a| a == &clean_alias) {
        return Ok(false);
    }
    entry.aliases.push(clean_alias);
    entry.aliases.sort();
    Ok(true)
}

/// Removes one alias from `term`. Returns `true` when removed.
pub fn remove_alias(lex: &mut Lexicon, term: &str, alias: &str) -> bool {
    let Some(entry) = lex.entries.get_mut(term.trim()) else {
        return false;
    };
    let target = collapse_inline(alias);
    let before = entry.aliases.len();
    entry.aliases.retain(|a| a != &target);
    entry.aliases.len() != before
}

/// Merges `incoming` into `base`. When `overwrite` is `true`, incoming entries
/// replace existing ones; when `false`, existing terms are kept untouched.
pub fn merge(base: &mut Lexicon, incoming: &Lexicon, overwrite: bool) {
    for (term, entry) in &incoming.entries {
        if overwrite || !base.entries.contains_key(term) {
            base.entries.insert(term.clone(), entry.clone());
        }
    }
    query::rebuild_indexes(base);
}

pub(super) fn collapse_inline(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}
