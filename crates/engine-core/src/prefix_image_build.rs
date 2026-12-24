//! 28-way first-byte bucketed builder for compact block-coded `IORC` v2
//! embedded initials & apostrophe-free prefix indexes (100% safe Rust).

use std::collections::BinaryHeap;

use crate::byte_store::pad_to_8;
use crate::dict_image::DictImage;
use crate::dict_v2::{prefix_bucket, DIR2_BUCKETS, DIR2_SLOTS};
use crate::prefix_image::{
    select_top_dedup, ALPHA, ALPHA2, IDX_BLOCK_ROWS, INIT_HDR, PACKED_ESCAPE, PREF_HDR,
    TOP_INIT_CAP, TOP_PREF_CAP,
};

const FIRST_BUCKETS: usize = 28; // 0: <'a', 1..=26: 'a'..='z', 27: >'z'

/// Builds both compact embedded secondary index sections (`init`, `pref`)
/// directly from an in-memory [`DictImage`].
pub(crate) fn build_embedded_indexes(image: &DictImage) -> (Vec<u8>, Vec<u8>) {
    (build_init_section(image), build_pref_section(image))
}

#[inline]
fn first_byte_bucket(bytes: &[u8]) -> usize {
    match bytes.first().copied() {
        None => 0,
        Some(b) if b < b'a' => 0,
        Some(b) if b <= b'z' => usize::from(b - b'a') + 1,
        Some(_) => 27,
    }
}

#[inline]
fn pack_be_u64(slice: &[u8]) -> u64 {
    let mut buf = [0u8; 8];
    let n = slice.len().min(8);
    buf[..n].copy_from_slice(&slice[..n]);
    u64::from_be_bytes(buf)
}

#[inline]
fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            return;
        }
    }
}

struct BlockIndexWriter {
    dir2_counts: [u32; DIR2_SLOTS],
    block_offs: Vec<u32>,
    blocks: Vec<u8>,
    prev_str: Vec<u8>,
    prev_key_idx: u32,
    in_block: usize,
    row_count: u32,
}

impl BlockIndexWriter {
    fn with_capacity(rows: usize, est_bytes: usize) -> Self {
        Self {
            dir2_counts: [0u32; DIR2_SLOTS],
            block_offs: Vec::with_capacity(rows.div_ceil(IDX_BLOCK_ROWS) + 1),
            blocks: Vec::with_capacity(est_bytes),
            prev_str: Vec::with_capacity(64),
            prev_key_idx: 0,
            in_block: 0,
            row_count: 0,
        }
    }

    #[inline]
    fn push(&mut self, s: &[u8], key_idx: u32) {
        if self.in_block == 0 {
            self.block_offs.push(self.blocks.len() as u32);
            let b = prefix_bucket(s);
            self.dir2_counts[b + 1] = self.dir2_counts[b + 1].saturating_add(1);
            write_varint(&mut self.blocks, s.len() as u32);
            self.blocks.extend_from_slice(s);
            write_varint(&mut self.blocks, key_idx);
        } else {
            let shared = self
                .prev_str
                .iter()
                .zip(s.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let suf = &s[shared..];
            if shared < 15 && suf.len() < 16 {
                self.blocks.push(((shared as u8) << 4) | (suf.len() as u8));
            } else {
                self.blocks.push(PACKED_ESCAPE);
                write_varint(&mut self.blocks, shared as u32);
                write_varint(&mut self.blocks, suf.len() as u32);
            }
            self.blocks.extend_from_slice(suf);
            let same_str = suf.is_empty() && shared == self.prev_str.len();
            let encoded_k = if same_str {
                key_idx.wrapping_sub(self.prev_key_idx)
            } else {
                key_idx
            };
            write_varint(&mut self.blocks, encoded_k);
        }
        self.prev_str.clear();
        self.prev_str.extend_from_slice(s);
        self.prev_key_idx = key_idx;
        self.row_count += 1;
        self.in_block += 1;
        if self.in_block == IDX_BLOCK_ROWS {
            self.in_block = 0;
        }
    }

    fn finish_tables(&mut self) -> u32 {
        let block_count = self.block_offs.len() as u32;
        self.block_offs.push(self.blocks.len() as u32);
        for b in 1..=DIR2_BUCKETS {
            self.dir2_counts[b] = self.dir2_counts[b].saturating_add(self.dir2_counts[b - 1]);
        }
        block_count
    }
}

#[derive(Clone, Copy)]
struct SortRow {
    prefix8: u64,
    off: u32,
    len: u16,
    key_idx: u32,
    freq: u32,
}

#[inline]
fn cmp_row(buf: &[u8], a: SortRow, b: SortRow) -> std::cmp::Ordering {
    a.prefix8
        .cmp(&b.prefix8)
        .then_with(|| {
            if a.len <= 8 && b.len <= 8 {
                a.len.cmp(&b.len)
            } else {
                let sa = &buf[a.off as usize..a.off as usize + usize::from(a.len)];
                let sb = &buf[b.off as usize..b.off as usize + usize::from(b.len)];
                sa.cmp(sb)
            }
        })
        .then_with(|| a.key_idx.cmp(&b.key_idx))
}

fn build_init_section(image: &DictImage) -> Vec<u8> {
    let count = image.key_count();
    let mut b_bufs: Vec<Vec<u8>> = (0..FIRST_BUCKETS).map(|_| Vec::new()).collect();
    let mut b_rows: Vec<Vec<SortRow>> = (0..FIRST_BUCKETS).map(|_| Vec::new()).collect();
    let mut tmp = Vec::with_capacity(32);

    image.for_each_key(|idx, key_bytes, _| {
        tmp.clear();
        let key = std::str::from_utf8(key_bytes).unwrap_or("");
        for syl in key.split('\'') {
            if let Some(ch) = syl.chars().next() {
                let mut enc = [0u8; 4];
                tmp.extend_from_slice(ch.encode_utf8(&mut enc).as_bytes());
            }
        }
        let b = first_byte_bucket(&tmp);
        let buf = &mut b_bufs[b];
        let off = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        buf.extend_from_slice(&tmp);
        b_rows[b].push(SortRow {
            prefix8: pack_be_u64(&tmp),
            off,
            len: u16::try_from(tmp.len()).unwrap_or(u16::MAX),
            key_idx: idx as u32,
            freq: 0,
        });
    });

    let mut writer = BlockIndexWriter::with_capacity(count, count.saturating_mul(4));
    let mut top2_heaps: Vec<BinaryHeap<u32>> = vec![BinaryHeap::new(); ALPHA2];

    for b in 0..FIRST_BUCKETS {
        let buf = std::mem::take(&mut b_bufs[b]);
        let mut rows = std::mem::take(&mut b_rows[b]);
        rows.sort_unstable_by(|&a, &b| cmp_row(&buf, a, b));
        for row in rows {
            let slice = &buf[row.off as usize..row.off as usize + usize::from(row.len)];
            writer.push(slice, row.key_idx);
            if slice.len() >= 2 && slice[0].is_ascii_lowercase() && slice[1].is_ascii_lowercase() {
                let b2 = usize::from(slice[0] - b'a') * ALPHA + usize::from(slice[1] - b'a');
                let heap = &mut top2_heaps[b2];
                if heap.len() < TOP_INIT_CAP {
                    heap.push(row.key_idx);
                } else if heap.peek().is_some_and(|&max_k| row.key_idx < max_k) {
                    heap.pop();
                    heap.push(row.key_idx);
                }
            }
        }
    }

    let block_count = writer.finish_tables();
    let mut top2_dir: Vec<u32> = Vec::with_capacity(ALPHA2 + 1);
    let mut top2_slots: Vec<u32> = Vec::with_capacity(ALPHA2 * 8);
    for heap in top2_heaps {
        top2_dir.push(top2_slots.len() as u32);
        let mut items = heap.into_sorted_vec();
        items.truncate(TOP_INIT_CAP);
        top2_slots.extend_from_slice(&items);
    }
    top2_dir.push(top2_slots.len() as u32);

    let mut out = Vec::with_capacity(
        INIT_HDR
            + DIR2_SLOTS * 4
            + writer.block_offs.len() * 4
            + top2_dir.len() * 4
            + top2_slots.len() * 4
            + writer.blocks.len()
            + 32,
    );
    out.resize(INIT_HDR, 0);
    let dir2_off = out.len() as u32;
    extend_u32s(&mut out, &writer.dir2_counts);
    let block_offs_off = out.len() as u32;
    extend_u32s(&mut out, &writer.block_offs);
    let top2_dir_off = out.len() as u32;
    extend_u32s(&mut out, &top2_dir);
    let top2_slots_off = out.len() as u32;
    extend_u32s(&mut out, &top2_slots);
    let blocks_off = out.len() as u32;
    out.extend_from_slice(&writer.blocks);
    pad_to_8(&mut out);

    write_u32(&mut out, 0, writer.row_count);
    write_u32(&mut out, 4, block_count);
    write_u32(&mut out, 8, dir2_off);
    write_u32(&mut out, 12, block_offs_off);
    write_u32(&mut out, 16, blocks_off);
    write_u32(&mut out, 20, writer.blocks.len() as u32);
    write_u32(&mut out, 24, top2_dir_off);
    write_u32(&mut out, 28, top2_slots_off);
    write_u32(&mut out, 32, TOP_INIT_CAP as u32);
    out
}

fn build_pref_section(image: &DictImage) -> Vec<u8> {
    let count = image.key_count();
    let mut b_bufs: Vec<Vec<u8>> = (0..FIRST_BUCKETS).map(|_| Vec::new()).collect();
    let mut b_rows: Vec<Vec<SortRow>> = (0..FIRST_BUCKETS).map(|_| Vec::new()).collect();
    let mut tmp = Vec::with_capacity(64);

    image.for_each_key(|idx, key, top| {
        tmp.clear();
        tmp.extend(key.iter().copied().filter(|&b| b != b'\''));
        let b = first_byte_bucket(&tmp);
        let buf = &mut b_bufs[b];
        let off = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        buf.extend_from_slice(&tmp);
        b_rows[b].push(SortRow {
            prefix8: pack_be_u64(&tmp),
            off,
            len: u16::try_from(tmp.len()).unwrap_or(u16::MAX),
            key_idx: idx as u32,
            freq: top.map_or(0, |(_, f)| f),
        });
    });

    let mut writer = BlockIndexWriter::with_capacity(count, count.saturating_mul(8));
    let mut top1_cands: Vec<Vec<(u32, u32)>> = vec![Vec::new(); ALPHA];
    let mut per_b2_winners: Vec<Vec<(u32, u32)>> = vec![Vec::new(); ALPHA2];
    let mut cur_b2: Option<usize> = None;
    let mut cur_group: Vec<(u32, u32)> = Vec::new();

    for b in 0..FIRST_BUCKETS {
        let buf = std::mem::take(&mut b_bufs[b]);
        let mut rows = std::mem::take(&mut b_rows[b]);
        rows.sort_unstable_by(|&a, &b| cmp_row(&buf, a, b));
        for row in rows {
            let slice = &buf[row.off as usize..row.off as usize + usize::from(row.len)];
            writer.push(slice, row.key_idx);
            if row.freq == 0 || slice.is_empty() || !slice[0].is_ascii_lowercase() {
                continue;
            }
            let b0 = usize::from(slice[0] - b'a');
            if slice.len() == 1 {
                top1_cands[b0].push((row.freq, row.key_idx));
                continue;
            }
            if !slice[1].is_ascii_lowercase() {
                continue;
            }
            let b2 = b0 * ALPHA + usize::from(slice[1] - b'a');
            if cur_b2 != Some(b2) {
                if let Some(prev) = cur_b2 {
                    per_b2_winners[prev] = select_top_dedup(image, &mut cur_group, TOP_PREF_CAP);
                }
                cur_b2 = Some(b2);
            }
            cur_group.push((row.freq, row.key_idx));
        }
    }
    if let Some(prev) = cur_b2 {
        per_b2_winners[prev] = select_top_dedup(image, &mut cur_group, TOP_PREF_CAP);
    }

    let block_count = writer.finish_tables();
    let mut top2_dir: Vec<u32> = vec![0u32; ALPHA2 + 1];
    let mut top2_slots: Vec<u32> = Vec::with_capacity(ALPHA2 * 16);
    for (b2, winners) in per_b2_winners.into_iter().enumerate() {
        top2_dir[b2] = top2_slots.len() as u32;
        let b0 = b2 / ALPHA;
        for &(freq, key_idx) in &winners {
            top2_slots.push(key_idx);
            top1_cands[b0].push((freq, key_idx));
        }
    }
    top2_dir[ALPHA2] = top2_slots.len() as u32;

    let mut top1_dir: Vec<u32> = Vec::with_capacity(ALPHA + 1);
    let mut top1_slots: Vec<u32> = Vec::with_capacity(ALPHA * TOP_PREF_CAP);
    for cands in &mut top1_cands {
        top1_dir.push(top1_slots.len() as u32);
        for (_, key_idx) in select_top_dedup(image, cands, TOP_PREF_CAP) {
            top1_slots.push(key_idx);
        }
    }
    top1_dir.push(top1_slots.len() as u32);

    let mut out = Vec::with_capacity(
        PREF_HDR
            + DIR2_SLOTS * 4
            + writer.block_offs.len() * 4
            + top1_dir.len() * 4
            + top1_slots.len() * 4
            + top2_dir.len() * 4
            + top2_slots.len() * 4
            + writer.blocks.len()
            + 32,
    );
    out.resize(PREF_HDR, 0);
    let dir2_off = out.len() as u32;
    extend_u32s(&mut out, &writer.dir2_counts);
    let block_offs_off = out.len() as u32;
    extend_u32s(&mut out, &writer.block_offs);
    let top1_dir_off = out.len() as u32;
    extend_u32s(&mut out, &top1_dir);
    let top1_slots_off = out.len() as u32;
    extend_u32s(&mut out, &top1_slots);
    let top2_dir_off = out.len() as u32;
    extend_u32s(&mut out, &top2_dir);
    let top2_slots_off = out.len() as u32;
    extend_u32s(&mut out, &top2_slots);
    let blocks_off = out.len() as u32;
    out.extend_from_slice(&writer.blocks);
    pad_to_8(&mut out);

    write_u32(&mut out, 0, writer.row_count);
    write_u32(&mut out, 4, block_count);
    write_u32(&mut out, 8, dir2_off);
    write_u32(&mut out, 12, block_offs_off);
    write_u32(&mut out, 16, blocks_off);
    write_u32(&mut out, 20, writer.blocks.len() as u32);
    write_u32(&mut out, 24, top1_dir_off);
    write_u32(&mut out, 28, top1_slots_off);
    write_u32(&mut out, 32, top2_dir_off);
    write_u32(&mut out, 36, top2_slots_off);
    write_u32(&mut out, 40, TOP_PREF_CAP as u32);
    out
}

fn extend_u32s(out: &mut Vec<u8>, vals: &[u32]) {
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

#[inline]
fn write_u32(out: &mut [u8], off: usize, val: u32) {
    out[off..off + 4].copy_from_slice(&val.to_le_bytes());
}
