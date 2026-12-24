//! Incremental builder for compiled `IORC` v2 compact block dictionary images.

use crate::byte_store::{fnv1a_64, pad_to_8, ByteStore};
use crate::dict_image::DictImage;
use crate::dict_v2::{
    prefix_bucket, BLOCK_KEYS, DIR2_BUCKETS, DIR2_SLOTS, IORC_FLAG_HAS_INDEXES, IORC_HEADER_SIZE,
    IORC_MAGIC, IORC_VERSION, MULTI_VAL_TAG,
};

/// Packs strictly sorted `(key, [(hanzi, freq)])` groups directly into compact
/// 32-key front-coded `IORC` v2 blocks with inline single-value fast encoding.
pub(crate) struct DictImageBuilder {
    dir2_counts: [u32; DIR2_SLOTS],
    block_offs: Vec<u32>,
    blocks: Vec<u8>,
    prev_key: Vec<u8>,
    in_block: usize,
    key_count: u32,
    val_count: u32,
    total_freq: u64,
}

impl DictImageBuilder {
    pub(crate) fn with_capacity(keys: usize, vals: usize, key_bytes: usize) -> Self {
        let est_blocks = keys.div_ceil(BLOCK_KEYS);
        let est_payload = (key_bytes / 2).saturating_add(vals.saturating_mul(12));
        Self {
            dir2_counts: [0u32; DIR2_SLOTS],
            block_offs: Vec::with_capacity(est_blocks + 1),
            blocks: Vec::with_capacity(est_payload),
            prev_key: Vec::with_capacity(64),
            in_block: 0,
            key_count: 0,
            val_count: 0,
            total_freq: 0,
        }
    }

    /// Appends one canonical key and its already-deduplicated, sorted entries.
    #[inline]
    pub(crate) fn push_group<'a, I>(&mut self, key: &[u8], entries: I) -> Result<(), String>
    where
        I: IntoIterator<Item = (&'a str, u32)>,
    {
        if self.in_block == 0 {
            let off = u32::try_from(self.blocks.len())
                .map_err(|_| "IORC v2 blocks exceed 4 GiB".to_string())?;
            self.block_offs.push(off);
            let bucket = prefix_bucket(key);
            self.dir2_counts[bucket + 1] = self.dir2_counts[bucket + 1].saturating_add(1);
            write_varint(&mut self.blocks, key.len() as u32);
            self.blocks.extend_from_slice(key);
        } else {
            let shared = common_prefix_len(&self.prev_key, key);
            write_varint(&mut self.blocks, shared as u32);
            write_varint(&mut self.blocks, (key.len() - shared) as u32);
            self.blocks.extend_from_slice(&key[shared..]);
        }
        self.prev_key.clear();
        self.prev_key.extend_from_slice(key);

        let mut iter = entries.into_iter();
        let first = iter.next();
        let second = iter.next();
        match (first, second) {
            (Some((h0, f0)), None) if h0.len() < usize::from(MULTI_VAL_TAG) => {
                self.blocks.push(h0.len() as u8);
                self.blocks.extend_from_slice(h0.as_bytes());
                write_varint(&mut self.blocks, f0);
                self.record_val(f0)?;
            }
            (first, second) => {
                let mut rest: Vec<(&str, u32)> = Vec::new();
                if let Some(v) = first {
                    rest.push(v);
                }
                if let Some(v) = second {
                    rest.push(v);
                }
                rest.extend(iter);
                self.blocks.push(MULTI_VAL_TAG);
                write_varint(&mut self.blocks, rest.len() as u32);
                for (h, f) in rest {
                    write_varint(&mut self.blocks, h.len() as u32);
                    self.blocks.extend_from_slice(h.as_bytes());
                    write_varint(&mut self.blocks, f);
                    self.record_val(f)?;
                }
            }
        }

        self.key_count = self
            .key_count
            .checked_add(1)
            .ok_or_else(|| "IORC key count exceeds u32".to_string())?;
        self.in_block += 1;
        if self.in_block == BLOCK_KEYS {
            self.in_block = 0;
        }
        Ok(())
    }

    #[inline]
    fn record_val(&mut self, freq: u32) -> Result<(), String> {
        self.val_count = self
            .val_count
            .checked_add(1)
            .ok_or_else(|| "IORC value count exceeds u32".to_string())?;
        self.total_freq = self.total_freq.saturating_add(u64::from(freq));
        Ok(())
    }

    /// Finalizes the builder into a complete `IORC` v2 byte vector with optional
    /// pre-built secondary index sections (`init_section`, `pref_section`).
    pub(crate) fn finish_bytes(
        mut self,
        source_fingerprint: u64,
        init_section: Option<&[u8]>,
        pref_section: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        let block_count = self.block_offs.len() as u32;
        let blocks_len = u32::try_from(self.blocks.len())
            .map_err(|_| "IORC v2 blocks exceed 4 GiB".to_string())?;
        self.block_offs.push(blocks_len);

        // Prefix-sum bucket counts into `dir2[0..=DIR2_BUCKETS]`.
        for b in 1..=DIR2_BUCKETS {
            self.dir2_counts[b] = self.dir2_counts[b].saturating_add(self.dir2_counts[b - 1]);
        }

        let extra_len =
            init_section.map_or(0, |s| s.len() + 8) + pref_section.map_or(0, |s| s.len() + 8);
        let est = IORC_HEADER_SIZE
            + DIR2_SLOTS * 4
            + self.block_offs.len() * 4
            + self.blocks.len()
            + extra_len
            + 32;
        let mut out = Vec::with_capacity(est);
        out.resize(IORC_HEADER_SIZE, 0);

        let dir2_off = out.len() as u64;
        for &v in &self.dir2_counts {
            out.extend_from_slice(&v.to_le_bytes());
        }
        pad_to_8(&mut out);

        let block_offs_off = out.len() as u64;
        for &v in &self.block_offs {
            out.extend_from_slice(&v.to_le_bytes());
        }
        pad_to_8(&mut out);

        let blocks_off = out.len() as u64;
        out.extend_from_slice(&self.blocks);
        pad_to_8(&mut out);

        let (flags, init_off, init_len, pref_off, pref_len) = match (init_section, pref_section) {
            (Some(init_s), Some(pref_s)) => {
                let ioff = out.len() as u64;
                out.extend_from_slice(init_s);
                pad_to_8(&mut out);
                let poff = out.len() as u64;
                out.extend_from_slice(pref_s);
                pad_to_8(&mut out);
                (
                    IORC_FLAG_HAS_INDEXES,
                    ioff,
                    init_s.len() as u64,
                    poff,
                    pref_s.len() as u64,
                )
            }
            _ => (0u32, 0u64, 0u64, 0u64, 0u64),
        };

        out[0..4].copy_from_slice(IORC_MAGIC);
        out[4..8].copy_from_slice(&IORC_VERSION.to_le_bytes());
        out[8..12].copy_from_slice(&flags.to_le_bytes());
        out[12..16].copy_from_slice(&self.key_count.to_le_bytes());
        out[16..20].copy_from_slice(&self.val_count.to_le_bytes());
        out[20..24].copy_from_slice(&block_count.to_le_bytes());
        out[24..32].copy_from_slice(&self.total_freq.to_le_bytes());
        out[32..40].copy_from_slice(&dir2_off.to_le_bytes());
        out[40..48].copy_from_slice(&block_offs_off.to_le_bytes());
        out[48..56].copy_from_slice(&blocks_off.to_le_bytes());
        out[56..64].copy_from_slice(&(blocks_len as u64).to_le_bytes());
        out[80..88].copy_from_slice(&init_off.to_le_bytes());
        out[88..96].copy_from_slice(&init_len.to_le_bytes());
        out[96..104].copy_from_slice(&pref_off.to_le_bytes());
        out[104..112].copy_from_slice(&pref_len.to_le_bytes());
        let hash = fnv1a_64(&out[0..112], out.len() as u64);
        out[112..120].copy_from_slice(&hash.to_le_bytes());
        out[120..128].copy_from_slice(&source_fingerprint.to_le_bytes());
        Ok(out)
    }

    /// Builds the full `IORC` v2 image including embedded zero-heap initials
    /// and prefix index sections (with precomputed 1–2 char Top-K tables).
    pub(crate) fn finish_bytes_indexed(self, source_fingerprint: u64) -> Result<Vec<u8>, String> {
        let base_bytes = self.finish_bytes(source_fingerprint, None, None)?;
        let tmp_img = DictImage::from_store(ByteStore::from_vec(base_bytes))?;
        let (init_sec, pref_sec) = crate::prefix_image_build::build_embedded_indexes(&tmp_img);
        let mut out = tmp_img.as_bytes().to_vec();
        drop(tmp_img);
        pad_to_8(&mut out);
        let init_off = out.len() as u64;
        out.extend_from_slice(&init_sec);
        pad_to_8(&mut out);
        let pref_off = out.len() as u64;
        out.extend_from_slice(&pref_sec);
        pad_to_8(&mut out);

        out[8..12].copy_from_slice(&IORC_FLAG_HAS_INDEXES.to_le_bytes());
        out[80..88].copy_from_slice(&init_off.to_le_bytes());
        out[88..96].copy_from_slice(&(init_sec.len() as u64).to_le_bytes());
        out[96..104].copy_from_slice(&pref_off.to_le_bytes());
        out[104..112].copy_from_slice(&(pref_sec.len() as u64).to_le_bytes());
        let hash = fnv1a_64(&out[0..112], out.len() as u64);
        out[112..120].copy_from_slice(&hash.to_le_bytes());
        Ok(out)
    }

    pub(crate) fn finish(self) -> Result<DictImage, String> {
        let bytes = self.finish_bytes(0, None, None)?;
        DictImage::from_store(ByteStore::from_vec(bytes))
    }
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

#[inline]
fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count()
}

/// Builds an empty valid `IORC` v2 image.
pub(crate) fn empty_image() -> DictImage {
    DictImageBuilder::with_capacity(0, 0, 0)
        .finish()
        .expect("empty IORC v2 image must be valid")
}
