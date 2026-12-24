//! Compact `IORC` v2 block codec and zero-allocation lookup primitives
//! (100% safe Rust, zero `class`, little-endian).
//!
//! Each block packs up to `BLOCK_KEYS` (`32`) strictly sorted canonical keys:
//! - Entry `0` (anchor key): `[key_len: varint][key_bytes]` (allows O(1)
//!   binary search over block anchors without scanning block interiors).
//! - Entries `1..31`: `[shared_len: varint][suffix_len: varint][suffix_bytes]`.
//! - Immediately following each key is its inline value group:
//!   - Single value with `hanzi.len() < 255` (94.6% of real dictionary keys):
//!     `[hanzi_len: u8][hanzi_bytes][freq: varint]` (1-byte total header!).
//!   - General / multi-value (`tag == 0xFF`):
//!     `[0xFF][val_count: varint]` followed by `val_count` records of
//!     `[hanzi_len: varint][hanzi_bytes][freq: varint]`.

use std::cmp::Ordering;

use crate::byte_store::read_u32_le;

/// Magic header for compiled zero-copy dictionary images.
pub const IORC_MAGIC: &[u8; 4] = b"IORC";

/// Current `IORC` binary image format version (v2 compact front-coded blocks).
pub const IORC_VERSION: u32 = 2;

/// Fixed `IORC` v2 header size in bytes.
pub const IORC_HEADER_SIZE: usize = 128;

/// Header flag indicating embedded initials + prefix index sections are present.
pub const IORC_FLAG_HAS_INDEXES: u32 = 1 << 0;

/// Number of sorted keys packed per restart block (`32 = 1 << 5`).
pub(crate) const BLOCK_KEYS: usize = 32;
pub(crate) const BLOCK_SHIFT: usize = 5;
pub(crate) const BLOCK_MASK: usize = BLOCK_KEYS - 1;

/// Monotonic 2-byte prefix directory size:
/// - bucket `0`: keys starting with byte `< 'a'` (empty, `'`, digits, etc.);
/// - buckets `1..=728`: `b0 in 'a'..='z'` × `28` buckets for `b1` (`< 'a'`, `'a'..='z'`, `> 'z'`);
/// - bucket `729`: keys starting with byte `> 'z'`.
pub(crate) const DIR2_BUCKETS: usize = 1 + 26 * 28 + 1;
pub(crate) const DIR2_SLOTS: usize = DIR2_BUCKETS + 1;
pub(crate) const DIR2_BYTES: usize = DIR2_SLOTS * 4;

/// Lead byte signaling a general multi-value (or `>= 255`-byte hanzi) group.
pub(crate) const MULTI_VAL_TAG: u8 = 0xFF;

/// Monotonically non-decreasing 2-byte prefix bucket in `0..DIR2_BUCKETS`.
#[inline]
pub(crate) fn prefix_bucket(key: &[u8]) -> usize {
    let Some(&b0) = key.first() else {
        return 0;
    };
    if b0 < b'a' {
        return 0;
    }
    if b0 > b'z' {
        return DIR2_BUCKETS - 1;
    }
    let c1 = match key.get(1).copied() {
        None => 0,
        Some(b1) if b1 < b'a' => 0,
        Some(b1) if b1 <= b'z' => usize::from(b1 - b'a') + 1,
        Some(_) => 27,
    };
    1 + usize::from(b0 - b'a') * 28 + c1
}

/// Decodes one unsigned LEB128 varint from `bytes[*pos..]`, advancing `*pos`.
#[inline]
pub(crate) fn read_varint(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        let &byte = bytes.get(*pos)?;
        *pos += 1;
        let low = u32::from(byte & 0x7f);
        if shift >= 32 || (shift == 28 && low > 0x0f) {
            return None;
        }
        result |= low << shift;
        if byte & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
    }
}

/// Reads `(shared_len, suffix_slice)` for entry `idx` inside a front-coded block.
#[inline]
pub(crate) fn read_key_delta<'a>(
    block: &'a [u8],
    pos: &mut usize,
    idx: usize,
) -> Option<(usize, &'a [u8])> {
    let (shared, suf_len) = if idx == 0 {
        (0usize, read_varint(block, pos)? as usize)
    } else {
        (
            read_varint(block, pos)? as usize,
            read_varint(block, pos)? as usize,
        )
    };
    let end = pos.checked_add(suf_len)?;
    let suf = block.get(*pos..end)?;
    *pos = end;
    Some((shared, suf))
}

/// Zero-allocation iterator over `(hanzi, freq)` entries for a single key
/// stored inline inside an `IORC` v2 block.
#[derive(Debug, Clone)]
pub struct DictEntries<'a> {
    bytes: &'a [u8],
    pos: usize,
    remaining: usize,
    single_len: Option<usize>,
}

impl<'a> DictEntries<'a> {
    pub(crate) fn empty() -> Self {
        Self {
            bytes: &[],
            pos: 0,
            remaining: 0,
            single_len: None,
        }
    }
}

impl<'a> Iterator for DictEntries<'a> {
    type Item = (&'a str, u32);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let h_len = match self.single_len.take() {
            Some(len) => len,
            None => read_varint(self.bytes, &mut self.pos)? as usize,
        };
        let end = self.pos.checked_add(h_len)?;
        let raw = self.bytes.get(self.pos..end)?;
        self.pos = end;
        let freq = read_varint(self.bytes, &mut self.pos)?;
        let hanzi = std::str::from_utf8(raw).unwrap_or("");
        Some((hanzi, freq))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for DictEntries<'_> {}

/// Decodes a value group starting at `off` inside `block` into [`DictEntries`].
#[inline]
pub(crate) fn decode_val_group(block: &[u8], off: usize) -> DictEntries<'_> {
    let Some(&tag) = block.get(off) else {
        return DictEntries::empty();
    };
    let mut pos = off + 1;
    let (remaining, single_len) = if tag != MULTI_VAL_TAG {
        (1, Some(usize::from(tag)))
    } else {
        (read_varint(block, &mut pos).unwrap_or(0) as usize, None)
    };
    DictEntries {
        bytes: block,
        pos,
        remaining,
        single_len,
    }
}

/// Fast-path top `(hanzi, freq)` decode at value group offset `off`.
#[inline]
pub(crate) fn top_val_at(block: &[u8], off: usize) -> Option<(&str, u32)> {
    let &tag = block.get(off)?;
    let mut pos = off + 1;
    let h_len = if tag != MULTI_VAL_TAG {
        usize::from(tag)
    } else {
        let count = read_varint(block, &mut pos)?;
        if count == 0 {
            return None;
        }
        read_varint(block, &mut pos)? as usize
    };
    let end = pos.checked_add(h_len)?;
    let raw = block.get(pos..end)?;
    pos = end;
    let freq = read_varint(block, &mut pos)?;
    Some((std::str::from_utf8(raw).unwrap_or(""), freq))
}

/// Advances `*pos` past one inline value group.
#[inline]
pub(crate) fn skip_val_group(block: &[u8], pos: &mut usize) -> bool {
    let Some(&tag) = block.get(*pos) else {
        return false;
    };
    *pos += 1;
    if tag != MULTI_VAL_TAG {
        return advance_bytes(block, pos, usize::from(tag)) && read_varint(block, pos).is_some();
    }
    let Some(count) = read_varint(block, pos) else {
        return false;
    };
    for _ in 0..count {
        let Some(h_len) = read_varint(block, pos) else {
            return false;
        };
        if !advance_bytes(block, pos, h_len as usize) || read_varint(block, pos).is_none() {
            return false;
        }
    }
    true
}

#[inline]
fn advance_bytes(block: &[u8], pos: &mut usize, len: usize) -> bool {
    let Some(next) = pos.checked_add(len) else {
        return false;
    };
    if next > block.len() {
        return false;
    }
    *pos = next;
    true
}

/// O(1) slice of entry 0's anchor key at the start of `block`.
#[inline]
pub(crate) fn block_anchor_key(block: &[u8]) -> &[u8] {
    let mut pos = 0usize;
    let Some(len) = read_varint(block, &mut pos) else {
        return &[];
    };
    let end = pos.saturating_add(len as usize);
    block.get(pos..end).unwrap_or(&[])
}

/// Scans `block` (<= 32 sorted keys) with zero heap allocations for keys `<= 256`
/// bytes and returns the byte offset of `query`'s inline value group if present.
pub(crate) fn find_val_off_in_block(block: &[u8], query: &[u8]) -> Option<usize> {
    let mut pos = 0usize;
    let mut stack = [0u8; 256];
    let mut cur_len = 0usize;
    let mut spill: Vec<u8> = Vec::new();

    for idx in 0..BLOCK_KEYS {
        if pos >= block.len() {
            break;
        }
        let (shared, suf) = read_key_delta(block, &mut pos, idx)?;
        let next_len = shared.checked_add(suf.len())?;
        let cur: &[u8] = if spill.is_empty() && next_len <= stack.len() {
            if shared > cur_len {
                return None;
            }
            stack[shared..next_len].copy_from_slice(suf);
            cur_len = next_len;
            &stack[..cur_len]
        } else {
            if spill.is_empty() {
                spill.extend_from_slice(&stack[..cur_len]);
            }
            if shared > spill.len() {
                return None;
            }
            spill.truncate(shared);
            spill.extend_from_slice(suf);
            &spill
        };
        match cur.cmp(query) {
            Ordering::Equal => return Some(pos),
            Ordering::Greater => return None,
            Ordering::Less => {
                if !skip_val_group(block, &mut pos) {
                    return None;
                }
            }
        }
    }
    None
}

/// Decodes entry `target` (`0..32`) returning its reconstructed key string and
/// value-group byte offset inside `block`.
pub(crate) fn entry_in_block(block: &[u8], target: usize) -> Option<(String, usize)> {
    let mut pos = 0usize;
    let mut key_buf: Vec<u8> = Vec::with_capacity(32);
    for idx in 0..=target {
        let (shared, suf) = read_key_delta(block, &mut pos, idx)?;
        if shared > key_buf.len() {
            return None;
        }
        key_buf.truncate(shared);
        key_buf.extend_from_slice(suf);
        if idx == target {
            return Some((String::from_utf8(key_buf).unwrap_or_default(), pos));
        }
        if !skip_val_group(block, &mut pos) {
            return None;
        }
    }
    None
}

/// Fast path returning ONLY the value-group byte offset for `target` inside
/// `block` without copying or reconstructing any key bytes.
pub(crate) fn val_off_in_block(block: &[u8], target: usize) -> Option<usize> {
    let mut pos = 0usize;
    for idx in 0..=target {
        let _ = read_key_delta(block, &mut pos, idx)?;
        if idx == target {
            return Some(pos);
        }
        if !skip_val_group(block, &mut pos) {
            return None;
        }
    }
    None
}

/// Sequential linear iterator yielding `(key, DictEntries)` across all blocks
/// in O(N) total time (reusing a single key buffer per block).
pub struct DictBlockIter<'a> {
    blocks: &'a [u8],
    block_offs_bytes: &'a [u8],
    block_count: usize,
    block_idx: usize,
    cur_block: &'a [u8],
    pos: usize,
    in_block: usize,
    key_buf: Vec<u8>,
}

impl<'a> DictBlockIter<'a> {
    pub(crate) fn new(blocks: &'a [u8], block_offs_bytes: &'a [u8], block_count: usize) -> Self {
        Self {
            blocks,
            block_offs_bytes,
            block_count,
            block_idx: 0,
            cur_block: &[],
            pos: 0,
            in_block: 0,
            key_buf: Vec::with_capacity(48),
        }
    }

    fn advance_block(&mut self) -> bool {
        if self.block_idx >= self.block_count {
            return false;
        }
        let s = read_u32_le(self.block_offs_bytes, self.block_idx * 4).unwrap_or(0) as usize;
        let e = read_u32_le(self.block_offs_bytes, (self.block_idx + 1) * 4).unwrap_or(0) as usize;
        self.block_idx += 1;
        self.pos = 0;
        self.in_block = 0;
        self.key_buf.clear();
        self.cur_block = if s <= e && e <= self.blocks.len() {
            &self.blocks[s..e]
        } else {
            &[]
        };
        !self.cur_block.is_empty()
    }
}

impl<'a> Iterator for DictBlockIter<'a> {
    type Item = (String, DictEntries<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        while self.pos >= self.cur_block.len() || self.in_block >= BLOCK_KEYS {
            if !self.advance_block() {
                return None;
            }
        }
        let (shared, suf) = read_key_delta(self.cur_block, &mut self.pos, self.in_block)?;
        if shared > self.key_buf.len() {
            return None;
        }
        self.key_buf.truncate(shared);
        self.key_buf.extend_from_slice(suf);
        let entries = decode_val_group(self.cur_block, self.pos);
        if !skip_val_group(self.cur_block, &mut self.pos) {
            self.pos = self.cur_block.len();
        }
        self.in_block += 1;
        let key = String::from_utf8_lossy(&self.key_buf).into_owned();
        Some((key, entries))
    }
}
