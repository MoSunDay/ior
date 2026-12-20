//! Word lattice and beam-walk for the sentence decoder (P2/M2b).
//!
//! [`crate::beam`] owns the gate, the ranking merge and the tunables; this
//! module builds the per-segmentation **word lattice** (dictionary +
//! user-dictionary candidates per `(start, word length)` slot, probed
//! through the query-side spelling pipeline) and walks it with a
//! bucket-per-position beam: each round consumes the finished states of
//! one position and appends successors into later buckets, so states at
//! different consumed lengths never crowd each other out of the beam.

use std::collections::BTreeMap;

use crate::beam::BeamParams;
use crate::config::FuzzyConfig;
use crate::decoder::{dict_lookup_variants, user_lookup_variants, LEXICON_BOOST, USER_BOOST};
use crate::dict::Dictionary;
use crate::lexicon::{self, Lexicon};
use crate::lm::GramModel;
use crate::user_dict::UserDict;

/// Maximum syllable span probed for long personal-lexicon proper nouns.
const MAX_LEXICON_SPAN: usize = 12;

/// One word candidate at a lattice slot (0 = not present).
struct WordCand {
    hanzi: String,
    dict_freq: u32,
    user_freq: u32,
    lex_priority: u32,
    lex_pinned: bool,
}

/// Word candidates per `(start, word length in syllables)`; a start
/// position with no candidates has an empty map.
pub(crate) struct Lattice {
    slots: Vec<BTreeMap<usize, Vec<WordCand>>>,
}

/// One beam state: a partial decoding of the syllable sequence.
struct BeamState {
    pos: usize,
    text: String,
    last2: Option<char>,
    last1: Option<char>,
    score: f64,
}

/// Outcome of [`search`]: complete decodings `(hanzi, score)` best-first,
/// plus the best partial prefix decodings `hanzi -> (score, position)`.
pub(crate) type SearchOutcome = (Vec<(String, f64)>, BTreeMap<String, (f64, usize)>);

/// Probes every `(start, length)` key through the spelling pipeline and
/// keeps the merged user+dictionary candidates. Additionally the
/// whole-sentence key at `(0, n)` is always probed so long dict phrases
/// and learned user sentences are not cut off by `max_word_syllables`.
pub(crate) fn build_lattice(
    dict: &Dictionary,
    user: Option<&UserDict>,
    lex: Option<&Lexicon>,
    fuzzy: &FuzzyConfig,
    syllables: &[String],
    params: &BeamParams,
) -> Lattice {
    let count = syllables.len();
    let lex_max = lex
        .filter(|l| !lexicon::is_empty(l))
        .map(|_| MAX_LEXICON_SPAN)
        .unwrap_or(0);
    let mut slots: Vec<BTreeMap<usize, Vec<WordCand>>> =
        (0..count).map(|_| BTreeMap::new()).collect();
    for start in 0..count {
        let longest = params.max_word_syllables.min(count - start);
        for len in 1..=longest {
            let key = syllables[start..start + len].join("'");
            let words = slot_words(dict, user, lex, fuzzy, &key, params.candidates_per_slot);
            if !words.is_empty() {
                slots[start].insert(len, words);
            }
        }
        if lex_max > params.max_word_syllables {
            let extra_longest = lex_max.min(count - start);
            for len in (params.max_word_syllables + 1)..=extra_longest {
                let key = syllables[start..start + len].join("'");
                if let Some(l) = lex {
                    let hits = lexicon::lookup_variants(l, fuzzy, &key);
                    if !hits.is_empty() {
                        let words = hits
                            .into_iter()
                            .take(params.candidates_per_slot)
                            .map(|(hanzi, prio, pinned)| WordCand {
                                hanzi,
                                dict_freq: 0,
                                user_freq: 0,
                                lex_priority: prio.max(1),
                                lex_pinned: pinned,
                            })
                            .collect();
                        slots[start].insert(len, words);
                    }
                }
            }
        }
    }
    if count > params.max_word_syllables && !slots[0].contains_key(&count) {
        let key = syllables.join("'");
        let words = slot_words(dict, user, lex, fuzzy, &key, params.candidates_per_slot);
        if !words.is_empty() {
            slots[0].insert(count, words);
        }
    }
    Lattice { slots }
}

/// Personal lexicon first, then user hits, then dictionary hits; shared
/// surfaces accumulate their metadata without duplicating entries.
fn slot_words(
    dict: &Dictionary,
    user: Option<&UserDict>,
    lex: Option<&Lexicon>,
    fuzzy: &FuzzyConfig,
    key: &str,
    cap: usize,
) -> Vec<WordCand> {
    let mut out: Vec<WordCand> = Vec::new();
    if let Some(l) = lex {
        for (hanzi, prio, pinned) in lexicon::lookup_variants(l, fuzzy, key) {
            out.push(WordCand {
                hanzi,
                dict_freq: 0,
                user_freq: 0,
                lex_priority: prio.max(1),
                lex_pinned: pinned,
            });
        }
    }
    if let Some(u) = user {
        for (hanzi, freq) in user_lookup_variants(u, fuzzy, key) {
            match out.iter_mut().find(|w| w.hanzi == hanzi) {
                Some(existing) => existing.user_freq = existing.user_freq.max(freq),
                None => out.push(WordCand {
                    hanzi,
                    dict_freq: 0,
                    user_freq: freq,
                    lex_priority: 0,
                    lex_pinned: false,
                }),
            }
        }
    }
    for (hanzi, freq) in dict_lookup_variants(dict, fuzzy, key) {
        match out.iter_mut().find(|w| w.hanzi == hanzi) {
            Some(existing) => existing.dict_freq = existing.dict_freq.max(freq),
            None => out.push(WordCand {
                hanzi,
                dict_freq: freq,
                user_freq: 0,
                lex_priority: 0,
                lex_pinned: false,
            }),
        }
    }
    out.truncate(cap);
    out
}

/// Walks the lattice position by position. Returns the complete states
/// (every syllable consumed) and the best partial states (prefix decodings)
/// seen along the way, both best-score-first.
pub(crate) fn search(
    syllables: &[String],
    lattice: &Lattice,
    lm: &GramModel,
    params: &BeamParams,
    ln_total: f64,
) -> SearchOutcome {
    let count = syllables.len();
    let mut buckets: Vec<Vec<BeamState>> = (0..=count).map(|_| Vec::new()).collect();
    buckets[0].push(BeamState {
        pos: 0,
        text: String::new(),
        last2: None,
        last1: None,
        score: 0.0,
    });
    let mut partials: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    for pos in 0..=count {
        let bucket = prune(std::mem::take(&mut buckets[pos]), params.beam_width);
        if bucket.is_empty() {
            continue;
        }
        if pos == count {
            let complete = bucket
                .into_iter()
                .map(|state| (state.text, state.score))
                .collect();
            return (complete, partials);
        }
        for state in &bucket {
            if !state.text.is_empty() {
                match partials.get(&state.text) {
                    Some((best, _)) if *best >= state.score => {}
                    _ => {
                        partials.insert(state.text.clone(), (state.score, state.pos));
                    }
                }
            }
            for (len, words) in &lattice.slots[pos] {
                let Some(end) = pos.checked_add(*len) else {
                    continue;
                };
                if end > count {
                    continue;
                }
                for word in words {
                    buckets[end].push(expand(state, end, word, lm, params, ln_total));
                }
            }
        }
    }
    (Vec::new(), partials)
}

/// Sorts by score descending (text ascending on exact ties), drops states
/// that produced the same text, and truncates to the beam width.
fn prune(mut bucket: Vec<BeamState>, width: usize) -> Vec<BeamState> {
    bucket.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.text.cmp(&b.text))
    });
    bucket.dedup_by(|a, b| a.text == b.text);
    bucket.truncate(width);
    bucket
}

/// Produces the successor of `state` after consuming `word` ending at
/// syllable position `end`.
fn expand(
    state: &BeamState,
    end: usize,
    word: &WordCand,
    lm: &GramModel,
    params: &BeamParams,
    ln_total: f64,
) -> BeamState {
    let is_lexicon = word.lex_priority > 0 || word.lex_pinned;
    let (lm_score, last2, last1) = append_logp(
        lm,
        params,
        state.last2,
        state.last1,
        &word.hanzi,
        is_lexicon,
    );
    let mut text = state.text.clone();
    text.push_str(&word.hanzi);
    BeamState {
        pos: end,
        text,
        last2,
        last1,
        score: state.score + lm_score + freq_term(word, params, ln_total),
    }
}

/// Floor applied per character to explicit personal-lexicon words so OOV ASCII
/// letters or rare proper-noun characters are not crushed by static-corpus OOV
/// penalties (~ -24 per char in `core.gram`).
const LEXICON_CHAR_LOGP_FLOOR: f64 = -2.0;

/// LM score of appending `hanzi` to the context `(prev2, prev1)`, plus the
/// resulting two-char context.
fn append_logp(
    lm: &GramModel,
    params: &BeamParams,
    prev2: Option<char>,
    prev1: Option<char>,
    hanzi: &str,
    is_lexicon: bool,
) -> (f64, Option<char>, Option<char>) {
    let mut total = 0.0;
    let (mut ctx2, mut ctx1) = (prev2, prev1);
    for c in hanzi.chars() {
        let lp = lm.logp(ctx2, ctx1, c);
        let effective = if is_lexicon {
            lp.max(LEXICON_CHAR_LOGP_FLOOR)
        } else {
            lp
        };
        total += params.lm_weight * effective;
        ctx2 = ctx1;
        ctx1 = Some(c);
    }
    (total, ctx2, ctx1)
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
        let lattice = build_lattice(
            &dict,
            None,
            None,
            &FuzzyConfig::default(),
            &syllables,
            &params,
        );
        assert!(lattice.slots[0].contains_key(&1)); // 今/金
        assert!(lattice.slots[0].contains_key(&2)); // 今天/金田
        assert!(lattice.slots[2].contains_key(&2)); // 天气
        assert!(lattice.slots[5].contains_key(&1)); // 错
                                                    // no whole-sentence dictionary entry: the (0, 6) slot stays empty
        assert!(!lattice.slots[0].contains_key(&6));
        // but a learned user sentence is probed there (n == max_word_syllables)
        let mut user = crate::user_dict::new();
        crate::user_dict::learn(&mut user, "jin'tian'tian'qi'bu'cuo", "今天天气不错");
        let lattice = build_lattice(
            &dict,
            Some(&user),
            None,
            &FuzzyConfig::default(),
            &syllables,
            &params,
        );
        assert!(lattice.slots[0].contains_key(&6));
    }

    #[test]
    fn search_finds_the_word_segmentation() {
        let dict = fixture_dict();
        let params = BeamParams::defaults();
        let syllables: Vec<String> = ["jin", "tian", "tian", "qi", "bu", "cuo"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let lattice = build_lattice(
            &dict,
            None,
            None,
            &FuzzyConfig::default(),
            &syllables,
            &params,
        );
        let (complete, partials) = search(
            &syllables,
            &lattice,
            &fixture_gram(),
            &params,
            (dict.total_freq() as f64).ln(),
        );
        assert!(complete.iter().any(|(text, _)| text == "今天天气不错"));
        assert!(partials.contains_key("今天"));
    }

    #[test]
    fn slot_words_merge_user_and_dict_frequencies() {
        let dict = fixture_dict();
        let mut user = crate::user_dict::new();
        for _ in 0..3 {
            crate::user_dict::learn(&mut user, "bu'cuo", "不错");
        }
        let words = slot_words(
            &dict,
            Some(&user),
            None,
            &FuzzyConfig::default(),
            "bu'cuo",
            12,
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
