//! Decoder-facing helpers over [`Lexicon`]: fuzzy variant lookup, ASCII/mixed
//! direct trigger matching, and 简拼 candidate extraction.

use std::collections::HashSet;

use crate::config::FuzzyConfig;
use crate::decoder::Candidate;
use crate::spelling;

use super::{is_empty, lookup_initials, lookup_pinyin, lookup_prefix, Lexicon};

const VARIANT_CAP: usize = 64;
const INITIALS_KEY_LIMIT: usize = 32;

/// Probes every fuzzy spelling variant of `key` in `lex` and merges hits by
/// keeping `(pinned OR, max priority)`, sorted `(pinned desc, priority desc, term asc)`.
pub fn lookup_variants(lex: &Lexicon, fuzzy: &FuzzyConfig, key: &str) -> Vec<(String, u32, bool)> {
    if is_empty(lex) {
        return Vec::new();
    }
    let mut merged: Vec<(String, u32, bool)> = Vec::new();
    for variant in spelling::key_variants(fuzzy, key, VARIANT_CAP) {
        for (term, prio, pinned) in lookup_pinyin(lex, &variant) {
            match merged.iter_mut().find(|(t, _, _)| *t == term) {
                Some((_, best_p, best_pin)) => {
                    *best_p = (*best_p).max(prio);
                    *best_pin = *best_pin || pinned;
                }
                None => merged.push((term, prio, pinned)),
            }
        }
    }
    merged.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    merged
}

/// Appends exact or separator-free flat matches (e.g. `opencoder`, `qwenasr` ->
/// `qwen'asr`) from `lex` into `out`.
pub fn push_direct_triggers(
    lex: &Lexicon,
    raw: &str,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
    limit: usize,
) {
    if is_empty(lex) || raw.is_empty() || out.len() >= limit {
        return;
    }
    let lowered = raw.to_ascii_lowercase();
    for (term, _prio, _pinned) in lookup_pinyin(lex, &lowered) {
        if out.len() < limit && seen.insert(term.clone()) {
            out.push(Candidate {
                text: term,
                pinyin: lowered.clone(),
            });
        }
    }
    let flat = lowered.replace('\'', "");
    if !flat.is_empty() && !lowered.contains('\'') {
        for (key, term, _prio, _pinned) in lookup_prefix(lex, &flat, limit) {
            if key.replace('\'', "") == flat && out.len() < limit && seen.insert(term.clone()) {
                out.push(Candidate {
                    text: term,
                    pinyin: key,
                });
            }
        }
    }
}

/// Appends 简拼 (initials) matches from `lex` into `out`, pinned & priority first.
pub fn push_initials_candidates(
    lex: &Lexicon,
    prefix: &str,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
    limit: usize,
) {
    if is_empty(lex) || out.len() >= limit {
        return;
    }
    let mut picks: Vec<(bool, u32, String, String)> = Vec::new();
    for key in lookup_initials(lex, prefix, INITIALS_KEY_LIMIT) {
        for (term, prio, pinned) in lookup_pinyin(lex, key) {
            picks.push((pinned, prio, term, key.to_string()));
        }
    }
    picks.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    for (_pinned, _prio, term, key) in picks {
        if out.len() < limit && seen.insert(term.clone()) {
            out.push(Candidate {
                text: term,
                pinyin: key,
            });
        }
    }
}

/// Direct + prefix personal-lexicon candidates for raw typed letters (used in
/// double-pinyin mode so ASCII triggers like `opencoder` stay reachable).
pub fn direct_candidates(lex: &Lexicon, raw: &str, limit: usize) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    push_direct_triggers(lex, raw, &mut out, &mut seen, limit);
    if out.is_empty() && !raw.is_empty() {
        for (key, term, _prio, _pinned) in lookup_prefix(lex, raw, limit) {
            if out.len() < limit && seen.insert(term.clone()) {
                out.push(Candidate {
                    text: term,
                    pinyin: key,
                });
            }
        }
    }
    out
}
