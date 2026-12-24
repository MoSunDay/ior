//! Zero-heap compact block lookup readers for embedded `IORC` v2 initials &
//! prefix indexes (32-row front-coded blocks + 730-bucket 2-byte directory +
//! O(1) 1–2 char ASCII Top-K tables, 100% safe Rust).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

use crate::byte_store::read_u32_le;
use crate::dict_image::DictImage;
use crate::dict_v2::{prefix_bucket, read_varint, DIR2_BUCKETS};

pub(crate) const INIT_HDR: usize = 40;
pub(crate) const PREF_HDR: usize = 48;
pub(crate) const IDX_BLOCK_ROWS: usize = 32;
pub(crate) const PACKED_ESCAPE: u8 = 0xFF;
pub(crate) const TOP_INIT_CAP: usize = 32;
pub(crate) const TOP_PREF_CAP: usize = 64;
pub(crate) const ALPHA: usize = 26;
pub(crate) const ALPHA2: usize = ALPHA * ALPHA;

/// Zero-heap lookup into a compact block-indexed `init_index` section.
pub(crate) fn lookup_embedded_initials(
    image: &DictImage,
    sec: &[u8],
    prefix: &str,
    limit: usize,
) -> Vec<String> {
    if prefix.is_empty() || limit == 0 || sec.len() < INIT_HDR {
        return Vec::new();
    }
    let pb = prefix.as_bytes();
    let top2_cap = read_u32_le(sec, 32).unwrap_or(0) as usize;
    if pb.len() == 2
        && limit <= top2_cap
        && pb[0].is_ascii_lowercase()
        && pb[1].is_ascii_lowercase()
    {
        let bucket = usize::from(pb[0] - b'a') * ALPHA + usize::from(pb[1] - b'a');
        let dir_off = read_u32_le(sec, 24).unwrap_or(0) as usize;
        let slots_off = read_u32_le(sec, 28).unwrap_or(0) as usize;
        if let (Some(lo), Some(hi)) = (
            read_u32_le(sec, dir_off + bucket * 4),
            read_u32_le(sec, dir_off + (bucket + 1) * 4),
        ) {
            let take = (hi.saturating_sub(lo) as usize).min(limit);
            let mut out = Vec::with_capacity(take);
            for i in 0..take {
                if let Some(k) = read_u32_le(sec, slots_off + (lo as usize + i) * 4) {
                    out.push(image.key_string(k as usize));
                }
            }
            return out;
        }
    }

    let mut heap: BinaryHeap<u32> = BinaryHeap::with_capacity(limit + 1);
    scan_prefix_blocks(sec, pb, |key_idx| {
        if heap.len() < limit {
            heap.push(key_idx);
        } else if heap.peek().is_some_and(|&max_k| key_idx < max_k) {
            heap.pop();
            heap.push(key_idx);
        }
    });
    heap.into_sorted_vec()
        .into_iter()
        .map(|k| image.key_string(k as usize))
        .collect()
}

/// Zero-heap lookup into a compact block-indexed `pref_index` section.
pub(crate) fn lookup_embedded_prefix(
    image: &DictImage,
    sec: &[u8],
    prefix: &str,
    limit: usize,
) -> Vec<(String, String, u32)> {
    if limit == 0 || sec.len() < PREF_HDR {
        return Vec::new();
    }
    let flat: String = prefix.chars().filter(|ch| *ch != '\'').collect();
    let fb = flat.as_bytes();
    if fb.is_empty() || !fb.iter().all(u8::is_ascii_lowercase) {
        return Vec::new();
    }
    let top_cap = read_u32_le(sec, 40).unwrap_or(0) as usize;
    if limit <= top_cap && (fb.len() == 1 || fb.len() == 2) {
        let (dir_off, slots_off, bucket) = if fb.len() == 1 {
            (
                read_u32_le(sec, 24).unwrap_or(0) as usize,
                read_u32_le(sec, 28).unwrap_or(0) as usize,
                usize::from(fb[0] - b'a'),
            )
        } else {
            (
                read_u32_le(sec, 32).unwrap_or(0) as usize,
                read_u32_le(sec, 36).unwrap_or(0) as usize,
                usize::from(fb[0] - b'a') * ALPHA + usize::from(fb[1] - b'a'),
            )
        };
        if let (Some(lo), Some(hi)) = (
            read_u32_le(sec, dir_off + bucket * 4),
            read_u32_le(sec, dir_off + (bucket + 1) * 4),
        ) {
            let take = (hi.saturating_sub(lo) as usize).min(limit);
            let mut out = Vec::with_capacity(take);
            for i in 0..take {
                if let Some(k) = read_u32_le(sec, slots_off + (lo as usize + i) * 4) {
                    if let Some((key, hanzi, freq)) = image.key_and_top_entry(k as usize) {
                        out.push((key, hanzi.to_string(), freq));
                    }
                }
            }
            return out;
        }
    }

    let mut hits: Vec<(u32, u32)> = Vec::new();
    scan_prefix_blocks(sec, fb, |key_idx| {
        if let Some((_, freq)) = image.top_entry_for_key(key_idx as usize) {
            hits.push((freq, key_idx));
        }
    });
    select_top_dedup(image, &mut hits, limit)
        .into_iter()
        .filter_map(|(_freq, k)| {
            let (key, hanzi, freq) = image.key_and_top_entry(k as usize)?;
            Some((key, hanzi.to_string(), freq))
        })
        .collect()
}

pub(crate) fn select_top_dedup(
    image: &DictImage,
    cands: &mut Vec<(u32, u32)>,
    cap: usize,
) -> Vec<(u32, u32)> {
    cands.sort_unstable_by_key(|&(freq, k)| (Reverse(freq), k));
    let mut out = Vec::with_capacity(cap.min(cands.len()));
    let mut seen: HashSet<&str> = HashSet::with_capacity(cap.min(cands.len()));
    for &(freq, k) in cands.iter() {
        let Some((hanzi, _)) = image.top_entry_for_key(k as usize) else {
            continue;
        };
        if seen.insert(hanzi) {
            out.push((freq, k));
            if out.len() == cap {
                break;
            }
        }
    }
    cands.clear();
    out
}

fn prefix_bucket_span(target: &[u8]) -> (usize, usize) {
    if target.len() >= 2 {
        let b = prefix_bucket(target);
        return (b, b);
    }
    match target.first().copied() {
        Some(b0) if b0.is_ascii_lowercase() => {
            let b0_start = 1 + usize::from(b0 - b'a') * 28;
            (b0_start, b0_start + 27)
        }
        _ => (0, DIR2_BUCKETS - 1),
    }
}

#[inline]
fn idx_block_slice<'a>(
    sec: &[u8],
    block_offs_off: usize,
    blocks: &'a [u8],
    blk: usize,
) -> &'a [u8] {
    let s = read_u32_le(sec, block_offs_off + blk * 4).unwrap_or(0) as usize;
    let e = read_u32_le(sec, block_offs_off + (blk + 1) * 4).unwrap_or(0) as usize;
    if s <= e && e <= blocks.len() {
        &blocks[s..e]
    } else {
        &[]
    }
}

#[inline]
fn idx_block_anchor(block: &[u8]) -> &[u8] {
    let mut pos = 0usize;
    let Some(len) = read_varint(block, &mut pos) else {
        return &[];
    };
    block
        .get(pos..pos.saturating_add(len as usize))
        .unwrap_or(&[])
}

fn scan_prefix_blocks(sec: &[u8], target: &[u8], mut on_match: impl FnMut(u32)) {
    let block_count = read_u32_le(sec, 4).unwrap_or(0) as usize;
    if block_count == 0 {
        return;
    }
    let dir2_off = read_u32_le(sec, 8).unwrap_or(0) as usize;
    let block_offs_off = read_u32_le(sec, 12).unwrap_or(0) as usize;
    let blocks_off = read_u32_le(sec, 16).unwrap_or(0) as usize;
    let blocks_len = read_u32_le(sec, 20).unwrap_or(0) as usize;
    let Some(blocks) = sec.get(blocks_off..blocks_off.saturating_add(blocks_len)) else {
        return;
    };

    let (b_lo, b_hi) = prefix_bucket_span(target);
    let mut lo = read_u32_le(sec, dir2_off + b_lo * 4)
        .unwrap_or(0)
        .saturating_sub(1) as usize;
    let hi_bound = read_u32_le(sec, dir2_off + (b_hi + 1) * 4)
        .unwrap_or(block_count as u32)
        .min(block_count as u32) as usize;
    let mut hi = hi_bound;
    // Lower-bound first block whose anchor >= target, then back up 1 straddling block.
    while lo < hi {
        let mid = lo + ((hi - lo) >> 1);
        let anchor = idx_block_anchor(idx_block_slice(sec, block_offs_off, blocks, mid));
        if anchor < target {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let start_blk = lo.saturating_sub(1);
    let mut stack = [0u8; 256];
    let mut spill: Vec<u8> = Vec::new();

    for blk in start_blk..hi_bound {
        let block = idx_block_slice(sec, block_offs_off, blocks, blk);
        let mut pos = 0usize;
        let mut cur_len = 0usize;
        let mut prev_key_idx = 0u32;
        spill.clear();

        for row in 0..IDX_BLOCK_ROWS {
            if pos >= block.len() {
                break;
            }
            let (shared, suf_len) = if row == 0 {
                let Some(l) = read_varint(block, &mut pos) else {
                    break;
                };
                (0usize, l as usize)
            } else {
                let Some(&tag) = block.get(pos) else {
                    break;
                };
                pos += 1;
                if tag != PACKED_ESCAPE {
                    (usize::from(tag >> 4), usize::from(tag & 0x0F))
                } else {
                    let (Some(sh), Some(sl)) =
                        (read_varint(block, &mut pos), read_varint(block, &mut pos))
                    else {
                        break;
                    };
                    (sh as usize, sl as usize)
                }
            };
            let Some(end) = pos.checked_add(suf_len) else {
                break;
            };
            let Some(suf) = block.get(pos..end) else {
                break;
            };
            pos = end;
            let Some(raw_k) = read_varint(block, &mut pos) else {
                break;
            };
            let same_str = row > 0 && suf_len == 0 && shared == cur_len;
            let key_idx = if same_str {
                prev_key_idx.wrapping_add(raw_k)
            } else {
                raw_k
            };
            prev_key_idx = key_idx;

            let next_len = shared.saturating_add(suf_len);
            let cur: &[u8] = if spill.is_empty() && next_len <= stack.len() {
                if shared > cur_len {
                    break;
                }
                stack[shared..next_len].copy_from_slice(suf);
                cur_len = next_len;
                &stack[..cur_len]
            } else {
                if spill.is_empty() {
                    spill.extend_from_slice(&stack[..cur_len]);
                }
                if shared > spill.len() {
                    break;
                }
                spill.truncate(shared);
                spill.extend_from_slice(suf);
                cur_len = spill.len();
                &spill
            };

            if cur < target {
                continue;
            }
            if !cur.starts_with(target) {
                return;
            }
            on_match(key_idx);
        }
    }
}
