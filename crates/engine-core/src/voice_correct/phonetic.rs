//! L2 phonetic / fuzzy-pinyin sliding-window matcher & false-positive guards
//! for [`super::VoiceCorrector`].

use std::collections::{BTreeMap, HashMap};

use crate::annotator::{self, PinyinAnnotator};
use crate::config::{normalize_syllable, FuzzyConfig};
use crate::dict::Dictionary;
use crate::syllable;

use super::{CorrectionHit, MatchKind, VoiceCorrector};

/// Maximum syllable span considered in L2 sliding-window matching.
const MAX_PHONETIC_SYLLABLES: usize = 12;

/// Maximum reading combinations checked per window (bounds polyphonic fan-out).
const MAX_WINDOW_READINGS: usize = 4;

#[derive(Debug, Clone)]
pub(crate) struct PhoneticTarget {
    pub(crate) term: String,
    pub(crate) exact_syllables: Vec<String>,
    pub(crate) priority: u32,
    pub(crate) pinned: bool,
}

pub(crate) fn index_phonetic_key(
    by_len: &mut BTreeMap<usize, HashMap<String, Vec<PhoneticTarget>>>,
    pinyin: &str,
    term: &str,
    priority: u32,
    pinned: bool,
    fuzzy: &FuzzyConfig,
) {
    let syls: Vec<String> = pinyin
        .split('\'')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let len = syls.len();
    if !(2..=MAX_PHONETIC_SYLLABLES).contains(&len) {
        return;
    }
    if !syls.iter().all(|s| syllable::is_syllable(s)) {
        return;
    }
    let fkey = fuzzy_key(&syls, fuzzy);
    by_len
        .entry(len)
        .or_default()
        .entry(fkey)
        .or_default()
        .push(PhoneticTarget {
            term: term.to_string(),
            exact_syllables: syls,
            priority,
            pinned,
        });
}

/// Splits an unlocked segment into CJK runs vs non-CJK runs and applies L2
/// phonetic sliding-window correction only on CJK runs.
pub(crate) fn correct_unlocked_segment(
    corrector: &VoiceCorrector,
    static_dict: &Dictionary,
    annotator: &PinyinAnnotator,
    seg: &str,
    out: &mut String,
    hits: &mut Vec<CorrectionHit>,
) {
    let chars: Vec<char> = seg.chars().collect();
    let mut pos = 0;
    while pos < chars.len() {
        if !annotator::is_cjk_ideograph(chars[pos]) {
            out.push(chars[pos]);
            pos += 1;
            continue;
        }
        let start = pos;
        while pos < chars.len() && annotator::is_cjk_ideograph(chars[pos]) {
            pos += 1;
        }
        correct_cjk_run(
            corrector,
            static_dict,
            annotator,
            &chars[start..pos],
            out,
            hits,
        );
    }
}

fn correct_cjk_run(
    corrector: &VoiceCorrector,
    static_dict: &Dictionary,
    annotator: &PinyinAnnotator,
    run: &[char],
    out: &mut String,
    hits: &mut Vec<CorrectionHit>,
) {
    if run.len() < 2 {
        for &c in run {
            out.push(c);
        }
        return;
    }
    let run_str: String = run.iter().collect();
    let readings = annotator::text_char_readings(annotator, &run_str);
    let static_spans =
        segment_static_words(run, &readings, static_dict, corrector.common_word_min_freq);
    let max_len = corrector
        .phonetic_by_len
        .keys()
        .next_back()
        .copied()
        .unwrap_or(0)
        .min(run.len());

    let mut i = 0;
    while i < run.len() {
        let mut best: Option<(usize, &PhoneticTarget, MatchKind, usize)> = None;
        let upper = max_len.min(run.len() - i);
        for len in (2..=upper).rev() {
            let Some(bucket) = corrector.phonetic_by_len.get(&len) else {
                continue;
            };
            let end = i + len;
            if crosses_static_word(&static_spans, i, end) {
                continue;
            }
            let span_text: String = run[i..end].iter().collect();
            let span_combos = window_syllable_combos(&readings[i..end]);
            if span_combos.is_empty() {
                continue;
            }
            let span_common = is_common_static_span(
                static_dict,
                &span_text,
                &span_combos[0],
                corrector.common_word_min_freq,
            );
            if let Some((target, kind, diffs)) = pick_phonetic_target(
                bucket,
                &span_text,
                &span_combos,
                len,
                span_common,
                &corrector.fuzzy,
            ) {
                best = Some((len, target, kind, diffs));
                break;
            }
        }
        if let Some((len, target, kind, _diffs)) = best {
            let from: String = run[i..i + len].iter().collect();
            hits.push(CorrectionHit {
                from,
                to: target.term.clone(),
                kind,
            });
            out.push_str(&target.term);
            i += len;
        } else {
            out.push(run[i]);
            i += 1;
        }
    }
}

fn pick_phonetic_target<'a>(
    bucket: &'a HashMap<String, Vec<PhoneticTarget>>,
    span_text: &str,
    span_combos: &[Vec<String>],
    len: usize,
    span_common: bool,
    fuzzy: &FuzzyConfig,
) -> Option<(&'a PhoneticTarget, MatchKind, usize)> {
    let mut best: Option<(&PhoneticTarget, MatchKind, usize)> = None;
    for syls in span_combos {
        let fkey = fuzzy_key(syls, fuzzy);
        let Some(targets) = bucket.get(&fkey) else {
            continue;
        };
        for target in targets {
            if target.term == span_text {
                continue;
            }
            let diffs = count_syllable_diffs(syls, &target.exact_syllables);
            let kind = if diffs == 0 {
                MatchKind::ExactPinyin
            } else {
                MatchKind::FuzzyPinyin
            };
            if span_common && (len == 2 || !(target.pinned && diffs == 0)) {
                continue;
            }
            let max_diffs = if len == 2 { 1 } else { 2 };
            if diffs > max_diffs {
                continue;
            }
            let replace = match best {
                None => true,
                Some((cur, _, cur_diffs)) => {
                    (
                        diffs,
                        !target.pinned,
                        std::cmp::Reverse(target.priority),
                        &target.term,
                    ) < (
                        cur_diffs,
                        !cur.pinned,
                        std::cmp::Reverse(cur.priority),
                        &cur.term,
                    )
                }
            };
            if replace {
                best = Some((target, kind, diffs));
            }
        }
    }
    best
}

fn segment_static_words(
    run: &[char],
    readings: &[(char, Vec<String>)],
    dict: &Dictionary,
    min_freq: u32,
) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < run.len() {
        let mut found = None;
        for wlen in (2..=4.min(run.len() - i)).rev() {
            let mut key_parts = Vec::with_capacity(wlen);
            let mut complete = true;
            for (_, r) in &readings[i..i + wlen] {
                if let Some(first) = r.first() {
                    key_parts.push(first.as_str());
                } else {
                    complete = false;
                    break;
                }
            }
            if !complete {
                continue;
            }
            let text: String = run[i..i + wlen].iter().collect();
            let key = key_parts.join("'");
            if static_word_freq(dict, &key, &text) >= min_freq {
                found = Some(wlen);
                break;
            }
        }
        if let Some(wlen) = found {
            spans.push((i, i + wlen));
            i += wlen;
        } else {
            i += 1;
        }
    }
    spans
}

fn crosses_static_word(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    spans
        .iter()
        .any(|&(a, b)| (a < start && start < b) || (a < end && end < b))
}

fn is_common_static_span(
    dict: &Dictionary,
    text: &str,
    primary_syls: &[String],
    min_freq: u32,
) -> bool {
    let key = primary_syls.join("'");
    static_word_freq(dict, &key, text) >= min_freq
}

fn static_word_freq(dict: &Dictionary, key: &str, hanzi: &str) -> u32 {
    dict.lookup(key)
        .and_then(|vals| vals.iter().find(|(h, _)| h == hanzi).map(|(_, f)| *f))
        .unwrap_or(0)
}

fn window_syllable_combos(slice: &[(char, Vec<String>)]) -> Vec<Vec<String>> {
    let mut acc: Vec<Vec<String>> = vec![Vec::with_capacity(slice.len())];
    for (_, r) in slice {
        if r.is_empty() {
            return Vec::new();
        }
        let take = r.len().min(2);
        let mut next = Vec::with_capacity((acc.len() * take).min(MAX_WINDOW_READINGS));
        'outer: for prefix in &acc {
            for syl in &r[..take] {
                let mut item = prefix.clone();
                item.push(syl.clone());
                next.push(item);
                if next.len() >= MAX_WINDOW_READINGS {
                    break 'outer;
                }
            }
        }
        acc = next;
    }
    acc
}

fn fuzzy_key(syls: &[String], fuzzy: &FuzzyConfig) -> String {
    syls.iter()
        .map(|s| normalize_syllable(fuzzy, s))
        .collect::<Vec<_>>()
        .join("'")
}

fn count_syllable_diffs(a: &[String], b: &[String]) -> usize {
    a.iter().zip(b.iter()).filter(|(x, y)| x != y).count()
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
