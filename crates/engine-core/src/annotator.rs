//! Offline Chinese & mixed-script pinyin annotator built from [`Dictionary`].
//!
//! Powers zero-friction personal lexicon entry (type only `"仙盟问道"`,
//! `"重庆银行"`, or `"Qwen3-ASR"` to get canonical pinyin keys plus polyphonic
//! candidates) and provides per-char readings reused by voice phonetic
//! correction (`04-3`) and Lexicon-RAG (`05-1`).

use std::collections::{HashMap, HashSet};

use crate::dict::Dictionary;

/// Minimum weight share (5%, matching Rime's `kMinimalWeight`) for a secondary
/// character reading to remain a polyphonic candidate.
const READING_MIN_RATIO: f64 = 0.05;

/// Maximum readings kept per single character (top frequency first).
const MAX_READINGS_PER_CHAR: usize = 4;

/// Maximum readings kept per polyphonic phrase.
const MAX_READINGS_PER_PHRASE: usize = 2;

/// Longest phrase length indexed for contextual polyphonic disambiguation.
const MAX_PHRASE_CHARS: usize = 4;

/// Default maximum candidate keys returned by [`annotate_term`].
pub const DEFAULT_ANNOTATION_LIMIT: usize = 4;

/// Hard upper bound on beam size during candidate combination.
const MAX_BEAM_CANDIDATES: usize = 16;

/// Pre-built offline reverse index from Hanzi characters & polyphonic phrases
/// to ranked canonical pinyin readings.
#[derive(Debug, Default, Clone)]
pub struct PinyinAnnotator {
    chars: HashMap<char, Vec<(String, u32)>>,
    phrases: HashMap<String, Vec<(String, u32)>>,
}

/// Output of [`annotate_term`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnotationResult {
    /// Highest-ranked canonical pinyin / trigger key (`None` if no segment
    /// produced a typable key or an unresolved Hanzi blocked annotation).
    pub primary: Option<String>,
    /// Ranked unique candidate keys (including `primary` at index 0), up to
    /// the requested limit.
    pub candidates: Vec<String>,
    /// Non-ASCII characters lacking any reading in the dictionary (in order of
    /// first appearance, deduplicated) so callers can prompt manual input.
    pub unresolved: Vec<char>,
}

/// One token produced by splitting a surface term into Hanzi and ASCII runs.
enum TermSegment {
    Hanzi(Vec<char>),
    Ascii(String),
}

/// Builds a [`PinyinAnnotator`] from `dict` (single-char readings + contextual
/// 2..=4-char polyphonic phrase readings).
pub fn build_annotator(dict: &Dictionary) -> PinyinAnnotator {
    let mut raw_chars: HashMap<char, HashMap<String, u32>> = HashMap::new();
    for (key, entries) in dict.iter_entries() {
        if key.contains('\'') || !is_ascii_letters(&key) {
            continue;
        }
        for (hanzi, freq) in entries {
            let mut it = hanzi.chars();
            let (Some(ch), None) = (it.next(), it.next()) else {
                continue;
            };
            if is_cjk_ideograph(ch) {
                let slot = raw_chars
                    .entry(ch)
                    .or_default()
                    .entry(key.clone())
                    .or_insert(0);
                *slot = (*slot).max(freq);
            }
        }
    }

    let mut chars: HashMap<char, Vec<(String, u32)>> = HashMap::with_capacity(raw_chars.len());
    let mut polyphonic: HashSet<char> = HashSet::new();
    for (ch, by_syl) in raw_chars {
        let filtered = filter_char_readings(by_syl);
        if filtered.len() > 1 {
            polyphonic.insert(ch);
        }
        if !filtered.is_empty() {
            chars.insert(ch, filtered);
        }
    }

    let phrases = build_polyphonic_phrases(dict, &polyphonic);
    PinyinAnnotator { chars, phrases }
}

fn build_polyphonic_phrases(
    dict: &Dictionary,
    polyphonic: &HashSet<char>,
) -> HashMap<String, Vec<(String, u32)>> {
    if polyphonic.is_empty() {
        return HashMap::new();
    }
    let mut raw_phrases: HashMap<String, HashMap<String, u32>> = HashMap::new();
    for (key, entries) in dict.iter_entries() {
        let syl_count = key.split('\'').count();
        if !(2..=MAX_PHRASE_CHARS).contains(&syl_count) || !key.split('\'').all(is_ascii_letters) {
            continue;
        }
        for (hanzi, freq) in entries {
            if hanzi.chars().count() == syl_count
                && hanzi.chars().all(is_cjk_ideograph)
                && hanzi.chars().any(|c| polyphonic.contains(&c))
            {
                let slot = raw_phrases
                    .entry(hanzi.to_string())
                    .or_default()
                    .entry(key.clone())
                    .or_insert(0);
                *slot = (*slot).max(freq);
            }
        }
    }
    raw_phrases
        .into_iter()
        .map(|(phrase, by_key)| {
            let mut ranked: Vec<(String, u32)> = by_key.into_iter().collect();
            sort_readings(&mut ranked);
            ranked.truncate(MAX_READINGS_PER_PHRASE);
            (phrase, ranked)
        })
        .collect()
}

/// Number of indexed single Hanzi characters.
pub fn char_count(annotator: &PinyinAnnotator) -> usize {
    annotator.chars.len()
}

/// Number of indexed contextual polyphonic phrases.
pub fn phrase_count(annotator: &PinyinAnnotator) -> usize {
    annotator.phrases.len()
}

/// Ranked `(syllable, freq)` readings for one character (empty if unknown).
pub fn char_readings(annotator: &PinyinAnnotator, ch: char) -> &[(String, u32)] {
    annotator.chars.get(&ch).map_or(&[], Vec::as_slice)
}

/// Annotates every Hanzi character in `text` with its contextual top syllable
/// plus secondary character readings. Non-Hanzi yield an empty reading list.
pub fn text_char_readings(annotator: &PinyinAnnotator, text: &str) -> Vec<(char, Vec<String>)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut idx = 0;
    while idx < chars.len() {
        if !is_cjk_ideograph(chars[idx]) {
            out.push((chars[idx], Vec::new()));
            idx += 1;
            continue;
        }
        if let Some((len, readings)) = longest_phrase_match(annotator, &chars[idx..]) {
            let syls: Vec<&str> = readings[0].0.split('\'').collect();
            if syls.len() == len {
                for (offset, syl) in syls.into_iter().enumerate() {
                    let ch = chars[idx + offset];
                    let mut list = vec![syl.to_string()];
                    for (alt, _) in char_readings(annotator, ch) {
                        if !list.iter().any(|x| x == alt) {
                            list.push(alt.clone());
                        }
                    }
                    out.push((ch, list));
                }
                idx += len;
                continue;
            }
        }
        let ch = chars[idx];
        let list = char_readings(annotator, ch)
            .iter()
            .map(|(syl, _)| syl.clone())
            .collect();
        out.push((ch, list));
        idx += 1;
    }
    out
}

fn longest_phrase_match<'a>(
    annotator: &'a PinyinAnnotator,
    chars: &[char],
) -> Option<(usize, &'a [(String, u32)])> {
    let max_len = MAX_PHRASE_CHARS.min(chars.len());
    for len in (2..=max_len).rev() {
        if !chars[..len].iter().all(|c| is_cjk_ideograph(*c)) {
            continue;
        }
        let slice: String = chars[..len].iter().collect();
        if let Some(readings) = annotator.phrases.get(&slice) {
            return Some((len, readings.as_slice()));
        }
    }
    None
}

/// Generates ranked canonical pinyin / trigger keys for `term` (pure Hanzi,
/// pure ASCII, or mixed scripts), returning up to `max_candidates` unique keys.
pub fn annotate_term(
    annotator: &PinyinAnnotator,
    term: &str,
    max_candidates: usize,
) -> AnnotationResult {
    let limit = max_candidates.clamp(1, MAX_BEAM_CANDIDATES);
    let segments = split_term_segments(term);
    if segments.is_empty() {
        return AnnotationResult::default();
    }

    let mut units: Vec<Vec<(String, f64)>> = Vec::new();
    let mut unresolved: Vec<char> = Vec::new();

    for seg in segments {
        match seg {
            TermSegment::Ascii(word) => units.push(vec![(word, 0.0)]),
            TermSegment::Hanzi(run) => {
                collect_hanzi_units(annotator, &run, &mut units, &mut unresolved);
            }
        }
    }

    if !unresolved.is_empty() || units.is_empty() {
        return AnnotationResult {
            primary: None,
            candidates: Vec::new(),
            unresolved,
        };
    }

    let combined = combine_units(&units, limit);
    let primary = combined.first().cloned();
    AnnotationResult {
        primary,
        candidates: combined,
        unresolved,
    }
}

fn collect_hanzi_units(
    annotator: &PinyinAnnotator,
    run: &[char],
    units: &mut Vec<Vec<(String, f64)>>,
    unresolved: &mut Vec<char>,
) {
    let mut pos = 0;
    while pos < run.len() {
        if let Some((len, readings)) = longest_phrase_match(annotator, &run[pos..]) {
            let mut opts = score_readings(readings, 4.0);
            if let Some(fallback) = single_char_fallback(annotator, &run[pos..pos + len]) {
                if !opts.iter().any(|(k, _)| k == &fallback.0) {
                    opts.push(fallback);
                }
            }
            units.push(opts);
            pos += len;
        } else {
            let ch = run[pos];
            let readings = char_readings(annotator, ch);
            if readings.is_empty() {
                if !unresolved.contains(&ch) {
                    unresolved.push(ch);
                }
            } else {
                units.push(score_readings(readings, 0.0));
            }
            pos += 1;
        }
    }
}

fn single_char_fallback(annotator: &PinyinAnnotator, chars: &[char]) -> Option<(String, f64)> {
    let mut parts = Vec::with_capacity(chars.len());
    for &ch in chars {
        let (syl, _) = char_readings(annotator, ch).first()?;
        parts.push(syl.as_str());
    }
    // Always rank strictly below contextual phrase matches (+4.0 bonus), while
    // keeping non-default single-character readings selectable as fallbacks.
    Some((parts.join("'"), -1.0))
}

fn score_readings(readings: &[(String, u32)], bonus: f64) -> Vec<(String, f64)> {
    let total: f64 = readings.iter().map(|(_, f)| f64::from((*f).max(1))).sum();
    readings
        .iter()
        .map(|(key, freq)| {
            let share = (f64::from((*freq).max(1)) / total.max(1.0)).ln();
            (key.clone(), share + bonus)
        })
        .collect()
}

fn combine_units(units: &[Vec<(String, f64)>], limit: usize) -> Vec<String> {
    let beam_cap = limit.saturating_mul(2).clamp(limit, MAX_BEAM_CANDIDATES);
    let mut beam: Vec<(String, f64)> = vec![(String::new(), 0.0)];
    for options in units {
        let mut next: HashMap<String, f64> = HashMap::new();
        for (prefix, p_score) in &beam {
            for (part, o_score) in options {
                let joined = if prefix.is_empty() {
                    part.clone()
                } else {
                    format!("{prefix}'{part}")
                };
                let score = p_score + o_score;
                next.entry(joined)
                    .and_modify(|best| *best = best.max(score))
                    .or_insert(score);
            }
        }
        let mut ranked: Vec<(String, f64)> = next.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(beam_cap);
        beam = ranked;
    }
    beam.into_iter().take(limit).map(|(k, _)| k).collect()
}

fn split_term_segments(term: &str) -> Vec<TermSegment> {
    let mut out = Vec::new();
    let mut hanzi = Vec::new();
    let mut ascii = String::new();
    for ch in term.chars() {
        if is_cjk_ideograph(ch) {
            if !ascii.is_empty() {
                out.push(TermSegment::Ascii(std::mem::take(&mut ascii)));
            }
            hanzi.push(ch);
        } else if ch.is_ascii_alphabetic() {
            if !hanzi.is_empty() {
                out.push(TermSegment::Hanzi(std::mem::take(&mut hanzi)));
            }
            ascii.push(ch.to_ascii_lowercase());
        } else {
            if !hanzi.is_empty() {
                out.push(TermSegment::Hanzi(std::mem::take(&mut hanzi)));
            }
            if !ascii.is_empty() {
                out.push(TermSegment::Ascii(std::mem::take(&mut ascii)));
            }
        }
    }
    if !hanzi.is_empty() {
        out.push(TermSegment::Hanzi(hanzi));
    }
    if !ascii.is_empty() {
        out.push(TermSegment::Ascii(ascii));
    }
    out
}

fn filter_char_readings(by_syl: HashMap<String, u32>) -> Vec<(String, u32)> {
    let mut list: Vec<(String, u32)> = by_syl.into_iter().collect();
    sort_readings(&mut list);
    let Some(top) = list.first().cloned() else {
        return list;
    };
    let threshold = list.iter().map(|(_, f)| f64::from(*f)).sum::<f64>() * READING_MIN_RATIO;
    let mut kept: Vec<_> = list
        .into_iter()
        .filter(|(_, f)| f64::from(*f) >= threshold)
        .take(MAX_READINGS_PER_CHAR)
        .collect();
    if kept.is_empty() {
        kept.push(top);
    }
    kept
}

fn sort_readings(list: &mut [(String, u32)]) {
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

fn is_ascii_letters(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())
}

/// True for CJK Unified Ideographs (Basic + Extension A + Compatibility).
pub fn is_cjk_ideograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2A6DF
    )
}

#[cfg(test)]
#[path = "annotator_tests.rs"]
mod tests;
