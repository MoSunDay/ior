//! Word lattice and beam-walk for the sentence decoder (P2/M2b).
//!
//! [`crate::beam`] owns the gate, the ranking merge and the tunables; this
//! module builds the per-segmentation **word lattice** (dictionary +
//! user-dictionary candidates per `(start, word length)` slot, probed
//! through the query-side spelling pipeline) and walks it with a
//! bucket-per-position beam: each round consumes the finished states of
//! one position and appends successors into later buckets, so states at
//! different consumed lengths never crowd each other out of the beam.

use std::collections::HashMap;
use std::sync::Arc;

use crate::beam::BeamParams;
use crate::config::FuzzyConfig;
use crate::decoder::{
    dict_lookup_variants_capped, user_lookup_variants, LEXICON_BOOST, USER_BOOST,
};
use crate::dict::Dictionary;
use crate::lexicon::{self, Lexicon};
use crate::lm::{GramModel, LmContext};
use crate::user_dict::UserDict;

/// Maximum syllable span probed for long personal-lexicon proper nouns.
const MAX_LEXICON_SPAN: usize = 12;

/// One word candidate at a lattice slot (0 = not present), carrying pre-decoded
/// boundary chars and intra-word LM tail score so the beam inner loop performs
/// zero UTF-8 decoding and zero redundant intra-word LM lookups.
#[derive(Clone)]
pub(crate) struct WordCand {
    hanzi: String,
    dict_freq: u32,
    user_freq: u32,
    lex_priority: u32,
    lex_pinned: bool,
    is_lexicon: bool,
    char_count: u16,
    first_char: char,
    second_char: Option<char>,
    last2: Option<char>,
    last1: Option<char>,
    second_backoff_lp: f64,
    base_score: f64,
}

/// Shared key -> word-candidate cache across alternative segmentations of one
/// beam call (`O(1)` `Arc::clone` on cache hits, zero repeated `String` copies).
pub(crate) type SlotCache = HashMap<String, Arc<Vec<WordCand>>>;

/// Word candidates per `(start, word length in syllables)` stored in a flat
/// contiguous vector per start position (zero BTree node allocations).
pub(crate) struct Lattice {
    slots: Vec<Vec<(usize, Arc<Vec<WordCand>>)>>,
}

/// Surviving beam state at a position.
struct BeamState {
    pos: usize,
    text: String,
    last2: Option<char>,
    last1: Option<char>,
    score: f64,
}

/// Zero-allocation candidate transition stored in `buckets[end]` before pruning;
/// only the top `beam_width` survivors allocate their concatenated `String`.
#[derive(Clone, Copy)]
struct PendingState {
    score: f64,
    parent_idx: u32,
    src_pos: u16,
    slot_idx: u16,
    word_idx: u16,
    last2: Option<char>,
    last1: Option<char>,
}

/// Outcome of [`search`]: complete decodings `(hanzi, score)` best-first,
/// plus the best partial prefix decodings `hanzi -> (score, position)`.
pub(crate) type SearchOutcome = (Vec<(String, f64)>, HashMap<String, (f64, usize)>);

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_lattice(
    dict: &Dictionary,
    user: Option<&UserDict>,
    lex: Option<&Lexicon>,
    lm: &GramModel,
    fuzzy: &FuzzyConfig,
    syllables: &[String],
    params: &BeamParams,
    ln_total: f64,
    mut slot_cache: Option<&mut SlotCache>,
) -> Lattice {
    let count = syllables.len();
    let active_lex = lex.filter(|l| !lexicon::is_empty(l));
    let active_user = user.filter(|u| !crate::user_dict::is_empty(u));
    let lex_max = if active_lex.is_some() {
        MAX_LEXICON_SPAN
    } else {
        0
    };
    let mut slots: Vec<Vec<(usize, Arc<Vec<WordCand>>)>> = (0..count).map(|_| Vec::new()).collect();
    let mut key_buf = String::with_capacity(48);
    for start in 0..count {
        let longest = params.max_word_syllables.min(count - start);
        key_buf.clear();
        for len in 1..=longest {
            if len > 1 {
                key_buf.push('\'');
            }
            key_buf.push_str(&syllables[start + len - 1]);
            let words = cached_slot_words(
                dict,
                active_user,
                active_lex,
                lm,
                fuzzy,
                &key_buf,
                params,
                ln_total,
                slot_cache.as_deref_mut(),
            );
            if !words.is_empty() {
                slots[start].push((len, words));
            }
        }
        if lex_max > params.max_word_syllables {
            let extra_longest = lex_max.min(count - start);
            for len in (params.max_word_syllables + 1)..=extra_longest {
                key_buf.push('\'');
                key_buf.push_str(&syllables[start + len - 1]);
                if let Some(l) = active_lex {
                    let hits = lexicon::lookup_variants(l, fuzzy, &key_buf);
                    if !hits.is_empty() {
                        let words = hits
                            .into_iter()
                            .take(params.candidates_per_slot)
                            .map(|(hanzi, prio, pinned)| {
                                finalize_word(
                                    new_word_cand(hanzi, 0, 0, prio.max(1), pinned),
                                    lm,
                                    params,
                                    ln_total,
                                )
                            })
                            .collect();
                        slots[start].push((len, Arc::new(words)));
                    }
                }
            }
        }
    }
    if count > params.max_word_syllables && !slots[0].iter().any(|(l, _)| *l == count) {
        key_buf.clear();
        for (i, syl) in syllables.iter().enumerate() {
            if i > 0 {
                key_buf.push('\'');
            }
            key_buf.push_str(syl);
        }
        let words = cached_slot_words(
            dict,
            active_user,
            active_lex,
            lm,
            fuzzy,
            &key_buf,
            params,
            ln_total,
            slot_cache,
        );
        if !words.is_empty() {
            slots[0].push((count, words));
        }
    }
    Lattice { slots }
}

#[allow(clippy::too_many_arguments)]
fn cached_slot_words(
    dict: &Dictionary,
    user: Option<&UserDict>,
    lex: Option<&Lexicon>,
    lm: &GramModel,
    fuzzy: &FuzzyConfig,
    key: &str,
    params: &BeamParams,
    ln_total: f64,
    cache: Option<&mut SlotCache>,
) -> Arc<Vec<WordCand>> {
    if let Some(map) = cache {
        if let Some(hit) = map.get(key) {
            return Arc::clone(hit);
        }
        let words = Arc::new(slot_words(
            dict, user, lex, lm, fuzzy, key, params, ln_total,
        ));
        map.insert(key.to_string(), Arc::clone(&words));
        return words;
    }
    Arc::new(slot_words(
        dict, user, lex, lm, fuzzy, key, params, ln_total,
    ))
}

fn new_word_cand(
    hanzi: String,
    dict_freq: u32,
    user_freq: u32,
    lex_priority: u32,
    lex_pinned: bool,
) -> WordCand {
    WordCand {
        hanzi,
        dict_freq,
        user_freq,
        lex_priority,
        lex_pinned,
        is_lexicon: false,
        char_count: 0,
        first_char: '\0',
        second_char: None,
        last2: None,
        last1: None,
        second_backoff_lp: 0.0,
        base_score: 0.0,
    }
}

fn finalize_word(mut w: WordCand, lm: &GramModel, params: &BeamParams, ln_total: f64) -> WordCand {
    let is_lexicon = w.lex_priority > 0 || w.lex_pinned;
    w.is_lexicon = is_lexicon;
    let mut chars = w.hanzi.chars();
    let mut count = 0u16;
    let mut prev2: Option<char> = None;
    let mut prev1: Option<char> = None;
    let mut tail_lm = 0.0;
    if let Some(c0) = chars.next() {
        w.first_char = c0;
        count = 1;
        prev1 = Some(c0);
        if let Some(c1) = chars.next() {
            w.second_char = Some(c1);
            w.second_backoff_lp = lm.logp(None, Some(c0), c1);
            count = 2;
            prev2 = Some(c0);
            prev1 = Some(c1);
            for c in chars {
                let lp = lm.logp(prev2, prev1, c);
                let eff = if is_lexicon {
                    lp.max(LEXICON_CHAR_LOGP_FLOOR)
                } else {
                    lp
                };
                tail_lm += params.lm_weight * eff;
                prev2 = prev1;
                prev1 = Some(c);
                count = count.saturating_add(1);
            }
        }
    }
    w.char_count = count;
    w.last2 = prev2;
    w.last1 = prev1;
    w.base_score = freq_term(&w, params, ln_total) + tail_lm;
    w
}

/// Personal lexicon first, then user hits, then dictionary hits; shared
/// surfaces accumulate their metadata without duplicating entries.
#[allow(clippy::too_many_arguments)]
fn slot_words(
    dict: &Dictionary,
    user: Option<&UserDict>,
    lex: Option<&Lexicon>,
    lm: &GramModel,
    fuzzy: &FuzzyConfig,
    key: &str,
    params: &BeamParams,
    ln_total: f64,
) -> Vec<WordCand> {
    let cap = params.candidates_per_slot;
    let mut out: Vec<WordCand> = Vec::new();
    if let Some(l) = lex {
        for (hanzi, prio, pinned) in lexicon::lookup_variants(l, fuzzy, key) {
            out.push(new_word_cand(hanzi, 0, 0, prio.max(1), pinned));
        }
    }
    if let Some(u) = user {
        for (hanzi, freq) in user_lookup_variants(u, fuzzy, key) {
            match out.iter_mut().find(|w| w.hanzi == hanzi) {
                Some(existing) => existing.user_freq = existing.user_freq.max(freq),
                None => out.push(new_word_cand(hanzi, 0, freq, 0, false)),
            }
        }
    }
    if fuzzy.is_empty() {
        if let Some(entries) = dict.lookup_iter(key) {
            for (hanzi, freq) in entries {
                if let Some(existing) = out.iter_mut().find(|w| w.hanzi == hanzi) {
                    existing.dict_freq = existing.dict_freq.max(freq);
                } else if out.len() < cap {
                    out.push(new_word_cand(hanzi.to_string(), freq, 0, 0, false));
                } else if out.iter().all(|w| w.dict_freq > 0) {
                    break;
                }
            }
        }
    } else {
        let fetch_cap = cap.saturating_add(out.len());
        for (hanzi, freq) in dict_lookup_variants_capped(dict, fuzzy, key, fetch_cap) {
            if let Some(existing) = out.iter_mut().find(|w| w.hanzi == hanzi) {
                existing.dict_freq = existing.dict_freq.max(freq);
            } else if out.len() < cap {
                out.push(new_word_cand(hanzi, freq, 0, 0, false));
            }
        }
    }
    out.truncate(cap);
    out.into_iter()
        .map(|w| finalize_word(w, lm, params, ln_total))
        .collect()
}

/// Walks the lattice position by position using zero-allocation pending
/// transitions, only materializing `String`s for the `<= beam_width` winners
/// per position.
pub(crate) fn search(
    syllables: &[String],
    lattice: &Lattice,
    lm: &GramModel,
    params: &BeamParams,
) -> SearchOutcome {
    let count = syllables.len();
    let mut survivors: Vec<BeamState> = Vec::with_capacity((count + 1) * params.beam_width);
    let mut pending: Vec<Vec<PendingState>> = (0..=count).map(|_| Vec::new()).collect();
    let mut active: Vec<u32> = Vec::with_capacity(params.beam_width);
    survivors.push(BeamState {
        pos: 0,
        text: String::new(),
        last2: None,
        last1: None,
        score: 0.0,
    });
    active.push(0);

    let mut partials: HashMap<String, (f64, usize)> =
        HashMap::with_capacity(count * params.beam_width);
    for pos in 0..=count {
        if pos > 0 {
            active.clear();
            let mut cands = std::mem::take(&mut pending[pos]);
            if cands.is_empty() {
                continue;
            }
            let part = params.beam_width.saturating_mul(4).max(16);
            if cands.len() > part {
                cands.select_nth_unstable_by(part, |a, b| b.score.total_cmp(&a.score));
                cands[..part].sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
                collect_survivors(
                    &cands[..part],
                    pos,
                    lattice,
                    params.beam_width,
                    &mut survivors,
                    &mut active,
                );
                if active.len() < params.beam_width {
                    cands[part..].sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
                    collect_survivors(
                        &cands[part..],
                        pos,
                        lattice,
                        params.beam_width,
                        &mut survivors,
                        &mut active,
                    );
                }
            } else {
                cands.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
                collect_survivors(
                    &cands,
                    pos,
                    lattice,
                    params.beam_width,
                    &mut survivors,
                    &mut active,
                );
            }
            // Deterministic tie-break on exact score ties among the <= beam_width winners.
            active.sort_by(|&a, &b| {
                survivors[b as usize]
                    .score
                    .total_cmp(&survivors[a as usize].score)
                    .then_with(|| survivors[a as usize].text.cmp(&survivors[b as usize].text))
            });
        }
        if active.is_empty() {
            continue;
        }
        if pos == count {
            let complete = active
                .iter()
                .map(|&idx| {
                    let s = &survivors[idx as usize];
                    (s.text.clone(), s.score)
                })
                .collect();
            return (complete, partials);
        }
        for &parent_idx in &active {
            let state = &survivors[parent_idx as usize];
            if !state.text.is_empty() {
                match partials.get_mut(&state.text) {
                    Some((best, _)) if *best >= state.score => {}
                    Some(entry) => {
                        *entry = (state.score, state.pos);
                    }
                    None => {
                        partials.insert(state.text.clone(), (state.score, state.pos));
                    }
                }
            }
            let (s_score, s_last2, s_last1) = (state.score, state.last2, state.last1);
            let parent_ctx = lm.prepare_ctx(s_last2, s_last1);
            for (slot_idx, (len, words)) in lattice.slots[pos].iter().enumerate() {
                let Some(end) = pos.checked_add(*len) else {
                    continue;
                };
                if end > count {
                    continue;
                }
                let dst = &mut pending[end];
                for (word_idx, word) in words.iter().enumerate() {
                    let (lm_delta, last2, last1) = append_word_lm(lm, params, parent_ctx, word);
                    dst.push(PendingState {
                        score: s_score + lm_delta + word.base_score,
                        parent_idx,
                        src_pos: pos as u16,
                        slot_idx: slot_idx as u16,
                        word_idx: word_idx as u16,
                        last2,
                        last1,
                    });
                }
            }
        }
    }
    (Vec::new(), partials)
}

fn collect_survivors(
    cands: &[PendingState],
    pos: usize,
    lattice: &Lattice,
    beam_width: usize,
    survivors: &mut Vec<BeamState>,
    active: &mut Vec<u32>,
) {
    for cand in cands {
        if active.len() >= beam_width {
            break;
        }
        let parent = &survivors[cand.parent_idx as usize];
        let word =
            &lattice.slots[cand.src_pos as usize][cand.slot_idx as usize].1[cand.word_idx as usize];
        let mut text = String::with_capacity(parent.text.len() + word.hanzi.len());
        text.push_str(&parent.text);
        text.push_str(&word.hanzi);
        if active
            .iter()
            .any(|&idx| survivors[idx as usize].text == text)
        {
            continue;
        }
        let id = survivors.len() as u32;
        survivors.push(BeamState {
            pos,
            text,
            last2: cand.last2,
            last1: cand.last1,
            score: cand.score,
        });
        active.push(id);
    }
}

/// Floor applied per character to explicit personal-lexicon words so OOV ASCII
/// letters or rare proper-noun characters are not crushed by static-corpus OOV
/// penalties (~ -24 per char in `core.gram`).
const LEXICON_CHAR_LOGP_FLOOR: f64 = -2.0;

/// Boundary LM score for chars 0..min(2, len) of `word` given precomputed
/// `parent_ctx` (chars 2..N are already folded into `word.base_score`).
#[inline]
fn append_word_lm(
    lm: &GramModel,
    params: &BeamParams,
    parent_ctx: LmContext,
    word: &WordCand,
) -> (f64, Option<char>, Option<char>) {
    if word.char_count == 0 {
        return (0.0, parent_ctx.prev2, parent_ctx.prev1);
    }
    let lp0 = lm.logp_with_ctx(parent_ctx, word.first_char);
    let eff0 = if word.is_lexicon {
        lp0.max(LEXICON_CHAR_LOGP_FLOOR)
    } else {
        lp0
    };
    if let Some(c1) = word.second_char {
        let lp1 = lm.logp_second_char(
            parent_ctx.prev1,
            word.first_char,
            c1,
            word.second_backoff_lp,
        );
        let eff1 = if word.is_lexicon {
            lp1.max(LEXICON_CHAR_LOGP_FLOOR)
        } else {
            lp1
        };
        (params.lm_weight * (eff0 + eff1), word.last2, word.last1)
    } else {
        (
            params.lm_weight * eff0,
            parent_ctx.prev1,
            Some(word.first_char),
        )
    }
}

/// Frequency term of one chosen word: normalized word unigram log-probability
/// `ln(freq / total_freq)`, plus passive user boost and explicit
/// personal-lexicon boost (immune to userdb decay).
///
/// Using normalized per-word log-probability (`<= 0` for static words) avoids
/// two systematic biases of unnormalized per-character `ln(freq)`:
/// 1. sequences of high-frequency single characters (`8105` counts in millions)
///    no longer outscore cohesive multi-character dictionary words;
/// 2. extra-syllable splits (`duan` -> `du'an`) always pay additional negative
///    log-probability instead of receiving a spurious positive frequency bonus.
fn freq_term(word: &WordCand, params: &BeamParams, ln_total: f64) -> f64 {
    let is_lexicon = word.lex_priority > 0 || word.lex_pinned;
    let base_freq = if is_lexicon {
        word.dict_freq.max(LEXICON_BOOST)
    } else if word.user_freq > 0 {
        word.dict_freq.max(USER_BOOST)
    } else {
        word.dict_freq.max(1)
    };
    let mut score = params.freq_weight * ((base_freq as f64).ln() - ln_total);
    if word.user_freq > 0 {
        score += params.user_weight * ((USER_BOOST + word.user_freq) as f64).ln();
    }
    if is_lexicon {
        let chars = word.hanzi.chars().count().max(1) as f64;
        let per_char = params.user_weight
            * 1.4
            * (LEXICON_BOOST.saturating_add(word.lex_priority) as f64).ln();
        score += chars * per_char + if word.lex_pinned { 12.0 } else { 4.0 };
    }
    score
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::dict::Dictionary;
    use crate::lm;

    /// Shared fixture: a small realistic word list covering the sentence
    /// `jin'tian'tian'qi'bu'cuo` with real words and single-char decoys.
    pub(crate) const FIXTURE_TSV: &str = "jin\t今\t300\njin\t金\t500\ntian\t天\t900\nqi\t气\t400\n\
        bu\t不\t800\nbu\t补\t200\ncuo\t错\t100\njin'tian\t今天\t4500\njin'tian\t金田\t800\n\
        tian'qi\t天气\t3800\nbu'cuo\t不错\t2900\nbu'cuo\t补错\t500\nhen\t很\t600\nhao\t好\t700\n\
        hen'hao\t很好\t3200\nni\t你\t5000\nni'hao\t你好\t8000\n";

    pub(crate) fn fixture_dict() -> Dictionary {
        Dictionary::from_tsv(FIXTURE_TSV).unwrap()
    }

    /// Hand-assembled .gram trained (offline, by hand) from FIXTURE_TSV:
    /// within-word char n-grams weighted by word frequency.
    pub(crate) fn fixture_gram() -> lm::GramModel {
        let unigrams: &[(&str, u32)] = &[
            ("今", 4800),  // 今300 + 今天4500
            ("金", 1300),  // 金500 + 金田800
            ("天", 9200),  // 天900 + 今天4500 + 天气3800
            ("气", 4200),  // 气400 + 天气3800
            ("不", 3700),  // 不800 + 不错2900
            ("补", 700),   // 补200 + 补错500
            ("错", 3500),  // 错100 + 不错2900 + 补错500
            ("田", 800),   // 金田800
            ("很", 3800),  // 很600 + 很好3200
            ("好", 11900), // 好700 + 你好8000 + 很好3200
            ("你", 13000), // 你5000 + 你好8000
        ];
        let bigrams: &[(&str, u32)] = &[
            ("今天", 4500),
            ("天气", 3800),
            ("不错", 2900),
            ("补错", 500),
            ("金田", 800),
            ("很好", 3200),
            ("你好", 8000),
        ];
        let mut out = Vec::new();
        out.extend_from_slice(lm::GRAM_MAGIC);
        out.push(lm::GRAM_VERSION);
        out.push(lm::GRAM_ORDER);
        out.extend_from_slice(&(unigrams.len() as u32).to_le_bytes());
        out.extend_from_slice(&(bigrams.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        let total: u32 = unigrams.iter().map(|&(_, c)| c).sum();
        out.extend_from_slice(&total.to_le_bytes());
        let mut sorted: Vec<(&str, u32)> = unigrams.to_vec();
        sorted.sort_unstable();
        for (key, _) in &sorted {
            push_varint(&mut out, key.len() as u32);
            out.extend_from_slice(key.as_bytes());
        }
        for (_, count) in &sorted {
            push_varint(&mut out, *count);
        }
        let mut sorted_bigrams: Vec<(&str, u32)> = bigrams.to_vec();
        sorted_bigrams.sort_unstable();
        for (key, _) in &sorted_bigrams {
            push_varint(&mut out, key.len() as u32);
            out.extend_from_slice(key.as_bytes());
        }
        for (_, count) in &sorted_bigrams {
            push_varint(&mut out, *count);
        }
        lm::from_gram_bytes(&out).unwrap()
    }

    /// LEB128 u32 varint writer (mirrors the .gram spec; test-side only).
    fn push_varint(out: &mut Vec<u8>, value: u32) {
        let mut remaining = value;
        loop {
            let mut byte = (remaining & 0x7f) as u8;
            remaining >>= 7;
            if remaining != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if remaining == 0 {
                return;
            }
        }
    }

    #[test]
    fn lattice_slots_cover_prefixes_and_the_full_key() {
        let dict = fixture_dict();
        let params = BeamParams::defaults();
        let syllables: Vec<String> = ["jin", "tian", "tian", "qi", "bu", "cuo"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let gram = fixture_gram();
        let ln_total = (dict.total_freq() as f64).ln();
        let lattice = build_lattice(
            &dict,
            None,
            None,
            &gram,
            &FuzzyConfig::default(),
            &syllables,
            &params,
            ln_total,
            None,
        );
        let has_slot = |lat: &Lattice, start: usize, len: usize| {
            lat.slots[start].iter().any(|(l, _)| *l == len)
        };
        assert!(has_slot(&lattice, 0, 1)); // 今/金
        assert!(has_slot(&lattice, 0, 2)); // 今天/金田
        assert!(has_slot(&lattice, 2, 2)); // 天气
        assert!(has_slot(&lattice, 5, 1)); // 错
                                           // no whole-sentence dictionary entry: the (0, 6) slot stays empty
        assert!(!has_slot(&lattice, 0, 6));
        // but a learned user sentence is probed there (n == max_word_syllables)
        let mut user = crate::user_dict::new();
        crate::user_dict::learn(&mut user, "jin'tian'tian'qi'bu'cuo", "今天天气不错");
        let lattice = build_lattice(
            &dict,
            Some(&user),
            None,
            &gram,
            &FuzzyConfig::default(),
            &syllables,
            &params,
            ln_total,
            None,
        );
        assert!(has_slot(&lattice, 0, 6));
    }

    #[test]
    fn search_finds_the_word_segmentation() {
        let dict = fixture_dict();
        let gram = fixture_gram();
        let params = BeamParams::defaults();
        let syllables: Vec<String> = ["jin", "tian", "tian", "qi", "bu", "cuo"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let ln_total = (dict.total_freq() as f64).ln();
        let lattice = build_lattice(
            &dict,
            None,
            None,
            &gram,
            &FuzzyConfig::default(),
            &syllables,
            &params,
            ln_total,
            None,
        );
        let (complete, partials) = search(&syllables, &lattice, &gram, &params);
        assert!(complete.iter().any(|(text, _)| text == "今天天气不错"));
        assert!(partials.contains_key("今天"));
    }

    #[test]
    fn slot_words_merge_user_and_dict_frequencies() {
        let dict = fixture_dict();
        let gram = fixture_gram();
        let mut user = crate::user_dict::new();
        for _ in 0..3 {
            crate::user_dict::learn(&mut user, "bu'cuo", "不错");
        }
        let params = BeamParams::defaults();
        let ln_total = (dict.total_freq() as f64).ln();
        let words = slot_words(
            &dict,
            Some(&user),
            None,
            &gram,
            &FuzzyConfig::default(),
            "bu'cuo",
            &params,
            ln_total,
        );
        let cuo: Vec<&WordCand> = words.iter().filter(|w| w.hanzi == "不错").collect();
        assert_eq!(cuo.len(), 1, "user and dict hits merge by hanzi");
        assert_eq!(cuo[0].dict_freq, 2900);
        assert_eq!(cuo[0].user_freq, 3);
        // user entries lead the slot
        assert_eq!(words[0].hanzi, "不错");
    }

    #[test]
    fn realistic_scale_phrase_beats_million_freq_single_chars_and_bogus_splits() {
        // Mirrors rime-ice scale: 8105 single chars in millions over a ~1.5B
        // total corpus vs phrases in 100..60_000.
        let tsv = "\
de\t的\t1500000000\n\
du\t度\t827851\n\
an\t按\t3826951\n\
duan\t短\t400000\n\
shi\t是\t31422713\n\
shi\t时\t8207121\n\
shi\t视\t600000\n\
pin\t品\t566801\n\
pin\t频\t70699\n\
duan'shi'pin\t短视频\t100\n\
er\t而\t5075338\n\
wei\t为\t7309303\n\
ma\t吗\t9028489\n\
er'wei'ma\t二维码\t9151\n";
        let dict = Dictionary::from_tsv(tsv).unwrap();
        let gram = fixture_gram();
        let fuzzy = FuzzyConfig::default();
        let params = BeamParams::defaults();

        let dsp = crate::beam::candidates(&dict, None, &gram, &fuzzy, "duanshipin", &params, 5)
            .expect("beam candidates");
        assert_eq!(
            dsp[0].text, "短视频",
            "3-syllable phrase must beat 4-syllable split 度按时品: {dsp:?}"
        );

        let ewm = crate::beam::candidates(&dict, None, &gram, &fuzzy, "erweima", &params, 5)
            .expect("beam candidates");
        assert_eq!(
            ewm[0].text, "二维码",
            "whole phrase must beat high-freq single chars 而为吗: {ewm:?}"
        );
    }
}
