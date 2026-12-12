//! Pure Rust deterministic phonetic / fuzzy-pinyin / alias voice corrector.
//!
//! Runs after `t2s` simplification on ASR transcripts so personal vocabulary
//! (custom Chinese names, project terms, homophone-misheard words, and
//! Chinese-homophone aliases of English/mixed terms) is restored in `< 1 ms`
//! even when LLM polish is off.
//!
//! Two-layer matching with strict false-positive guards:
//! - **L1 (Explicit Alias)**: longest-first deterministic replacement of
//!   user-declared `aliases` (case-insensitive word-boundary match for ASCII).
//! - **L2 (Phonetic / Fuzzy Sliding Window)**: matches `2+`-syllable CJK runs
//!   against personal lexicon pinyin keys using [`FuzzyConfig`] normalization,
//!   guarded against single-char blindness, static word-boundary slicing, and
//!   overwriting common everyday dictionary words.

mod phonetic;

use std::collections::{BTreeMap, HashMap};

use crate::annotator::{self, PinyinAnnotator};
use crate::config::FuzzyConfig;
use crate::dict::Dictionary;
use crate::lexicon::{self, Lexicon};

use phonetic::{correct_unlocked_segment, index_phonetic_key, merge_fuzzy, PhoneticTarget};

/// Minimum static dictionary frequency treated as a common everyday word for
/// false-positive protection & word-boundary segmentation.
pub const DEFAULT_COMMON_WORD_FREQ: u32 = 50;

/// Default fuzzy rules optimized for Mandarin ASR confusions (retroflex,
/// nasal finals like `men`/`meng`, `n`/`l`, `f`/`h`).
pub fn default_voice_fuzzy() -> FuzzyConfig {
    FuzzyConfig {
        z_zh: true,
        c_ch: true,
        s_sh: true,
        n_l: true,
        f_h: true,
        an_ang: true,
        en_eng: true,
        in_ing: true,
    }
}

/// Which matching tier produced a [`CorrectionHit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    Alias,
    ExactPinyin,
    FuzzyPinyin,
}

/// One applied replacement inside a transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrectionHit {
    pub from: String,
    pub to: String,
    pub kind: MatchKind,
}

/// Output of [`correct_transcript`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrectionResult {
    pub text: String,
    pub hits: Vec<CorrectionHit>,
}

#[derive(Debug, Clone)]
struct AliasRule {
    pattern: String,
    pattern_lower: String,
    char_len: usize,
    is_ascii: bool,
    term: String,
    priority: u32,
    pinned: bool,
}

/// Immutable pre-compiled index built from personal [`Lexicon`] entries whose
/// `enabled && scope.voice_asr` hold.
#[derive(Debug, Clone)]
pub struct VoiceCorrector {
    aliases: Vec<AliasRule>,
    pub(crate) phonetic_by_len: BTreeMap<usize, HashMap<String, Vec<PhoneticTarget>>>,
    pub(crate) fuzzy: FuzzyConfig,
    pub(crate) common_word_min_freq: u32,
}

/// Compiles a [`VoiceCorrector`] from `lex` using [`default_voice_fuzzy`]
/// unioned with `user_fuzzy`.
pub fn build_corrector(
    lex: &Lexicon,
    annotator: &PinyinAnnotator,
    user_fuzzy: FuzzyConfig,
) -> VoiceCorrector {
    build_corrector_with(
        lex,
        annotator,
        merge_fuzzy(default_voice_fuzzy(), user_fuzzy),
        DEFAULT_COMMON_WORD_FREQ,
    )
}

/// Compiles a [`VoiceCorrector`] with explicit fuzzy rules and common-word
/// guard threshold.
pub fn build_corrector_with(
    lex: &Lexicon,
    annotator: &PinyinAnnotator,
    fuzzy: FuzzyConfig,
    common_word_min_freq: u32,
) -> VoiceCorrector {
    let active = lexicon::voice_asr_entries(lex);
    let mut aliases: Vec<AliasRule> = Vec::new();
    let mut phonetic_by_len: BTreeMap<usize, HashMap<String, Vec<PhoneticTarget>>> =
        BTreeMap::new();

    for entry in active {
        for alias in &entry.aliases {
            let trimmed = alias.trim();
            if trimmed.is_empty() || trimmed == entry.term {
                continue;
            }
            aliases.push(AliasRule {
                pattern: trimmed.to_string(),
                pattern_lower: trimmed.to_ascii_lowercase(),
                char_len: trimmed.chars().count(),
                is_ascii: trimmed.is_ascii(),
                term: entry.term.clone(),
                priority: entry.priority,
                pinned: entry.pinned,
            });
            // Also index CJK-only aliases phonetically so slight homophone drift
            // around an alias (e.g. "欧朋扣得" vs alias "欧鹏扣德") still hits.
            if trimmed.chars().count() >= 2 && trimmed.chars().all(annotator::is_cjk_ideograph) {
                let ann = annotator::annotate_term(annotator, trimmed, 2);
                for py in ann.candidates {
                    index_phonetic_key(
                        &mut phonetic_by_len,
                        &py,
                        &entry.term,
                        entry.priority,
                        entry.pinned,
                        &fuzzy,
                    );
                }
            }
        }
        for py in &entry.pinyins {
            index_phonetic_key(
                &mut phonetic_by_len,
                py,
                &entry.term,
                entry.priority,
                entry.pinned,
                &fuzzy,
            );
        }
    }

    aliases.sort_by(|a, b| {
        b.char_len
            .cmp(&a.char_len)
            .then_with(|| b.pinned.cmp(&a.pinned))
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.term.cmp(&b.term))
            .then_with(|| a.pattern.cmp(&b.pattern))
    });
    aliases.dedup_by(|a, b| a.pattern == b.pattern);

    for buckets in phonetic_by_len.values_mut() {
        for targets in buckets.values_mut() {
            targets.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.priority.cmp(&a.priority))
                    .then_with(|| a.term.cmp(&b.term))
            });
            targets.dedup_by(|a, b| a.term == b.term && a.exact_syllables == b.exact_syllables);
        }
    }

    VoiceCorrector {
        aliases,
        phonetic_by_len,
        fuzzy,
        common_word_min_freq,
    }
}

/// Returns `true` when the compiled corrector has no active rules.
pub fn is_empty(corrector: &VoiceCorrector) -> bool {
    corrector.aliases.is_empty() && corrector.phonetic_by_len.is_empty()
}

/// Applies deterministic L1 alias + L2 phonetic/fuzzy correction to `transcript`.
pub fn correct_transcript(
    corrector: &VoiceCorrector,
    static_dict: &Dictionary,
    annotator: &PinyinAnnotator,
    transcript: &str,
) -> CorrectionResult {
    if transcript.is_empty() || is_empty(corrector) {
        return CorrectionResult {
            text: transcript.to_string(),
            hits: Vec::new(),
        };
    }

    let mut hits = Vec::new();
    let segments = apply_alias_pass(&corrector.aliases, transcript, &mut hits);
    if corrector.phonetic_by_len.is_empty() {
        let text = segments.into_iter().map(|(_, s)| s).collect();
        return CorrectionResult { text, hits };
    }

    let mut out = String::with_capacity(transcript.len() + 16);
    for (locked, seg) in segments {
        if locked {
            out.push_str(&seg);
        } else {
            correct_unlocked_segment(corrector, static_dict, annotator, &seg, &mut out, &mut hits);
        }
    }
    CorrectionResult { text: out, hits }
}

/// L1 pass: greedily replaces longest explicit aliases and marks replaced spans
/// as `locked = true` so L2 never rewrites an explicit replacement.
fn apply_alias_pass(
    aliases: &[AliasRule],
    text: &str,
    hits: &mut Vec<CorrectionHit>,
) -> Vec<(bool, String)> {
    if aliases.is_empty() {
        return vec![(false, text.to_string())];
    }
    let chars: Vec<char> = text.chars().collect();
    let lower_chars: Vec<char> = chars.iter().map(|c| c.to_ascii_lowercase()).collect();
    let mut segs: Vec<(bool, String)> = Vec::new();
    let mut unlocked = String::new();
    let mut i = 0;

    while i < chars.len() {
        let mut matched: Option<(&AliasRule, usize)> = None;
        for rule in aliases {
            let end = i + rule.char_len;
            if end > chars.len() {
                continue;
            }
            let eq = if rule.is_ascii {
                ascii_word_boundary(&chars, i, end)
                    && slice_eq_str(&lower_chars[i..end], &rule.pattern_lower)
            } else {
                slice_eq_str(&chars[i..end], &rule.pattern)
            };
            if eq {
                matched = Some((rule, end));
                break;
            }
        }
        if let Some((rule, end)) = matched {
            if !unlocked.is_empty() {
                segs.push((false, std::mem::take(&mut unlocked)));
            }
            let from: String = chars[i..end].iter().collect();
            hits.push(CorrectionHit {
                from,
                to: rule.term.clone(),
                kind: MatchKind::Alias,
            });
            segs.push((true, rule.term.clone()));
            i = end;
        } else {
            unlocked.push(chars[i]);
            i += 1;
        }
    }
    if !unlocked.is_empty() {
        segs.push((false, unlocked));
    }
    segs
}

fn ascii_word_boundary(chars: &[char], start: usize, end: usize) -> bool {
    let left_ok = start == 0 || !chars[start - 1].is_ascii_alphanumeric();
    let right_ok = end == chars.len() || !chars[end].is_ascii_alphanumeric();
    left_ok && right_ok
}

fn slice_eq_str(slice: &[char], target: &str) -> bool {
    slice.iter().copied().eq(target.chars())
}
