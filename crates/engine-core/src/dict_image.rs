//! Zero-copy compiled dictionary image (`IORC` v2) backed by [`ByteStore`].
//!
//! Layout (all little-endian, 8-byte section aligned, 100% safe Rust):
//! - Header (128 bytes): magic `b"IORC"`, version `2`, flags, `key_count`,
//!   `val_count`, `block_count`, `total_freq`, section offsets (`dir2`,
//!   `block_offs`, `blocks`, optional `init_index` and `pref_index`),
//!   `header_hash` (FNV-1a of `header[0..112]` + file length), and
//!   `source_fingerprint`.
//! - `dir2`: 731 `u32` block bounds over monotonic 2-byte prefix buckets.
//! - `block_offs`: `(block_count + 1)` `u32` byte offsets into `blocks`.
//! - `blocks`: 32-key front-coded restart blocks with inline compact values.

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::byte_store::{fnv1a_64, read_u32_le, read_u64_le, ByteStore};
use crate::dict_v2::{
    block_anchor_key, decode_val_group, entry_in_block, find_val_off_in_block, prefix_bucket,
    read_varint, skip_val_group, top_val_at, val_off_in_block, BLOCK_KEYS, BLOCK_MASK, BLOCK_SHIFT,
    DIR2_BUCKETS, DIR2_BYTES,
};
pub use crate::dict_v2::{
    DictBlockIter, DictEntries, IORC_FLAG_HAS_INDEXES, IORC_HEADER_SIZE, IORC_MAGIC, IORC_VERSION,
};
use crate::prefix_index::{InitialsIndex, PrefixIndex};

/// Parsed `IORC` v2 header offsets validated once at load time in O(1).
#[derive(Debug, Clone, Copy)]
pub(crate) struct DictHeader {
    pub(crate) flags: u32,
    pub(crate) key_count: usize,
    pub(crate) val_count: usize,
    pub(crate) block_count: usize,
    pub(crate) total_freq: u64,
    pub(crate) dir2_off: usize,
    pub(crate) block_offs_off: usize,
    pub(crate) blocks_off: usize,
    pub(crate) blocks_len: usize,
    pub(crate) init_index_off: usize,
    pub(crate) init_index_len: usize,
    pub(crate) pref_index_off: usize,
    pub(crate) pref_index_len: usize,
    pub(crate) source_fingerprint: u64,
}

/// Immutable zero-copy dictionary image plus optional lazy secondary indexes
/// (for images built without embedded index sections).
#[derive(Debug)]
pub(crate) struct DictImage {
    store: ByteStore,
    pub(crate) header: DictHeader,
    pub(crate) initials: OnceLock<InitialsIndex>,
    pub(crate) prefix_keys: OnceLock<PrefixIndex>,
}

impl DictImage {
    /// Validates and wraps a [`ByteStore`] containing an `IORC` v2 image in O(1).
    pub(crate) fn from_store(store: ByteStore) -> Result<Self, String> {
        let bytes = store.as_slice();
        if bytes.len() < IORC_HEADER_SIZE {
            return Err(format!(
                "IORC image too small: {} bytes (need >= {IORC_HEADER_SIZE})",
                bytes.len()
            ));
        }
        if bytes.get(0..4) != Some(IORC_MAGIC.as_slice()) {
            return Err("bad IORC magic".to_string());
        }
        let version = read_u32_le(bytes, 4).unwrap_or(0);
        if version != IORC_VERSION {
            return Err(format!(
                "unsupported IORC version {version} (expected {IORC_VERSION})"
            ));
        }
        let stored_hash = read_u64_le(bytes, 112).unwrap_or(0);
        let expected_hash = fnv1a_64(&bytes[0..112], bytes.len() as u64);
        if stored_hash != expected_hash {
            return Err("IORC header checksum mismatch".to_string());
        }
        let header = parse_and_validate_header(bytes)?;
        Ok(Self {
            store,
            header,
            initials: OnceLock::new(),
            prefix_keys: OnceLock::new(),
        })
    }

    #[inline]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.store.as_slice()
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
    pub(crate) fn key_count(&self) -> usize {
        self.header.key_count
    }

    #[inline]
    pub(crate) fn val_count(&self) -> usize {
        self.header.val_count
    }

    #[inline]
    pub(crate) fn total_freq(&self) -> u64 {
        self.header.total_freq.max(1)
    }

    #[inline]
    pub(crate) fn source_fingerprint(&self) -> u64 {
        self.header.source_fingerprint
    }

    #[inline]
    pub(crate) fn has_embedded_indexes(&self) -> bool {
        self.header.flags & IORC_FLAG_HAS_INDEXES != 0
    }

    #[inline]
    pub(crate) fn init_index_bytes(&self) -> Option<&[u8]> {
        if !self.has_embedded_indexes() {
            return None;
        }
        let s = self.header.init_index_off;
        let e = s + self.header.init_index_len;
        self.store.as_slice().get(s..e)
    }

    #[inline]
    pub(crate) fn pref_index_bytes(&self) -> Option<&[u8]> {
        if !self.has_embedded_indexes() {
            return None;
        }
        let s = self.header.pref_index_off;
        let e = s + self.header.pref_index_len;
        self.store.as_slice().get(s..e)
    }

    #[inline]
    fn block_slice(&self, block_idx: usize) -> &[u8] {
        if block_idx >= self.header.block_count {
            return &[];
        }
        let bytes = self.store.as_slice();
        let off = self.header.block_offs_off + block_idx * 4;
        let s = read_u32_le(bytes, off).unwrap_or(0) as usize;
        let e = read_u32_le(bytes, off + 4).unwrap_or(0) as usize;
        let base = self.header.blocks_off;
        let end_lim = base + self.header.blocks_len;
        let bs = base.saturating_add(s);
        let be = base.saturating_add(e);
        if bs <= be && be <= end_lim {
            &bytes[bs..be]
        } else {
            &[]
        }
    }

    /// Narrows via 2-byte prefix directory, binary-searches block anchor keys,
    /// then scans at most 32 inline entries (zero heap allocations).
    fn find_block_and_val_off(&self, query: &[u8]) -> Option<(&[u8], usize)> {
        if self.header.block_count == 0 {
            return None;
        }
        let bytes = self.store.as_slice();
        let b = prefix_bucket(query);
        let raw_lo = read_u32_le(bytes, self.header.dir2_off + b * 4).unwrap_or(0) as usize;
        let raw_hi = read_u32_le(bytes, self.header.dir2_off + (b + 1) * 4)
            .unwrap_or(self.header.block_count as u32) as usize;
        let mut lo = raw_lo.saturating_sub(1);
        let mut hi = raw_hi.min(self.header.block_count);
        if lo >= hi {
            return None;
        }
        // Find the last block in `[lo..hi)` whose anchor key is `<= query`.
        while lo + 1 < hi {
            let mid = lo + ((hi - lo) >> 1);
            let anchor = block_anchor_key(self.block_slice(mid));
            match anchor.cmp(query) {
                Ordering::Greater => hi = mid,
                Ordering::Less | Ordering::Equal => lo = mid,
            }
        }
        let block = self.block_slice(lo);
        let val_off = find_val_off_in_block(block, query)?;
        Some((block, val_off))
    }

    /// Zero-allocation exact key lookup returning an iterator over `(hanzi, freq)`.
    #[inline]
    pub(crate) fn lookup_entries(&self, query: &[u8]) -> Option<DictEntries<'_>> {
        let (block, val_off) = self.find_block_and_val_off(query)?;
        Some(decode_val_group(block, val_off))
    }

    /// Zero-allocation exact key lookup returning only the top `(hanzi, freq)`.
    #[inline]
    pub(crate) fn lookup_top(&self, query: &[u8]) -> Option<(&str, u32)> {
        let (block, val_off) = self.find_block_and_val_off(query)?;
        top_val_at(block, val_off)
    }

    /// Reconstructs the canonical key string for `key_idx`.
    #[inline]
    pub(crate) fn key_string(&self, key_idx: usize) -> String {
        if key_idx >= self.header.key_count {
            return String::new();
        }
        let block = self.block_slice(key_idx >> BLOCK_SHIFT);
        entry_in_block(block, key_idx & BLOCK_MASK)
            .map(|(k, _)| k)
            .unwrap_or_default()
    }

    /// Decodes `(key, top_hanzi, top_freq)` for `key_idx` in a single block pass.
    #[inline]
    pub(crate) fn key_and_top_entry(&self, key_idx: usize) -> Option<(String, &str, u32)> {
        if key_idx >= self.header.key_count {
            return None;
        }
        let block = self.block_slice(key_idx >> BLOCK_SHIFT);
        let (key, val_off) = entry_in_block(block, key_idx & BLOCK_MASK)?;
        let (hanzi, freq) = top_val_at(block, val_off)?;
        Some((key, hanzi, freq))
    }

    /// Decodes only the top `(hanzi, freq)` for `key_idx` without reconstructing the key.
    #[inline]
    pub(crate) fn top_entry_for_key(&self, key_idx: usize) -> Option<(&str, u32)> {
        if key_idx >= self.header.key_count {
            return None;
        }
        let block = self.block_slice(key_idx >> BLOCK_SHIFT);
        let val_off = val_off_in_block(block, key_idx & BLOCK_MASK)?;
        top_val_at(block, val_off)
    }

    /// Linear O(N) sequential iterator over all `(key, DictEntries)` across all blocks.
    pub(crate) fn iter_entries(&self) -> DictBlockIter<'_> {
        let bytes = self.store.as_slice();
        let blocks =
            &bytes[self.header.blocks_off..self.header.blocks_off + self.header.blocks_len];
        let offs_len = (self.header.block_count + 1) * 4;
        let block_offs = &bytes[self.header.block_offs_off..self.header.block_offs_off + offs_len];
        DictBlockIter::new(blocks, block_offs, self.header.block_count)
    }

    /// Zero-per-key-allocation linear scan over all keys and their top entries
    /// (used by embedded & lazy secondary index builders).
    pub(crate) fn for_each_key(&self, mut f: impl FnMut(usize, &[u8], Option<(&str, u32)>)) {
        let mut key_buf: Vec<u8> = Vec::with_capacity(64);
        let mut key_idx = 0usize;
        for blk in 0..self.header.block_count {
            let block = self.block_slice(blk);
            let mut pos = 0usize;
            key_buf.clear();
            for in_blk in 0..BLOCK_KEYS {
                if pos >= block.len() || key_idx >= self.header.key_count {
                    break;
                }
                let (shared, suf_len) = if in_blk == 0 {
                    let Some(l) = read_varint(block, &mut pos) else {
                        break;
                    };
                    (0usize, l as usize)
                } else {
                    let (Some(sh), Some(sl)) =
                        (read_varint(block, &mut pos), read_varint(block, &mut pos))
                    else {
                        break;
                    };
                    (sh as usize, sl as usize)
                };
                let Some(suf_end) = pos.checked_add(suf_len) else {
                    break;
                };
                let Some(suf) = block.get(pos..suf_end) else {
                    break;
                };
                pos = suf_end;
                if shared > key_buf.len() {
                    break;
                }
                key_buf.truncate(shared);
                key_buf.extend_from_slice(suf);
                let top = top_val_at(block, pos);
                f(key_idx, &key_buf, top);
                key_idx += 1;
                if !skip_val_group(block, &mut pos) {
                    break;
                }
            }
        }
    }
}

fn parse_and_validate_header(bytes: &[u8]) -> Result<DictHeader, String> {
    let file_len = bytes.len();
    let flags = read_u32_le(bytes, 8).unwrap_or(0);
    let key_count = read_u32_le(bytes, 12).unwrap_or(0) as usize;
    let val_count = read_u32_le(bytes, 16).unwrap_or(0) as usize;
    let block_count = read_u32_le(bytes, 20).unwrap_or(0) as usize;
    let total_freq = read_u64_le(bytes, 24).unwrap_or(0);
    let dir2_off = checked_usize(read_u64_le(bytes, 32).unwrap_or(0))?;
    let block_offs_off = checked_usize(read_u64_le(bytes, 40).unwrap_or(0))?;
    let blocks_off = checked_usize(read_u64_le(bytes, 48).unwrap_or(0))?;
    let blocks_len = checked_usize(read_u64_le(bytes, 56).unwrap_or(0))?;
    let init_index_off = checked_usize(read_u64_le(bytes, 80).unwrap_or(0))?;
    let init_index_len = checked_usize(read_u64_le(bytes, 88).unwrap_or(0))?;
    let pref_index_off = checked_usize(read_u64_le(bytes, 96).unwrap_or(0))?;
    let pref_index_len = checked_usize(read_u64_le(bytes, 104).unwrap_or(0))?;
    let source_fingerprint = read_u64_le(bytes, 120).unwrap_or(0);

    let expected_blocks = key_count.div_ceil(BLOCK_KEYS);
    if block_count != expected_blocks {
        return Err(format!(
            "IORC block_count {block_count} != expected {expected_blocks}"
        ));
    }
    let block_offs_bytes = block_count
        .checked_add(1)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "IORC block_offs size overflow".to_string())?;
    check_section(file_len, dir2_off, DIR2_BYTES, "dir2")?;
    check_section(file_len, block_offs_off, block_offs_bytes, "block_offs")?;
    check_section(file_len, blocks_off, blocks_len, "blocks")?;
    if flags & IORC_FLAG_HAS_INDEXES != 0 {
        check_section(file_len, init_index_off, init_index_len, "init_index")?;
        check_section(file_len, pref_index_off, pref_index_len, "pref_index")?;
    }
    if u32::try_from(blocks_len).is_err() {
        return Err("IORC blocks section exceeds 4 GiB u32 range".to_string());
    }
    let dir_first = read_u32_le(bytes, dir2_off).unwrap_or(u32::MAX) as usize;
    let dir_last = read_u32_le(bytes, dir2_off + DIR2_BUCKETS * 4).unwrap_or(u32::MAX) as usize;
    let sent_blk =
        read_u32_le(bytes, block_offs_off + block_count * 4).unwrap_or(u32::MAX) as usize;
    if dir_first != 0 || dir_last != block_count || sent_blk != blocks_len {
        return Err("IORC v2 sentinel mismatch".to_string());
    }

    Ok(DictHeader {
        flags,
        key_count,
        val_count,
        block_count,
        total_freq,
        dir2_off,
        block_offs_off,
        blocks_off,
        blocks_len,
        init_index_off,
        init_index_len,
        pref_index_off,
        pref_index_len,
        source_fingerprint,
    })
}

fn checked_usize(v: u64) -> Result<usize, String> {
    usize::try_from(v).map_err(|_| format!("IORC offset {v} exceeds usize"))
}

fn check_section(file_len: usize, off: usize, len: usize, name: &str) -> Result<(), String> {
    let end = off
        .checked_add(len)
        .ok_or_else(|| format!("IORC section {name} overflow"))?;
    if off < IORC_HEADER_SIZE || end > file_len {
        return Err(format!(
            "IORC section {name} [{off}..{end}) out of bounds ({file_len})"
        ));
    }
    Ok(())
}
