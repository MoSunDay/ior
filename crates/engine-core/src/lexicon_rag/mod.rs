//! Ultra-fast local Lexicon-RAG retriever for LLM voice polishing (`05-1`).
//!
//! Pure Rust, zero third-party dependencies. Given a voice transcript and a
//! pre-compiled [`LexiconRagIndex`] over the user's personal lexicon
//! (`enabled && scope.voice_llm`), retrieves the most relevant Top-K entries
//! within strict `(max_entries, max_chars)` budgets using three paths:
//! - **Path A (Literal)**: exact term, explicit alias, or mixed/ASCII token hit.
//! - **Path B (Phonetic)**: fuzzy-normalized sliding-window syllable matching
//!   including edit distance `<= 1` for `3+`-syllable entries (catches ASR
//!   homophone & near-homophone mishearings via an inverted syllable prefilter,
//!   keeping 1,000-entry queries well under `2 ms`).
//! - **Path C (Always-Context)**: core entries explicitly marked `always_llm`
//!   (capped by `max_always_entries`, default `8`).
//!
//! When nothing matches and no `always_llm` entry exists, returns an empty Vec
//! so the LLM prompt incurs zero token bloat.

mod matchers;

use std::collections::{HashMap, HashSet};

use crate::annotator::PinyinAnnotator;
use crate::config::FuzzyConfig;
use crate::lexicon::{self, Lexicon, LexiconEntry};
use crate::voice_correct::default_voice_fuzzy;

use matchers::{
    best_phonetic_match, collect_ascii_tokens, collect_entry_syllables, extract_ascii_tokens,
    extract_transcript_syllable_runs, literal_hit, merge_fuzzy,
};

/// Default maximum retrieved entries injected into one LLM polish request.
pub const DEFAULT_RAG_MAX_ENTRIES: usize = 24;

/// Default maximum rendered character footprint of the injected lexicon block.
pub const DEFAULT_RAG_MAX_CHARS: usize = 1_200;

/// Default maximum number of `always_llm` fallback entries injected per request.
pub const DEFAULT_RAG_MAX_ALWAYS: usize = 8;

/// Dual budget controlling prompt size and prefill latency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RagBudget {
    pub max_entries: usize,
    pub max_chars: usize,
    pub max_always_entries: usize,
}

impl Default for RagBudget {
    fn default() -> Self {
        RagBudget {
            max_entries: DEFAULT_RAG_MAX_ENTRIES,
            max_chars: DEFAULT_RAG_MAX_CHARS,
            max_always_entries: DEFAULT_RAG_MAX_ALWAYS,
        }
    }
}

/// Primary signal that caused an entry to be retrieved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetrievalReason {
    LiteralTerm,
    LiteralAlias,
    MixedToken,
    PhoneticExact,
    PhoneticNear,
    AlwaysContext,
}

/// One retrieved entry paired with its relevance score and match reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrievedEntry {
    pub entry: LexiconEntry,
    pub score: u32,
    pub reason: RetrievalReason,
}

#[derive(Debug, Clone)]
struct IndexedEntry {
    entry: LexiconEntry,
    term_lower: String,
    aliases_lower: Vec<String>,
    ascii_tokens: Vec<String>,
    fuzzy_syls: Vec<Vec<String>>,
    est_chars: usize,
}

/// Immutable pre-compiled retrieval index built from `voice_llm` lexicon rows.
#[derive(Debug, Clone)]
pub struct LexiconRagIndex {
    entries: Vec<IndexedEntry>,
    by_syllable: HashMap<String, Vec<usize>>,
    always_indices: Vec<usize>,
    fuzzy: FuzzyConfig,
}

/// Builds a [`LexiconRagIndex`] from `lex` using voice-optimized fuzzy rules
/// unioned with `user_fuzzy`.
pub fn build_rag_index(
    lex: &Lexicon,
    annotator: &PinyinAnnotator,
    user_fuzzy: FuzzyConfig,
) -> LexiconRagIndex {
    let entries: Vec<LexiconEntry> = lexicon::voice_llm_entries(lex)
        .into_iter()
        .cloned()
        .collect();
    build_rag_index_from_entries(&entries, annotator, user_fuzzy)
}

/// Builds a [`LexiconRagIndex`] from an explicit slice of [`LexiconEntry`] rows.
pub fn build_rag_index_from_entries(
    raw_entries: &[LexiconEntry],
    annotator: &PinyinAnnotator,
    user_fuzzy: FuzzyConfig,
) -> LexiconRagIndex {
    let fuzzy = merge_fuzzy(default_voice_fuzzy(), user_fuzzy);
    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut by_syllable: HashMap<String, Vec<usize>> = HashMap::new();
    let mut always_indices = Vec::new();

    for raw in raw_entries {
        if !raw.enabled || !raw.scope.voice_llm {
            continue;
        }
        let idx = entries.len();
        let term_lower = raw.term.to_ascii_lowercase();
        let aliases_lower: Vec<String> = raw
            .aliases
            .iter()
            .map(|a| a.trim().to_ascii_lowercase())
            .filter(|a| !a.is_empty())
            .collect();
        let ascii_tokens = collect_ascii_tokens(&raw.term, &raw.aliases);
        let fuzzy_syls = collect_entry_syllables(raw, annotator, &fuzzy);

        let mut unique_syls: HashSet<&str> = HashSet::new();
        for seq in &fuzzy_syls {
            for syl in seq {
                if unique_syls.insert(syl.as_str()) {
                    by_syllable.entry(syl.clone()).or_default().push(idx);
                }
            }
        }
        if raw.always_llm {
            always_indices.push(idx);
        }
        let est_chars = estimate_rendered_chars(raw);
        entries.push(IndexedEntry {
            entry: raw.clone(),
            term_lower,
            aliases_lower,
            ascii_tokens,
            fuzzy_syls,
            est_chars,
        });
    }

    LexiconRagIndex {
        entries,
        by_syllable,
        always_indices,
        fuzzy,
    }
}

/// Returns `true` when the index contains no `voice_llm`-eligible entries.
pub fn is_empty(index: &LexiconRagIndex) -> bool {
    index.entries.is_empty()
}

/// Retrieves the most relevant personal-lexicon entries for `transcript`
/// subject to `budget` (`max_entries`, `max_chars`, `max_always_entries`).
pub fn retrieve_relevant_entries(
    transcript: &str,
    index: &LexiconRagIndex,
    annotator: &PinyinAnnotator,
    budget: RagBudget,
) -> Vec<RetrievedEntry> {
    let trimmed = transcript.trim();
    if trimmed.is_empty()
        || index.entries.is_empty()
        || budget.max_entries == 0
        || budget.max_chars == 0
    {
        return Vec::new();
    }

    let lower = trimmed.to_ascii_lowercase();
    let transcript_tokens = extract_ascii_tokens(&lower);
    let t_runs = extract_transcript_syllable_runs(trimmed, annotator, &index.fuzzy);

    // Inverted-index prefilter: count unique transcript syllable hits per entry.
    let mut syl_hits = vec![0u16; index.entries.len()];
    let mut seen_t_syls: HashSet<&str> = HashSet::new();
    for run in &t_runs {
        for syl in run {
            if seen_t_syls.insert(syl.as_str()) {
                if let Some(postings) = index.by_syllable.get(syl.as_str()) {
                    for &idx in postings {
                        syl_hits[idx] = syl_hits[idx].saturating_add(1);
                    }
                }
            }
        }
    }

    let mut scored: Vec<(usize, u32, RetrievalReason)> = Vec::new();
    for (idx, item) in index.entries.iter().enumerate() {
        let mut best: Option<(u32, RetrievalReason)> = None;

        // Path A: literal term, explicit alias, or mixed/ASCII token match.
        if literal_hit(&lower, &item.term_lower) {
            best = Some((1_000, RetrievalReason::LiteralTerm));
        } else if item.aliases_lower.iter().any(|a| literal_hit(&lower, a)) {
            best = Some((900, RetrievalReason::LiteralAlias));
        } else if !item.ascii_tokens.is_empty()
            && item
                .ascii_tokens
                .iter()
                .any(|tok| transcript_tokens.contains(tok.as_str()))
        {
            best = Some((550, RetrievalReason::MixedToken));
        }

        // Path B: phonetic sliding-window match (exact fuzzy or edit distance <= 1).
        if best.is_none() && syl_hits[idx] > 0 {
            if let Some((score, reason)) =
                best_phonetic_match(&item.fuzzy_syls, &t_runs, syl_hits[idx])
            {
                best = Some((score, reason));
            }
        }

        if let Some((base, reason)) = best {
            let bonus = (item.entry.priority.min(500) / 10)
                + if item.entry.pinned { 40 } else { 0 }
                + if item.entry.always_llm { 20 } else { 0 };
            scored.push((idx, base + bonus, reason));
        }
    }

    // Path C: add `always_llm` entries not already matched by A/B.
    if budget.max_always_entries > 0 {
        let already: HashSet<usize> = scored.iter().map(|(i, _, _)| *i).collect();
        let mut always_cands: Vec<usize> = index
            .always_indices
            .iter()
            .copied()
            .filter(|i| !already.contains(i))
            .collect();
        always_cands.sort_by(|&a, &b| {
            let ea = &index.entries[a].entry;
            let eb = &index.entries[b].entry;
            eb.pinned
                .cmp(&ea.pinned)
                .then_with(|| eb.priority.cmp(&ea.priority))
                .then_with(|| ea.term.cmp(&eb.term))
        });
        for idx in always_cands.into_iter().take(budget.max_always_entries) {
            let e = &index.entries[idx].entry;
            let score = 100 + (e.priority.min(500) / 10) + if e.pinned { 20 } else { 0 };
            scored.push((idx, score, RetrievalReason::AlwaysContext));
        }
    }

    scored.sort_by(|a, b| {
        let ea = &index.entries[a.0].entry;
        let eb = &index.entries[b.0].entry;
        b.1.cmp(&a.1)
            .then_with(|| eb.pinned.cmp(&ea.pinned))
            .then_with(|| eb.priority.cmp(&ea.priority))
            .then_with(|| ea.term.cmp(&eb.term))
    });

    let mut out = Vec::with_capacity(scored.len().min(budget.max_entries));
    let mut used_chars = 0usize;
    for (idx, score, reason) in scored {
        if out.len() >= budget.max_entries {
            break;
        }
        let item = &index.entries[idx];
        if used_chars + item.est_chars > budget.max_chars {
            continue;
        }
        used_chars += item.est_chars;
        out.push(RetrievedEntry {
            entry: item.entry.clone(),
            score,
            reason,
        });
    }
    out
}

/// Estimates the rendered character footprint of one lexicon line in the prompt.
pub fn estimate_rendered_chars(entry: &LexiconEntry) -> usize {
    let mut chars = 4 + entry.term.chars().count();
    if !entry.aliases.is_empty() {
        chars += 6 + entry
            .aliases
            .iter()
            .map(|a| a.chars().count() + 1)
            .sum::<usize>();
    }
    if !entry.description.is_empty() {
        chars += 4 + entry.description.chars().count();
    }
    chars
}
