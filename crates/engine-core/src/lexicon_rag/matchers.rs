//! Phonetic edit-distance, syllable run extraction, and literal/ASCII token
//! matchers backing [`super::retrieve_relevant_entries`].

use std::collections::HashSet;

use crate::annotator::{self, PinyinAnnotator};
use crate::config::{normalize_syllable, FuzzyConfig};
use crate::lexicon::LexiconEntry;
use crate::syllable;

use super::RetrievalReason;

pub(crate) fn best_phonetic_match(
    entry_seqs: &[Vec<String>],
    t_runs: &[Vec<String>],
    shared_syls: u16,
) -> Option<(u32, RetrievalReason)> {
    let mut best: Option<(u32, RetrievalReason)> = None;
    for seq in entry_seqs {
        let m = seq.len();
        if m < 2 {
            continue;
        }
        let max_dist = if m >= 3 { 1 } else { 0 };
        if usize::from(shared_syls) + max_dist < m {
            continue;
        }
        for run in t_runs {
            if let Some(dist) = min_window_edit_distance(seq, run, max_dist) {
                let cand = if dist == 0 {
                    let s = if m >= 3 { 800 } else { 720 };
                    (s, RetrievalReason::PhoneticExact)
                } else {
                    (480, RetrievalReason::PhoneticNear)
                };
                if best.is_none_or(|b| cand.0 > b.0) {
                    best = Some(cand);
                }
            }
        }
    }
    best
}

/// Checks whether `pattern` appears in `haystack` with syllable Levenshtein
/// distance `<= max_dist` (`0` or `1`) without heap allocation.
fn min_window_edit_distance(
    pattern: &[String],
    haystack: &[String],
    max_dist: usize,
) -> Option<usize> {
    let m = pattern.len();
    let n = haystack.len();
    if m == 0 || n + max_dist < m {
        return None;
    }
    if n >= m {
        for start in 0..=(n - m) {
            if haystack[start..start + m] == *pattern {
                return Some(0);
            }
        }
    }
    if max_dist == 0 {
        return None;
    }
    for wlen in [m, m.saturating_sub(1), m + 1] {
        if wlen == 0 || wlen > n {
            continue;
        }
        for start in 0..=(n - wlen) {
            if is_edit_dist_le_one(pattern, &haystack[start..start + wlen]) {
                return Some(1);
            }
        }
    }
    None
}

fn is_edit_dist_le_one(a: &[String], b: &[String]) -> bool {
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > 1 {
        return false;
    }
    if la == lb {
        return a.iter().zip(b.iter()).filter(|(x, y)| x != y).count() <= 1;
    }
    let (short, long) = if la < lb { (a, b) } else { (b, a) };
    let (mut i, mut j, mut skipped) = (0, 0, false);
    while i < short.len() && j < long.len() {
        if short[i] == long[j] {
            i += 1;
            j += 1;
        } else if skipped {
            return false;
        } else {
            skipped = true;
            j += 1;
        }
    }
    true
}

pub(crate) fn collect_entry_syllables(
    entry: &LexiconEntry,
    annotator: &PinyinAnnotator,
    fuzzy: &FuzzyConfig,
) -> Vec<Vec<String>> {
    let mut seqs: Vec<Vec<String>> = Vec::new();
    let mut push_key = |py: &str| {
        let raw_syls: Vec<String> = py
            .split('\'')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        if raw_syls.len() < 2 || !raw_syls.iter().all(|s| syllable::is_syllable(s)) {
            return;
        }
        let norm: Vec<String> = raw_syls
            .iter()
            .map(|s| normalize_syllable(fuzzy, s))
            .collect();
        if !seqs.contains(&norm) {
            seqs.push(norm);
        }
    };
    for py in &entry.pinyins {
        push_key(py);
    }
    for alias in &entry.aliases {
        let t = alias.trim();
        if t.chars().count() >= 2 && t.chars().all(annotator::is_cjk_ideograph) {
            for py in annotator::annotate_term(annotator, t, 2).candidates {
                push_key(&py);
            }
        }
    }
    seqs
}

pub(crate) fn extract_transcript_syllable_runs(
    text: &str,
    annotator: &PinyinAnnotator,
    fuzzy: &FuzzyConfig,
) -> Vec<Vec<String>> {
    let mut runs = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if annotator::is_cjk_ideograph(ch) {
            current.push(ch);
        } else if !current.is_empty() {
            push_annotated_run(&current, annotator, fuzzy, &mut runs);
            current.clear();
        }
    }
    if !current.is_empty() {
        push_annotated_run(&current, annotator, fuzzy, &mut runs);
    }
    runs
}

fn push_annotated_run(
    run: &str,
    annotator: &PinyinAnnotator,
    fuzzy: &FuzzyConfig,
    out: &mut Vec<Vec<String>>,
) {
    if run.chars().count() < 2 {
        return;
    }
    let readings = annotator::text_char_readings(annotator, run);
    let mut syls = Vec::with_capacity(readings.len());
    for (_, r) in readings {
        if let Some(first) = r.first() {
            syls.push(normalize_syllable(fuzzy, first));
        } else if syls.len() >= 2 {
            out.push(std::mem::take(&mut syls));
        } else {
            syls.clear();
        }
    }
    if syls.len() >= 2 {
        out.push(syls);
    }
}

pub(crate) fn literal_hit(lower_haystack: &str, lower_needle: &str) -> bool {
    if lower_needle.is_empty() {
        return false;
    }
    if !lower_needle.is_ascii() {
        return lower_haystack.contains(lower_needle);
    }
    for (pos, _) in lower_haystack.match_indices(lower_needle) {
        let left_ok = lower_haystack[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let right_ok = lower_haystack[pos + lower_needle.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

pub(crate) fn collect_ascii_tokens(term: &str, aliases: &[String]) -> Vec<String> {
    let mut set = HashSet::new();
    for src in std::iter::once(term).chain(aliases.iter().map(String::as_str)) {
        for tok in extract_ascii_tokens(&src.to_ascii_lowercase()) {
            set.insert(tok.to_string());
        }
    }
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort();
    out
}

pub(crate) fn extract_ascii_tokens(lower: &str) -> HashSet<&str> {
    let mut out = HashSet::new();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let tok = &lower[start..i];
            if tok.len() >= 3 {
                out.insert(tok);
            }
            // Also index leading alphabetic stem (e.g. "qwen3" -> "qwen") so
            // version-dropped speech transcripts still recall versioned terms.
            let stem = tok.trim_end_matches(|c: char| c.is_ascii_digit());
            if stem.len() >= 3 && stem.len() < tok.len() {
                out.insert(stem);
            }
        } else {
            i += 1;
        }
    }
    out
}

pub(crate) fn merge_fuzzy(a: FuzzyConfig, b: FuzzyConfig) -> FuzzyConfig {
    FuzzyConfig {
        z_zh: a.z_zh || b.z_zh,
        c_ch: a.c_ch || b.c_ch,
        s_sh: a.s_sh || b.s_sh,
        n_l: a.n_l || b.n_l,
        f_h: a.f_h || b.f_h,
        an_ang: a.an_ang || b.an_ang,
        en_eng: a.en_eng || b.en_eng,
        in_ing: a.in_ing || b.in_ing,
    }
}
