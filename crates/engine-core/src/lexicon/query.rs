//! Inspection, search, diff, runtime lookup, and index building for [`Lexicon`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

static LEXICON_REV: AtomicU64 = AtomicU64::new(1);

use super::{normalize_pinyin_key, Lexicon, LexiconDiff, LexiconEntry, LexiconStats};

/// Total number of entries (enabled + disabled).
pub fn len(lex: &Lexicon) -> usize {
    lex.entries.len()
}

/// True when the lexicon contains no entries.
pub fn is_empty(lex: &Lexicon) -> bool {
    lex.entries.is_empty()
}

/// Fetches one entry by exact canonical `term`.
pub fn get<'a>(lex: &'a Lexicon, term: &str) -> Option<&'a LexiconEntry> {
    lex.entries.get(term.trim())
}

/// Lists all user-supplemented entries in deterministic `term`-ascending order.
pub fn list_all(lex: &Lexicon) -> Vec<&LexiconEntry> {
    lex.entries.values().collect()
}

/// Lists all distinct tags across the lexicon in ascending order.
pub fn list_tags(lex: &Lexicon) -> Vec<String> {
    let mut tags = BTreeSet::new();
    for entry in lex.entries.values() {
        for tag in &entry.tags {
            tags.insert(tag.clone());
        }
    }
    tags.into_iter().collect()
}

/// Filters entries containing `tag` (case-insensitive exact match).
pub fn filter_by_tag<'a>(lex: &'a Lexicon, tag: &str) -> Vec<&'a LexiconEntry> {
    let needle = tag.trim().to_lowercase();
    if needle.is_empty() {
        return list_all(lex);
    }
    lex.entries
        .values()
        .filter(|entry| entry.tags.iter().any(|t| t.to_lowercase() == needle))
        .collect()
}

/// Searches supplemented entries by case-insensitive substring across `term`,
/// `pinyins` (both with and without `'`), `aliases`, `tags`, and `description`.
pub fn search<'a>(lex: &'a Lexicon, query: &str) -> Vec<&'a LexiconEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return list_all(lex);
    }
    let flat_needle = needle.replace(['\'', ' '], "");
    lex.entries
        .values()
        .filter(|e| matches_query(e, &needle, &flat_needle))
        .collect()
}

/// Computes summary statistics for UI headers and diagnostics.
pub fn stats(lex: &Lexicon) -> LexiconStats {
    let mut out = LexiconStats {
        total: lex.entries.len(),
        ..LexiconStats::default()
    };
    for entry in lex.entries.values() {
        if entry.enabled {
            out.enabled += 1;
            if entry.scope.pinyin {
                out.pinyin_active += 1;
            }
            if entry.scope.voice_asr {
                out.voice_asr_active += 1;
            }
            if entry.scope.voice_llm {
                out.voice_llm_active += 1;
            }
        }
        if entry.pinned {
            out.pinned += 1;
        }
    }
    out
}

/// Computes term-level additions, updates, and removals between two snapshots.
pub fn diff(before: &Lexicon, after: &Lexicon) -> LexiconDiff {
    let mut out = LexiconDiff::default();
    for (term, entry) in &after.entries {
        match before.entries.get(term) {
            None => out.added.push(term.clone()),
            Some(prev) if prev != entry => out.updated.push(term.clone()),
            Some(_) => {}
        }
    }
    for term in before.entries.keys() {
        if !after.entries.contains_key(term) {
            out.removed.push(term.clone());
        }
    }
    out
}

/// Looks up active pinyin candidates `(term, priority, pinned)` for `key`
/// (normalized before lookup), sorted `(pinned desc, priority desc, term asc)`.
pub fn lookup_pinyin(lex: &Lexicon, key: &str) -> Vec<(String, u32, bool)> {
    let Ok(canonical) = normalize_pinyin_key(key) else {
        return Vec::new();
    };
    let Some(terms) = lex.pinyin_index.get(&canonical) else {
        return Vec::new();
    };
    terms
        .iter()
        .filter_map(|term| {
            let entry = lex.entries.get(term)?;
            Some((entry.term.clone(), entry.priority, entry.pinned))
        })
        .collect()
}

/// Simplified-pinyin (简拼) lookup: up to `limit` active canonical pinyin keys
/// whose initials string starts with `prefix`.
pub fn lookup_initials<'a>(lex: &'a Lexicon, prefix: &str, limit: usize) -> Vec<&'a str> {
    if prefix.is_empty() || limit == 0 {
        return Vec::new();
    }
    let end = format!("{prefix}\u{10FFFF}");
    let mut keys: Vec<&str> = lex
        .initials_index
        .range(prefix.to_string()..end)
        .flat_map(|(_, keys)| keys.iter().map(String::as_str))
        .collect();
    keys.sort_unstable();
    keys.truncate(limit);
    keys
}

/// Prefix fallback for unfinished pinyin or ASCII trigger input: up to `limit`
/// `(pinyin_key, term, priority, pinned)` records whose separator-free key
/// starts with `prefix`.
pub fn lookup_prefix(
    lex: &Lexicon,
    prefix: &str,
    limit: usize,
) -> Vec<(String, String, u32, bool)> {
    let needle = prefix.trim().to_ascii_lowercase();
    if needle.is_empty() || limit == 0 || needle.contains('\'') {
        return Vec::new();
    }
    let start = lex
        .prefix_keys
        .partition_point(|key| flat_key(key).as_str() < needle.as_str());
    let mut hits: Vec<(String, String, u32, bool)> = Vec::new();
    for key in &lex.prefix_keys[start..] {
        if !flat_key(key).starts_with(&needle) {
            break;
        }
        if let Some(terms) = lex.pinyin_index.get(key) {
            for term in terms {
                if let Some(entry) = lex.entries.get(term) {
                    hits.push((
                        key.clone(),
                        entry.term.clone(),
                        entry.priority,
                        entry.pinned,
                    ));
                }
            }
        }
    }
    hits.sort_by(|a, b| {
        b.3.cmp(&a.3)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.len().cmp(&b.0.len()))
            .then_with(|| a.1.cmp(&b.1))
    });
    hits.truncate(limit);
    hits
}

/// Active entries for voice ASR hotwords / deterministic correction, sorted by
/// `(pinned desc, priority desc, term asc)`.
pub fn voice_asr_entries(lex: &Lexicon) -> Vec<&LexiconEntry> {
    let mut out: Vec<&LexiconEntry> = lex
        .entries
        .values()
        .filter(|e| e.enabled && e.scope.voice_asr)
        .collect();
    out.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.term.cmp(&b.term))
    });
    out
}

/// Active entries for voice LLM polish Lexicon-RAG, sorted by
/// `(always_llm desc, pinned desc, priority desc, term asc)`.
pub fn voice_llm_entries(lex: &Lexicon) -> Vec<&LexiconEntry> {
    let mut out: Vec<&LexiconEntry> = lex
        .entries
        .values()
        .filter(|e| e.enabled && e.scope.voice_llm)
        .collect();
    out.sort_by(|a, b| {
        b.always_llm
            .cmp(&a.always_llm)
            .then_with(|| b.pinned.cmp(&a.pinned))
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.term.cmp(&b.term))
    });
    out
}

/// Deterministically rebuilds all lookup indexes from `lex.entries`.
pub(crate) fn rebuild_indexes(lex: &mut Lexicon) {
    let mut pinyin_index: HashMap<String, Vec<String>> = HashMap::new();
    for entry in lex.entries.values() {
        if !entry.enabled || !entry.scope.pinyin {
            continue;
        }
        for key in &entry.pinyins {
            pinyin_index
                .entry(key.clone())
                .or_default()
                .push(entry.term.clone());
        }
    }
    for terms in pinyin_index.values_mut() {
        terms.sort_by(|a, b| {
            let ea = &lex.entries[a];
            let eb = &lex.entries[b];
            eb.pinned
                .cmp(&ea.pinned)
                .then_with(|| eb.priority.cmp(&ea.priority))
                .then_with(|| a.cmp(b))
        });
    }
    let mut initials_index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for key in pinyin_index.keys() {
        let init: String = key
            .split('\'')
            .filter_map(|syl| syl.chars().next())
            .collect();
        initials_index.entry(init).or_default().push(key.clone());
    }
    for keys in initials_index.values_mut() {
        keys.sort();
        keys.dedup();
    }
    let mut prefix_keys: Vec<String> = pinyin_index.keys().cloned().collect();
    prefix_keys.sort_by(|a, b| flat_key(a).cmp(&flat_key(b)).then_with(|| a.cmp(b)));

    lex.pinyin_index = pinyin_index;
    lex.initials_index = initials_index;
    lex.prefix_keys = prefix_keys;
    lex.revision = LEXICON_REV.fetch_add(1, Ordering::Relaxed);
}

fn flat_key(key: &str) -> String {
    key.replace('\'', "")
}

fn matches_query(entry: &LexiconEntry, needle: &str, flat_needle: &str) -> bool {
    if entry.term.to_lowercase().contains(needle)
        || entry.description.to_lowercase().contains(needle)
    {
        return true;
    }
    if entry.pinyins.iter().any(|p| {
        p.contains(needle) || (!flat_needle.is_empty() && flat_key(p).contains(flat_needle))
    }) {
        return true;
    }
    if entry
        .aliases
        .iter()
        .any(|a| a.to_lowercase().contains(needle))
    {
        return true;
    }
    entry.tags.iter().any(|t| t.to_lowercase().contains(needle))
}
