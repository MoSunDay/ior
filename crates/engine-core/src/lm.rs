//! # `.gram` — character n-gram language model (P2/M2b)
//!
//! A `.gram` file holds character unigram/bigram/trigram counts distilled
//! from a pinyin→hanzi word list (`dict-tools train`). engine-core compiles it
//! into a zero-copy [`GramModel`] backed by [`ByteStore`] (`IOGC` v1 sorted
//! flat arrays + CJK direct range buckets) and [`crate::beam`] scores
//! whole-sentence candidates with **Stupid Backoff** — trigram → bigram →
//! unigram, fixed penalty [`BACKOFF_PENALTY`] = 0.4 per backoff level.

use std::sync::{Arc, OnceLock};

use crate::byte_store::ByteStore;
use crate::lm_format::{parse_gram, RawGram};
use crate::lm_image::{build_lm_image_bytes, LmImage};

/// Magic bytes at the start of every `.gram` file (matches dict-tools).
pub const GRAM_MAGIC: &[u8; 6] = b"IOGRAM";

/// `.gram` format version understood (and written) by this pair of crates.
pub const GRAM_VERSION: u8 = 1;

/// Model order: 3 = character trigram with bigram/unigram backoff.
pub const GRAM_ORDER: u8 = 3;

/// Stupid Backoff multiplier per backoff level (trigram→bigram→unigram).
pub const BACKOFF_PENALTY: f64 = 0.4;

/// `ln(BACKOFF_PENALTY)` precomputed to avoid calling `f64::ln` on every step.
const LN_BACKOFF_1: f64 = -0.916_290_731_874_155_1;

/// `ln(BACKOFF_PENALTY * BACKOFF_PENALTY)` precomputed.
const LN_BACKOFF_2: f64 = -1.832_581_463_748_310_2;

/// Pseudo-count credited to characters never seen in training, so unseen
/// hanzi score very low but finite (no `-inf`/NaN ever enters a beam).
const LN_OOV_COUNT: f64 = -std::f64::consts::LN_2; // ln(0.5)

const LN_LUT_MAX: usize = 4096;

static LN_SMALL: OnceLock<Box<[f64; LN_LUT_MAX + 1]>> = OnceLock::new();

#[inline]
pub(crate) fn ln_u32(n: u32) -> f64 {
    let idx = n as usize;
    if idx <= LN_LUT_MAX {
        let lut = LN_SMALL.get_or_init(|| {
            let mut tbl = Box::new([0.0_f64; LN_LUT_MAX + 1]);
            for (i, slot) in tbl.iter_mut().enumerate().skip(1) {
                *slot = (i as f64).ln();
            }
            tbl
        });
        lut[idx]
    } else {
        f64::from(n).ln()
    }
}

/// Pre-looked-up parent `(prev2, prev1)` context reused across all candidate
/// words expanding from one surviving beam state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LmContext {
    pub(crate) prev2: Option<char>,
    pub(crate) prev1: Option<char>,
    ln_ab: Option<f64>,
    ln_b: Option<f64>,
}

/// Bits occupied by one char code inside packed n-gram keys (21 = full
/// Unicode range).
const CHAR_BITS: u32 = 21;

/// Packs a char pair into a bigram table key.
#[inline]
pub(crate) fn bi_key(a: char, b: char) -> u64 {
    ((a as u64) << CHAR_BITS) | b as u64
}

/// Packs a char triple into a trigram table key.
#[inline]
pub(crate) fn tri_key(a: char, b: char, c: char) -> u64 {
    ((a as u64) << (2 * CHAR_BITS)) | ((b as u64) << CHAR_BITS) | c as u64
}

/// A parsed character-trigram model with Stupid Backoff scoring backed by a
/// zero-copy `IOGC` v1 image (`O(1)` `Clone` via `Arc`).
#[derive(Debug, Clone)]
pub struct GramModel {
    image: Arc<LmImage>,
}

/// Parses a `.gram` buffer (as written by `dict-tools train`) into a model.
pub fn from_gram_bytes(bytes: &[u8]) -> Result<GramModel, String> {
    let img_bytes = compile_gram_image(bytes, 0)?;
    from_image_store(ByteStore::from_vec(img_bytes))
}

/// Compiles a `.gram` buffer into a contiguous `IOGC` v1 image byte vector
/// ready for `mmap` caching on disk.
pub fn compile_gram_image(bytes: &[u8], source_fingerprint: u64) -> Result<Vec<u8>, String> {
    let RawGram {
        total,
        unigrams,
        bigrams,
        trigrams,
    } = parse_gram(bytes)?;
    build_lm_image_bytes(total, &unigrams, &bigrams, &trigrams, source_fingerprint)
}

/// Wraps a pre-compiled `IOGC` v1 [`ByteStore`] (for example an `mmap` cache)
/// in O(1) time with zero copies.
pub fn from_image_store(store: ByteStore) -> Result<GramModel, String> {
    let image = LmImage::from_store(store)?;
    Ok(GramModel {
        image: Arc::new(image),
    })
}

impl GramModel {
    /// Model order (always [`GRAM_ORDER`] for v1 files).
    pub fn order(&self) -> u8 {
        GRAM_ORDER
    }

    /// Distinct-key counts per section: `(unigrams, bigrams, trigrams)`.
    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.image.header.uni_count,
            self.image.header.bi_count,
            self.image.header.tri_count,
        )
    }

    /// Sum of all unigram counts (the header `total_weight`).
    pub fn total_weight(&self) -> u32 {
        self.image.header.total_raw
    }

    /// True when backed by an external [`ByteStore`] (such as OS `mmap`).
    pub fn is_external_backed(&self) -> bool {
        self.image.is_external()
    }

    /// Hints to the backing read-only mapping that pages are cold and can be
    /// reclaimed from process RSS until the next decode.
    pub fn advise_cold(&self) {
        self.image.advise_cold();
    }

    /// Returns the raw `IOGC` v1 image bytes for inspection or serialization.
    pub fn image_bytes(&self) -> &[u8] {
        self.image.as_bytes()
    }

    /// Returns the `source_fingerprint` recorded in the `IOGC` image header.
    pub fn source_fingerprint(&self) -> u64 {
        self.image.source_fingerprint()
    }

    /// Precomputes parent context denominators (`ln(c(prev2, prev1))` and
    /// `ln(c(prev1))`) once per surviving beam state for reuse across all
    /// outgoing lattice words.
    #[inline]
    pub(crate) fn prepare_ctx(&self, prev2: Option<char>, prev1: Option<char>) -> LmContext {
        let ln_ab = match (prev2, prev1) {
            (Some(a), Some(b)) => self.image.bigram(a, b).map(ln_u32),
            _ => None,
        };
        let ln_b = prev1.and_then(|b| self.image.unigram(b).map(ln_u32));
        LmContext {
            prev2,
            prev1,
            ln_ab,
            ln_b,
        }
    }

    /// Evaluates [`GramModel::logp`] reusing precomputed parent denominators.
    #[inline]
    pub(crate) fn logp_with_ctx(&self, ctx: LmContext, next: char) -> f64 {
        if let (Some(a), Some(b), Some(ln_ab)) = (ctx.prev2, ctx.prev1, ctx.ln_ab) {
            if let Some(abc) = self.image.trigram(a, b, next) {
                return ln_u32(abc) - ln_ab;
            }
        }
        if let (Some(b), Some(ln_b)) = (ctx.prev1, ctx.ln_b) {
            if let Some(bc) = self.image.bigram(b, next) {
                return LN_BACKOFF_1 + ln_u32(bc) - ln_b;
            }
        }
        let penalty = if ctx.prev1.is_some() {
            LN_BACKOFF_2
        } else {
            0.0
        };
        let ln_c = match self.image.unigram(next) {
            Some(seen) => ln_u32(seen),
            None => LN_OOV_COUNT,
        };
        penalty + ln_c - self.image.ln_total_f64
    }

    /// Evaluates `logp(prev1, Some(c0), c1)` reusing the word's precomputed
    /// backoff value `fallback_lp = logp(None, Some(c0), c1)` so trigram misses
    /// skip redundant bigram/unigram lookups.
    #[inline]
    pub(crate) fn logp_second_char(
        &self,
        prev1: Option<char>,
        c0: char,
        c1: char,
        fallback_lp: f64,
    ) -> f64 {
        if let Some(a) = prev1 {
            if let Some(abc) = self.image.trigram(a, c0, c1) {
                if let Some(ab) = self.image.bigram(a, c0) {
                    return ln_u32(abc) - ln_u32(ab);
                }
            }
        }
        fallback_lp
    }

    /// log S(next | prev2 prev1) under Stupid Backoff:
    ///
    /// - trigram `c(abc)/c(ab)` when the trigram and its context exist;
    /// - else `0.4 · c(bc)/c(b)` when the bigram and its context exist;
    /// - else `0.4² · c(c)/N` (the leading `0.4`s are skipped only when
    ///   the context itself is absent, i.e. at sentence start).
    ///
    /// Unseen characters score `0.4^k · OOV_COUNT/N` — low but finite.
    #[inline]
    pub fn logp(&self, prev2: Option<char>, prev1: Option<char>, next: char) -> f64 {
        if let (Some(a), Some(b)) = (prev2, prev1) {
            if let Some(abc) = self.image.trigram(a, b, next) {
                if let Some(ab) = self.image.bigram(a, b) {
                    return ln_u32(abc) - ln_u32(ab);
                }
            }
        }
        if let Some(b) = prev1 {
            if let Some(bc) = self.image.bigram(b, next) {
                if let Some(b_count) = self.image.unigram(b) {
                    return LN_BACKOFF_1 + ln_u32(bc) - ln_u32(b_count);
                }
            }
        }
        let penalty = if prev1.is_some() { LN_BACKOFF_2 } else { 0.0 };
        let ln_c = match self.image.unigram(next) {
            Some(seen) => ln_u32(seen),
            None => LN_OOV_COUNT,
        };
        penalty + ln_c - self.image.ln_total_f64
    }

    /// Total log score of a whole hanzi string under [`GramModel::logp`].
    pub fn sequence_logp(&self, text: &str) -> f64 {
        let mut total = 0.0;
        let (mut prev2, mut prev1) = (None, None);
        for c in text.chars() {
            total += self.logp(prev2, prev1, c);
            prev2 = prev1;
            prev1 = Some(c);
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gram_bytes(unigrams: &[(&str, u32)], bigrams: &[(&str, u32)]) -> Vec<u8> {
        let mut sorted: Vec<(&str, u32)> = unigrams.to_vec();
        sorted.sort_unstable();
        let mut out = Vec::new();
        out.extend_from_slice(GRAM_MAGIC);
        out.push(GRAM_VERSION);
        out.push(GRAM_ORDER);
        out.extend_from_slice(&(unigrams.len() as u32).to_le_bytes());
        out.extend_from_slice(&(bigrams.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        let total: u32 = unigrams.iter().map(|&(_, c)| c).sum();
        out.extend_from_slice(&total.to_le_bytes());
        for (key, _) in &sorted {
            out.push(key.len() as u8);
            out.extend_from_slice(key.as_bytes());
        }
        for (_, count) in &sorted {
            out.push(*count as u8);
        }
        for (key, count) in bigrams {
            out.push(key.len() as u8);
            out.extend_from_slice(key.as_bytes());
            out.push(*count as u8);
        }
        out
    }

    #[test]
    fn parses_and_counts_a_minimal_model() {
        let bytes = gram_bytes(&[("你", 8), ("好", 8), ("金", 3)], &[("你好", 8)]);
        let model = from_gram_bytes(&bytes).unwrap();
        assert_eq!(model.order(), 3);
        assert_eq!(model.counts(), (3, 1, 0));
        assert_eq!(model.total_weight(), 19);
    }

    #[test]
    fn backoff_levels_order_sensibly() {
        let bytes = gram_bytes(&[("今", 10), ("天", 30), ("气", 5)], &[("今天", 8)]);
        let model = from_gram_bytes(&bytes).unwrap();
        let start = model.logp(None, None, '天');
        assert!((start - (30.0_f64 / 45.0).ln()).abs() < 1e-12);
        let bigram = model.logp(None, Some('今'), '天');
        assert!((bigram - (0.4_f64 * 0.8).ln()).abs() < 1e-12);
        let backed = model.logp(None, Some('天'), '天');
        assert!((backed - (0.16_f64 * 30.0_f64 / 45.0).ln()).abs() < 1e-12);
        let oov = model.logp(None, Some('天'), '错');
        assert!(oov < backed && oov.is_finite());
        let first = model.logp(None, None, '今');
        let seq = model.sequence_logp("今天天");
        assert!((seq - (first + bigram + backed)).abs() < 1e-12);
    }

    #[test]
    fn empty_model_scores_finite() {
        let bytes = gram_bytes(&[], &[]);
        let model = from_gram_bytes(&bytes).unwrap();
        assert_eq!(model.counts(), (0, 0, 0));
        assert_eq!(model.total_weight(), 0);
        assert!(model.sequence_logp("你好").is_finite());
    }

    #[test]
    fn trigram_level_beats_backoff_levels() {
        let mut out = gram_bytes(&[("今", 10), ("天", 30)], &[("今天", 8)]);
        out[16] = 1;
        out.push("今天天".len() as u8);
        out.extend_from_slice("今天天".as_bytes());
        out.push(2);
        let model = from_gram_bytes(&out).unwrap();
        assert_eq!(model.counts(), (2, 1, 1));
        let tri = model.logp(Some('今'), Some('天'), '天');
        assert!((tri - (2.0_f64 / 8.0).ln()).abs() < 1e-12);
        let back = model.logp(Some('天'), Some('天'), '天');
        assert!((back - (0.16_f64 * 30.0 / 40.0).ln()).abs() < 1e-12);
    }

    #[test]
    fn iogc_buckets_match_exact_logp_and_clone_in_o1() {
        // Build >= 1024 bigrams to exercise the CJK direct bucket index path.
        let mut unis = Vec::new();
        let mut bis = Vec::new();
        let mut tris = Vec::new();
        let base_chars: Vec<char> = (0..40u32)
            .map(|i| char::from_u32(0x4E00 + i * 7).unwrap())
            .collect();
        for &c in &base_chars {
            unis.push((c as u32, 100));
        }
        for &a in &base_chars {
            for &b in &base_chars {
                bis.push((bi_key(a, b), 20));
            }
        }
        tris.push((tri_key(base_chars[0], base_chars[1], base_chars[2]), 5));
        unis.sort_unstable();
        bis.sort_unstable();
        tris.sort_unstable();
        let total_raw = (base_chars.len() as u32) * 100;
        let img = build_lm_image_bytes(total_raw, &unis, &bis, &tris, 0x1234_5678).unwrap();
        let m1 = from_image_store(ByteStore::from_vec(img.clone())).unwrap();
        let m2 = m1.clone();
        assert_eq!(m1.image_bytes().as_ptr(), m2.image_bytes().as_ptr());
        assert_eq!(m1.source_fingerprint(), 0x1234_5678);
        assert_eq!(m1.counts(), (40, 1600, 1));
        let tri = m1.logp(Some(base_chars[0]), Some(base_chars[1]), base_chars[2]);
        assert!((tri - (5.0_f64 / 20.0).ln()).abs() < 1e-12);
        let bi = m1.logp(None, Some(base_chars[3]), base_chars[4]);
        assert!((bi - (0.4_f64 * 20.0 / 100.0).ln()).abs() < 1e-12);
        // Fast context & second-char helpers must match exact `logp`.
        let ctx = m1.prepare_ctx(Some(base_chars[0]), Some(base_chars[1]));
        assert!((m1.logp_with_ctx(ctx, base_chars[2]) - tri).abs() < 1e-12);
        let fb = m1.logp(None, Some(base_chars[1]), base_chars[2]);
        assert!(
            (m1.logp_second_char(Some(base_chars[0]), base_chars[1], base_chars[2], fb) - tri)
                .abs()
                < 1e-12
        );
        assert!((m1.logp_second_char(None, base_chars[1], base_chars[2], fb) - fb).abs() < 1e-12);
        for n in [1u32, 2, 17, 4096, 4097, 100_000] {
            assert!((ln_u32(n) - f64::from(n).ln()).abs() < 1e-15);
        }
        // Corrupted checksum must fail cleanly.
        let mut bad = img;
        bad[112] ^= 0xaa;
        assert!(from_image_store(ByteStore::from_vec(bad)).is_err());
    }
}
