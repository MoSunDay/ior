//! Zero-copy compiled character n-gram image (`IOGC` v1) backed by [`ByteStore`].
//!
//! Layout (all little-endian, 8-byte aligned sections, 100% safe Rust):
//! - Header (128 bytes): magic `b"IOGC"`, version `1`, flags (bit 0 = CJK
//!   direct bucket tables present), `total_raw`, `uni_count`, `bi_count`,
//!   `tri_count`, `order`, section offsets (`uni_off`, `bi_off`, `tri_off`,
//!   `cjk_bi_off`, `cjk_tri_off`), `header_hash` (FNV-1a of `header[0..112]` +
//!   total file length), and `source_fingerprint`.
//! - `unigrams`: `uni_count` sorted 8-byte `[char_u32, count_u32]` records.
//! - `bigrams`:  `bi_count` sorted 12-byte `[bi_key_u64, count_u32]` records.
//! - `trigrams`: `tri_count` sorted 12-byte `[tri_key_u64, count_u32]` records.
//! - Optional `cjk_bi_buckets` & `cjk_tri_buckets`: `20_993` `u32` range bounds
//!   over CJK Unified Ideographs (`U+4E00..=U+9FFF`), shrinking average lookup
//!   ranges from ~330k entries down to ~15 entries (4-step L1-cached search).

use std::cmp::Ordering;

use crate::byte_store::{fnv1a_64, pad_to_8, read_u32_le, read_u64_le, ByteStore};
use crate::lm::{bi_key, tri_key, GRAM_ORDER};

/// Magic header for compiled zero-copy language-model images.
pub const IOGC_MAGIC: &[u8; 4] = b"IOGC";

/// Current `IOGC` binary image format version.
pub const IOGC_VERSION: u32 = 1;

/// Fixed `IOGC` header size in bytes.
pub const IOGC_HEADER_SIZE: usize = 128;

/// Flag indicating optional CJK first-char range buckets are embedded.
pub const IOGC_FLAG_HAS_CJK_BUCKETS: u32 = 1 << 0;

/// Minimum combined bigram + trigram count before emitting CJK bucket tables.
const CJK_BUCKET_MIN_NGRAMS: usize = 1024;

const CJK_BASE: u32 = 0x4E00;
const CJK_LEN: usize = 0x5200; // 0x4E00..=0x9FFF (20_992 code points)
const CJK_BUCKET_SLOTS: usize = CJK_LEN + 1;
const CJK_BUCKET_BYTES: usize = CJK_BUCKET_SLOTS * 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct LmHeader {
    pub(crate) flags: u32,
    pub(crate) total_raw: u32,
    pub(crate) uni_count: usize,
    pub(crate) bi_count: usize,
    pub(crate) tri_count: usize,
    pub(crate) uni_off: usize,
    pub(crate) bi_off: usize,
    pub(crate) tri_off: usize,
    pub(crate) cjk_uni_off: usize,
    pub(crate) cjk_bi_off: usize,
    pub(crate) cjk_tri_off: usize,
    pub(crate) source_fingerprint: u64,
}

/// Immutable zero-copy language model image backed by [`ByteStore`].
#[derive(Debug)]
pub(crate) struct LmImage {
    store: ByteStore,
    pub(crate) header: LmHeader,
    pub(crate) ln_total_f64: f64,
}

impl LmImage {
    /// Validates and wraps an `IOGC` v1 [`ByteStore`] in O(1).
    pub(crate) fn from_store(store: ByteStore) -> Result<Self, String> {
        let bytes = store.as_slice();
        if bytes.len() < IOGC_HEADER_SIZE {
            return Err(format!(
                "IOGC image too small: {} bytes (need >= {IOGC_HEADER_SIZE})",
                bytes.len()
            ));
        }
        if bytes.get(0..4) != Some(IOGC_MAGIC.as_slice()) {
            return Err("bad IOGC magic".to_string());
        }
        let version = read_u32_le(bytes, 4).unwrap_or(0);
        if version != IOGC_VERSION {
            return Err(format!(
                "unsupported IOGC version {version} (expected {IOGC_VERSION})"
            ));
        }
        let order = read_u32_le(bytes, 28).unwrap_or(0);
        if order != u32::from(GRAM_ORDER) {
            return Err(format!(
                "unsupported IOGC order {order} (expected {GRAM_ORDER})"
            ));
        }
        let stored_hash = read_u64_le(bytes, 112).unwrap_or(0);
        let expected_hash = fnv1a_64(&bytes[0..112], bytes.len() as u64);
        if stored_hash != expected_hash {
            return Err("IOGC header checksum mismatch".to_string());
        }
        let header = parse_and_validate_header(bytes)?;
        let total_f64 = f64::from(header.total_raw).max(1.0);
        Ok(Self {
            store,
            ln_total_f64: total_f64.ln(),
            header,
        })
    }

    #[inline]
    pub(crate) fn is_external(&self) -> bool {
        self.store.is_external()
    }

    #[inline]
    pub(crate) fn advise_cold(&self) {
        self.store.advise_cold();
    }

    #[inline]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.store.as_slice()
    }

    #[inline]
    pub(crate) fn source_fingerprint(&self) -> u64 {
        self.header.source_fingerprint
    }

    #[inline]
    pub(crate) fn unigram(&self, ch: char) -> Option<u32> {
        let target = ch as u32;
        let bytes = self.store.as_slice();
        if self.header.cjk_uni_off != 0
            && target >= CJK_BASE
            && ((target - CJK_BASE) as usize) < CJK_LEN
        {
            let slot = (target - CJK_BASE) as usize;
            let count = read_u32_le(bytes, self.header.cjk_uni_off + slot * 4).unwrap_or(0);
            return (count != 0).then_some(count);
        }
        let base = self.header.uni_off;
        let mut lo = 0usize;
        let mut hi = self.header.uni_count;
        while lo < hi {
            let mid = lo + ((hi - lo) >> 1);
            let off = base + mid * 8;
            let k = read_u32_le(bytes, off)?;
            match k.cmp(&target) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return read_u32_le(bytes, off + 4),
            }
        }
        None
    }

    #[inline]
    pub(crate) fn bigram(&self, a: char, b: char) -> Option<u32> {
        let target = bi_key(a, b);
        let (lo, hi) = self.cjk_range(a, self.header.cjk_bi_off, self.header.bi_count);
        search_u64_table(self.store.as_slice(), self.header.bi_off, lo, hi, target)
    }

    #[inline]
    pub(crate) fn trigram(&self, a: char, b: char, c: char) -> Option<u32> {
        let target = tri_key(a, b, c);
        let (lo, hi) = self.cjk_range(a, self.header.cjk_tri_off, self.header.tri_count);
        search_u64_table(self.store.as_slice(), self.header.tri_off, lo, hi, target)
    }

    #[inline]
    fn cjk_range(&self, first: char, bucket_off: usize, count: usize) -> (usize, usize) {
        if self.header.flags & IOGC_FLAG_HAS_CJK_BUCKETS == 0 || bucket_off == 0 {
            return (0, count);
        }
        let code = first as u32;
        if code < CJK_BASE || (code - CJK_BASE) as usize >= CJK_LEN {
            return (0, count);
        }
        let slot = (code - CJK_BASE) as usize;
        let bytes = self.store.as_slice();
        let lo = (read_u32_le(bytes, bucket_off + slot * 4).unwrap_or(0) as usize).min(count);
        let hi = (read_u32_le(bytes, bucket_off + (slot + 1) * 4).unwrap_or(count as u32) as usize)
            .min(count);
        if lo <= hi {
            (lo, hi)
        } else {
            (0, count)
        }
    }
}

#[inline]
fn search_u64_table(
    bytes: &[u8],
    base: usize,
    mut lo: usize,
    mut hi: usize,
    target: u64,
) -> Option<u32> {
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1);
        let off = base + mid * 12;
        let k = read_u64_le(bytes, off)?;
        match k.cmp(&target) {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return read_u32_le(bytes, off + 8),
        }
    }
    None
}

fn parse_and_validate_header(bytes: &[u8]) -> Result<LmHeader, String> {
    let file_len = bytes.len();
    let flags = read_u32_le(bytes, 8).unwrap_or(0);
    let total_raw = read_u32_le(bytes, 12).unwrap_or(0);
    let uni_count = read_u32_le(bytes, 16).unwrap_or(0) as usize;
    let bi_count = read_u32_le(bytes, 20).unwrap_or(0) as usize;
    let tri_count = read_u32_le(bytes, 24).unwrap_or(0) as usize;
    let uni_off = checked_usize(read_u64_le(bytes, 32).unwrap_or(0))?;
    let bi_off = checked_usize(read_u64_le(bytes, 40).unwrap_or(0))?;
    let tri_off = checked_usize(read_u64_le(bytes, 48).unwrap_or(0))?;
    let cjk_bi_off = checked_usize(read_u64_le(bytes, 56).unwrap_or(0))?;
    let cjk_tri_off = checked_usize(read_u64_le(bytes, 64).unwrap_or(0))?;
    let cjk_uni_off = checked_usize(read_u64_le(bytes, 72).unwrap_or(0))?;
    let source_fingerprint = read_u64_le(bytes, 120).unwrap_or(0);

    let uni_bytes = uni_count
        .checked_mul(8)
        .ok_or_else(|| "IOGC unigram size overflow".to_string())?;
    let bi_bytes = bi_count
        .checked_mul(12)
        .ok_or_else(|| "IOGC bigram size overflow".to_string())?;
    let tri_bytes = tri_count
        .checked_mul(12)
        .ok_or_else(|| "IOGC trigram size overflow".to_string())?;

    check_section(file_len, uni_off, uni_bytes, "unigrams")?;
    check_section(file_len, bi_off, bi_bytes, "bigrams")?;
    check_section(file_len, tri_off, tri_bytes, "trigrams")?;
    if flags & IOGC_FLAG_HAS_CJK_BUCKETS != 0 {
        check_section(file_len, cjk_bi_off, CJK_BUCKET_BYTES, "cjk_bi_buckets")?;
        check_section(file_len, cjk_tri_off, CJK_BUCKET_BYTES, "cjk_tri_buckets")?;
        if cjk_uni_off != 0 {
            check_section(file_len, cjk_uni_off, CJK_LEN * 4, "cjk_uni_counts")?;
        }
    }

    Ok(LmHeader {
        flags,
        total_raw,
        uni_count,
        bi_count,
        tri_count,
        uni_off,
        bi_off,
        tri_off,
        cjk_uni_off,
        cjk_bi_off,
        cjk_tri_off,
        source_fingerprint,
    })
}

fn checked_usize(v: u64) -> Result<usize, String> {
    usize::try_from(v).map_err(|_| format!("IOGC offset {v} exceeds usize"))
}

fn check_section(file_len: usize, off: usize, len: usize, name: &str) -> Result<(), String> {
    let end = off
        .checked_add(len)
        .ok_or_else(|| format!("IOGC section {name} overflow"))?;
    if off < IOGC_HEADER_SIZE || end > file_len {
        return Err(format!(
            "IOGC section {name} [{off}..{end}) out of bounds ({file_len})"
        ));
    }
    Ok(())
}

/// Serializes strictly ascending n-gram tables into a contiguous `IOGC` v1
/// byte image suitable for `mmap` caching or in-memory wrapping.
pub(crate) fn build_lm_image_bytes(
    total_raw: u32,
    unigrams: &[(u32, u32)],
    bigrams: &[(u64, u32)],
    trigrams: &[(u64, u32)],
    source_fingerprint: u64,
) -> Result<Vec<u8>, String> {
    let uni_count =
        u32::try_from(unigrams.len()).map_err(|_| "IOGC unigram count exceeds u32".to_string())?;
    let bi_count =
        u32::try_from(bigrams.len()).map_err(|_| "IOGC bigram count exceeds u32".to_string())?;
    let tri_count =
        u32::try_from(trigrams.len()).map_err(|_| "IOGC trigram count exceeds u32".to_string())?;
    let emit_buckets = bigrams.len() + trigrams.len() >= CJK_BUCKET_MIN_NGRAMS;
    let extra = if emit_buckets {
        CJK_BUCKET_BYTES * 2 + CJK_LEN * 4 + 24
    } else {
        0
    };
    let est = IOGC_HEADER_SIZE
        + unigrams.len() * 8
        + bigrams.len() * 12
        + trigrams.len() * 12
        + extra
        + 32;
    let mut out = Vec::with_capacity(est);
    out.resize(IORC_ALIGN_HEADER, 0);

    let uni_off = out.len() as u64;
    for &(k, v) in unigrams {
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    pad_to_8(&mut out);

    let bi_off = out.len() as u64;
    for &(k, v) in bigrams {
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    pad_to_8(&mut out);

    let tri_off = out.len() as u64;
    for &(k, v) in trigrams {
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    pad_to_8(&mut out);

    let (flags, cjk_bi_off, cjk_tri_off, cjk_uni_off) = if emit_buckets {
        let boff = out.len() as u64;
        write_cjk_buckets(&mut out, bigrams, 21);
        pad_to_8(&mut out);
        let toff = out.len() as u64;
        write_cjk_buckets(&mut out, trigrams, 42);
        pad_to_8(&mut out);
        let uoff = out.len() as u64;
        write_cjk_uni_counts(&mut out, unigrams);
        pad_to_8(&mut out);
        (IOGC_FLAG_HAS_CJK_BUCKETS, boff, toff, uoff)
    } else {
        (0u32, 0u64, 0u64, 0u64)
    };

    out[0..4].copy_from_slice(IOGC_MAGIC);
    out[4..8].copy_from_slice(&IOGC_VERSION.to_le_bytes());
    out[8..12].copy_from_slice(&flags.to_le_bytes());
    out[12..16].copy_from_slice(&total_raw.to_le_bytes());
    out[16..20].copy_from_slice(&uni_count.to_le_bytes());
    out[20..24].copy_from_slice(&bi_count.to_le_bytes());
    out[24..28].copy_from_slice(&tri_count.to_le_bytes());
    out[28..32].copy_from_slice(&u32::from(GRAM_ORDER).to_le_bytes());
    out[32..40].copy_from_slice(&uni_off.to_le_bytes());
    out[40..48].copy_from_slice(&bi_off.to_le_bytes());
    out[48..56].copy_from_slice(&tri_off.to_le_bytes());
    out[56..64].copy_from_slice(&cjk_bi_off.to_le_bytes());
    out[64..72].copy_from_slice(&cjk_tri_off.to_le_bytes());
    out[72..80].copy_from_slice(&cjk_uni_off.to_le_bytes());
    let hash = fnv1a_64(&out[0..112], out.len() as u64);
    out[112..120].copy_from_slice(&hash.to_le_bytes());
    out[120..128].copy_from_slice(&source_fingerprint.to_le_bytes());
    Ok(out)
}

const IORC_ALIGN_HEADER: usize = IOGC_HEADER_SIZE;

fn write_cjk_uni_counts(out: &mut Vec<u8>, unigrams: &[(u32, u32)]) {
    let mut table = vec![0u32; CJK_LEN];
    for &(code, count) in unigrams {
        if code >= CJK_BASE && ((code - CJK_BASE) as usize) < CJK_LEN {
            table[(code - CJK_BASE) as usize] = count;
        }
    }
    for count in table {
        out.extend_from_slice(&count.to_le_bytes());
    }
}

fn write_cjk_buckets(out: &mut Vec<u8>, entries: &[(u64, u32)], shift: u32) {
    let mut cursor = 0usize;
    let total = entries.len();
    for offset in 0..=CJK_LEN {
        let boundary = CJK_BASE + offset as u32;
        while cursor < total && ((entries[cursor].0 >> shift) as u32) < boundary {
            cursor += 1;
        }
        out.extend_from_slice(&(cursor as u32).to_le_bytes());
    }
}
