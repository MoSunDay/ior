//! Voice correction feedback loop helpers (`05-4`): register a user-confirmed
//! `(term, misheard_alias, optional description/tags)` mapping into [`Lexicon`].
//!
//! Strictly privacy-preserving: only explicit term/alias lexicon entries are
//! recorded; no raw transcripts or audio are ever stored.

use super::{
    collapse_inline, default_scope, normalize_pinyin_key, query, upsert, Lexicon, LexiconEntry,
    DEFAULT_PRIORITY,
};

/// Result of [`register_misheard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MisheardOutcome {
    /// Created a new personal lexicon entry carrying the misheard alias.
    CreatedEntry,
    /// Updated an existing entry (added alias, enabled voice scopes, or refined metadata).
    UpdatedEntry,
    /// Entry already had the alias, voice scopes, and metadata intact (idempotent).
    Unchanged,
}

/// Registers a voice misrecognition mapping `misheard -> term` in `lex`.
///
/// - When `term` already exists: appends `misheard` to `aliases` (deduped),
///   ensures `enabled`, `scope.voice_asr`, and `scope.voice_llm` are active,
///   optionally fills missing `pinyins` from `default_pinyins`, sets
///   `description` if non-empty, and merges any `tags`.
/// - When `term` does not exist: creates a new entry with `default_pinyins`,
///   `aliases = [misheard]`, `tags`, `description`, `default_scope()`, and
///   `enabled = true`.
pub fn register_misheard(
    lex: &mut Lexicon,
    term: &str,
    misheard: &str,
    default_pinyins: Vec<String>,
    description: &str,
    tags: &[String],
) -> Result<MisheardOutcome, String> {
    let clean_term = term.trim();
    if clean_term.is_empty() {
        return Err("target term must not be empty".to_string());
    }
    if clean_term.chars().any(char::is_control) {
        return Err(format!(
            "lexicon term `{clean_term}` contains control characters"
        ));
    }
    let clean_misheard = collapse_inline(misheard);
    if clean_misheard.is_empty() {
        return Err("misheard phrase must not be empty".to_string());
    }
    if clean_misheard == clean_term {
        return Err("misheard phrase must differ from target term".to_string());
    }
    let clean_desc = collapse_inline(description);
    let clean_tags: Vec<String> = tags
        .iter()
        .map(|t| collapse_inline(t))
        .filter(|t| !t.is_empty())
        .collect();

    if let Some(existing) = lex.entries.get_mut(clean_term) {
        let mut changed = false;
        if !existing.enabled {
            existing.enabled = true;
            changed = true;
        }
        if !existing.scope.voice_asr {
            existing.scope.voice_asr = true;
            changed = true;
        }
        if !existing.scope.voice_llm {
            existing.scope.voice_llm = true;
            changed = true;
        }
        if !existing.aliases.iter().any(|a| a == &clean_misheard) {
            existing.aliases.push(clean_misheard);
            existing.aliases.sort();
            changed = true;
        }
        if !clean_desc.is_empty() && existing.description != clean_desc {
            existing.description = clean_desc;
            changed = true;
        }
        for tag in clean_tags {
            if !existing.tags.iter().any(|t| t == &tag) {
                existing.tags.push(tag);
                existing.tags.sort();
                changed = true;
            }
        }
        if existing.pinyins.is_empty() && !default_pinyins.is_empty() {
            for raw in default_pinyins {
                if raw.trim().is_empty() {
                    continue;
                }
                let canon = normalize_pinyin_key(&raw)?;
                if !existing.pinyins.iter().any(|p| p == &canon) {
                    existing.pinyins.push(canon);
                    existing.pinyins.sort();
                    changed = true;
                }
            }
        }
        if changed {
            query::rebuild_indexes(lex);
            Ok(MisheardOutcome::UpdatedEntry)
        } else {
            Ok(MisheardOutcome::Unchanged)
        }
    } else {
        let entry = LexiconEntry {
            term: clean_term.to_string(),
            pinyins: default_pinyins,
            aliases: vec![clean_misheard],
            tags: clean_tags,
            description: clean_desc,
            priority: DEFAULT_PRIORITY,
            pinned: false,
            always_llm: false,
            scope: default_scope(),
            enabled: true,
        };
        upsert(lex, entry)?;
        Ok(MisheardOutcome::CreatedEntry)
    }
}
