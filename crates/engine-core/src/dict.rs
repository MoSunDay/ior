//! Static pinyin-to-hanzi dictionary backed by a zero-copy `IORC` v1 image.
//!
//! A [`Dictionary`] stores canonical pinyin keys (syllables joined by `'`,
//! lowercased, separators folded) mapped to `(hanzi, freq)` entries sorted by
//! frequency descending, then hanzi ascending.
//!
//! Internally every [`Dictionary`] wraps `Arc<DictImage>` backed by a
//! [`ByteStore`], so:
//! - [`Dictionary::clone`] is O(1) (`Arc::clone`, zero heap copies);
//! - OS hosts can `mmap` a compiled `IORC` image via
//!   [`Dictionary::from_image_store`] for near-zero anonymous RSS;
//! - hot paths read entries with zero allocations via
//!   [`Dictionary::lookup_iter`], [`Dictionary::lookup_top`],
//!   [`Dictionary::entry_freq`], and [`Dictionary::iter_entries`].

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::byte_store::ByteStore;
use crate::dict_image::{DictEntries, DictImage};
use crate::dict_image_build::{empty_image, DictImageBuilder};

/// Magic bytes at the start of every `.ior` file (matches dict-tools).
const IOR_MAGIC: &[u8; 4] = b"IORD";

/// `.ior` format version 2: grouped key-index layout (matches dict-tools).
const IOR_VERSION_V2: u8 = 2;

/// `.ior` format version 1: legacy flat per-entry layout.
const IOR_VERSION_V1: u8 = 1;

/// Pinyin key -> `(hanzi, freq)` entries, freq desc / hanzi asc, stored in a
/// zero-copy sorted `IORC` image with O(1) `Clone`.
#[derive(Debug, Clone)]
pub struct Dictionary {
    image: Arc<DictImage>,
}

impl Dictionary {
    /// Wraps a pre-compiled `IORC` v1 [`ByteStore`] (for example an `mmap`
    /// cache mapped by `ior-ffi`) in O(1) time with zero copies.
    pub fn from_image_store(store: ByteStore) -> Result<Dictionary, String> {
        let image = DictImage::from_store(store)?;
        Ok(Dictionary {
            image: Arc::new(image),
        })
    }

    /// True when backed by an external [`ByteStore`] (e.g. OS `mmap`).
    pub fn is_external_backed(&self) -> bool {
        self.image.is_external()
    }

    /// Hints to the backing read-only mapping that pages are cold and can be
    /// reclaimed from process RSS until the next lookup.
    pub fn advise_cold(&self) {
        self.image.advise_cold();
    }

    /// Returns the raw `IORC` v1 image bytes for serialization or inspection.
    pub fn image_bytes(&self) -> &[u8] {
        self.image.as_bytes()
    }

    /// Returns the `source_fingerprint` recorded in the `IORC` image header.
    pub fn source_fingerprint(&self) -> u64 {
        self.image.source_fingerprint()
    }

    /// True when this image embeds precompiled initials + prefix indexes.
    pub fn has_embedded_indexes(&self) -> bool {
        self.image.init_index_bytes().is_some() && self.image.pref_index_bytes().is_some()
    }

    /// Compiles one or more `.ior` binary layers into a contiguous `IORC` v1
    /// byte buffer with embedded zero-heap initials & prefix index sections
    /// ready to persist into an `mmap` cache file.
    pub fn compile_ior_layers_image(
        layers: &[&[u8]],
        source_fingerprint: u64,
    ) -> Result<Vec<u8>, String> {
        let builder = build_ior_layers_builder(layers)?;
        builder.finish_bytes_indexed(source_fingerprint)
    }

    /// Parses TSV text: `pinyin<TAB>hanzi<TAB>freq` per line. The frequency
    /// field is optional (default 1). Blank lines and lines starting with
    /// `#` are skipped. Duplicate `(key, hanzi)` pairs have their frequencies
    /// summed. Returns `Err` with the 1-based line number on malformed lines.
    pub fn from_tsv(text: &str) -> Result<Dictionary, String> {
        let mut map: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
        for (idx, line) in text.lines().enumerate() {
            let lineno = idx + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut fields = trimmed.split('\t');
            let pinyin = fields.next().unwrap_or("");
            let hanzi = fields.next().unwrap_or("");
            let freq = match fields.next() {
                None => 1,
                Some(raw) => raw
                    .parse::<u32>()
                    .map_err(|_| format!("line {lineno}: invalid freq '{raw}'"))?,
            };
            if pinyin.is_empty() || hanzi.is_empty() || fields.next().is_some() {
                return Err(format!(
                    "line {lineno}: expected 'pinyin\\thanzi[\\tfreq]', got '{trimmed}'"
                ));
            }
            let key = if is_canonical_key(pinyin) {
                pinyin.to_string()
            } else {
                normalize_key(pinyin)
            };
            insert_or_sum(map.entry(key).or_default(), hanzi.to_string(), freq);
        }
        pack_btree_dict(map)
    }

    /// The builtin core dictionary (`assets/core.tsv`).
    pub fn builtin() -> Dictionary {
        Self::from_tsv(include_str!("../assets/core.tsv"))
            .expect("builtin core.tsv must be well-formed")
    }

    /// Loads a `.ior` binary dictionary (v2 grouped layout or legacy v1 flat
    /// layout) directly into a zero-copy `IORC` v1 image.
    pub fn from_ior_bytes(bytes: &[u8]) -> Result<Dictionary, String> {
        Self::from_ior_layers(&[bytes])
    }

    /// Loads and overlays `.ior` layers in order (base first, then domain and
    /// user layers) in a single linear merge pass directly into `IORC` v1.
    pub fn from_ior_layers(layers: &[&[u8]]) -> Result<Dictionary, String> {
        if layers.is_empty() {
            return Ok(empty_dict());
        }
        let image = build_ior_layers_builder(layers)?.finish()?;
        Ok(Dictionary {
            image: Arc::new(image),
        })
    }

    /// Zero-allocation lookup returning an exact-size iterator over
    /// `(hanzi, freq)` entries sorted by frequency descending, hanzi ascending.
    pub fn lookup_iter(&self, key: &str) -> Option<DictEntries<'_>> {
        if is_canonical_key(key) {
            self.image.lookup_entries(key.as_bytes())
        } else {
            let norm = normalize_key(key);
            if norm.is_empty() {
                None
            } else {
                self.image.lookup_entries(norm.as_bytes())
            }
        }
    }

    /// Zero-allocation lookup returning only the highest-frequency
    /// `(hanzi, freq)` entry for `key`.
    pub fn lookup_top(&self, key: &str) -> Option<(&str, u32)> {
        if is_canonical_key(key) {
            self.image.lookup_top(key.as_bytes())
        } else {
            let norm = normalize_key(key);
            if norm.is_empty() {
                None
            } else {
                self.image.lookup_top(norm.as_bytes())
            }
        }
    }

    /// Zero-allocation lookup returning the static frequency of `(key, hanzi)`.
    pub fn entry_freq(&self, key: &str, hanzi: &str) -> Option<u32> {
        self.lookup_iter(key)?
            .find(|&(h, _)| h == hanzi)
            .map(|(_, f)| f)
    }

    /// Zero-allocation membership test for `(key, hanzi)`.
    pub fn contains_entry(&self, key: &str, hanzi: &str) -> bool {
        self.entry_freq(key, hanzi).is_some()
    }

    /// Looks up a joined key (`ni'hao`, `xian`, ...) returning owned
    /// `(hanzi, freq)` tuples. Prefer [`Dictionary::lookup_iter`] or
    /// [`Dictionary::lookup_top`] on hot paths to avoid allocation.
    pub fn lookup(&self, key: &str) -> Option<Vec<(String, u32)>> {
        Some(
            self.lookup_iter(key)?
                .map(|(h, f)| (h.to_string(), f))
                .collect(),
        )
    }

    /// Simplified-pinyin (简拼) probe: up to `limit` canonical keys whose
    /// initials string (`ni'hao` -> `nh`) starts with `prefix`, in key
    /// lexicographic order. Reads zero-heap embedded `IORC` index when present.
    pub fn lookup_initials(&self, prefix: &str, limit: usize) -> Vec<String> {
        if let Some(sec) = self.image.init_index_bytes() {
            return crate::prefix_image::lookup_embedded_initials(&self.image, sec, prefix, limit);
        }
        let index = self
            .image
            .initials
            .get_or_init(|| crate::prefix_index::build_initials(&self.image));
        crate::prefix_index::lookup_initials(index, &self.image, prefix, limit)
    }

    /// Prefix fallback for unfinished input: up to `limit` entries whose
    /// canonical key starts with `prefix` after separators are ignored.
    /// Reads zero-heap embedded `IORC` index & Top-K tables when present.
    pub fn lookup_prefix(&self, prefix: &str, limit: usize) -> Vec<(String, String, u32)> {
        if let Some(sec) = self.image.pref_index_bytes() {
            return crate::prefix_image::lookup_embedded_prefix(&self.image, sec, prefix, limit);
        }
        let index = self
            .image
            .prefix_keys
            .get_or_init(|| crate::prefix_index::build_prefix(&self.image));
        crate::prefix_index::lookup_prefix(index, &self.image, prefix, limit)
    }

    /// Number of distinct keys.
    pub fn len(&self) -> usize {
        self.image.key_count()
    }

    /// Total number of `(key, hanzi)` entries across all keys.
    pub fn entry_count(&self) -> usize {
        self.image.val_count()
    }

    /// True when there are no keys at all.
    pub fn is_empty(&self) -> bool {
        self.image.key_count() == 0
    }

    /// Sum of entry frequencies across the whole dictionary (at least `1`),
    /// precomputed in the `IORC` header in O(1).
    pub fn total_freq(&self) -> u64 {
        self.image.total_freq()
    }

    /// Linear sequential iterator over `(key, DictEntries)` in sorted key order.
    pub fn iter_entries(&self) -> impl Iterator<Item = (String, DictEntries<'_>)> + '_ {
        self.image.iter_entries()
    }

    /// Iterates over `(key, Vec<(String, u32)>)` pairs in sorted key order.
    /// Prefer [`Dictionary::iter_entries`] on hot paths.
    pub fn iter(&self) -> impl Iterator<Item = (String, Vec<(String, u32)>)> + '_ {
        self.iter_entries()
            .map(|(k, entries)| (k, entries.map(|(h, f)| (h.to_string(), f)).collect()))
    }

    /// Unions `other` into `self` via a single linear sorted merge, summing
    /// frequencies of identical `(key, hanzi)` pairs.
    pub fn merge(&mut self, other: &Dictionary) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            self.image = Arc::clone(&other.image);
            return;
        }
        let a = &self.image;
        let b = &other.image;
        let mut builder = DictImageBuilder::with_capacity(
            a.key_count() + b.key_count(),
            a.val_count() + b.val_count(),
            a.header.blocks_len + b.header.blocks_len,
        );
        let mut ia = a.iter_entries().peekable();
        let mut ib = b.iter_entries().peekable();
        let mut merged_buf: Vec<(String, u32)> = Vec::new();
        while let (Some((ka, _)), Some((kb, _))) = (ia.peek(), ib.peek()) {
            match ka.as_bytes().cmp(kb.as_bytes()) {
                Ordering::Less => {
                    if let Some((k, ents)) = ia.next() {
                        let _ = builder.push_group(k.as_bytes(), ents);
                    }
                }
                Ordering::Greater => {
                    if let Some((k, ents)) = ib.next() {
                        let _ = builder.push_group(k.as_bytes(), ents);
                    }
                }
                Ordering::Equal => {
                    if let (Some((k, ea)), Some((_, eb))) = (ia.next(), ib.next()) {
                        merged_buf.clear();
                        for (h, f) in ea {
                            merged_buf.push((h.to_string(), f));
                        }
                        for (h, f) in eb {
                            insert_or_sum(&mut merged_buf, h.to_string(), f);
                        }
                        sort_values(&mut merged_buf);
                        let _ = builder.push_group(
                            k.as_bytes(),
                            merged_buf.iter().map(|(h, f)| (h.as_str(), *f)),
                        );
                    }
                }
            }
        }
        for (k, ents) in ia {
            let _ = builder.push_group(k.as_bytes(), ents);
        }
        for (k, ents) in ib {
            let _ = builder.push_group(k.as_bytes(), ents);
        }
        if let Ok(image) = builder.finish() {
            self.image = Arc::new(image);
        }
    }
}

fn empty_dict() -> Dictionary {
    Dictionary {
        image: Arc::new(empty_image()),
    }
}

fn build_ior_layers_builder(layers: &[&[u8]]) -> Result<DictImageBuilder, String> {
    if layers.is_empty() {
        return Ok(DictImageBuilder::with_capacity(0, 0, 0));
    }
    let mut overlay: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
    for &extra in &layers[1..] {
        accumulate_ior_into_btree(extra, &mut overlay)?;
    }
    let base = layers[0];
    let (version, pos) = parse_ior_header(base)?;
    if version == IOR_VERSION_V2 {
        return parse_ior_v2_with_overlay(base, pos, overlay);
    }
    let mut full = BTreeMap::new();
    accumulate_ior_v1(base, pos, &mut full)?;
    for (k, vals) in overlay {
        let dest = full.entry(k).or_default();
        for (h, f) in vals {
            insert_or_sum(dest, h, f);
        }
    }
    pack_btree_builder(full)
}

fn parse_ior_header(bytes: &[u8]) -> Result<(u8, usize), String> {
    if bytes.get(0..IOR_MAGIC.len()) != Some(IOR_MAGIC.as_slice()) {
        let found = bytes.get(0..IOR_MAGIC.len()).unwrap_or(&[]);
        return Err(format!(
            "bad magic: expected {:?} (\"IORD\"), found {found:?}",
            IOR_MAGIC
        ));
    }
    let (version, pos) = read_u8(bytes, IOR_MAGIC.len())?;
    match version {
        IOR_VERSION_V1 | IOR_VERSION_V2 => Ok((version, pos)),
        other => Err(format!(
            "unsupported version {other}: expected {IOR_VERSION_V1} or {IOR_VERSION_V2}"
        )),
    }
}

fn accumulate_ior_into_btree(
    bytes: &[u8],
    map: &mut BTreeMap<String, Vec<(String, u32)>>,
) -> Result<(), String> {
    let (version, pos) = parse_ior_header(bytes)?;
    match version {
        IOR_VERSION_V1 => accumulate_ior_v1(bytes, pos, map),
        IOR_VERSION_V2 => accumulate_ior_v2(bytes, pos, map),
        _ => unreachable!(),
    }
}

fn accumulate_ior_v1(
    bytes: &[u8],
    pos: usize,
    map: &mut BTreeMap<String, Vec<(String, u32)>>,
) -> Result<(), String> {
    let (count, mut pos) = read_u32(bytes, pos)?;
    for index in 0..count {
        let entry_no = index + 1;
        let (pinyin, next) =
            read_u32_field(bytes, pos).map_err(|err| format!("entry {entry_no} pinyin: {err}"))?;
        let (hanzi, next) =
            read_u32_field(bytes, next).map_err(|err| format!("entry {entry_no} hanzi: {err}"))?;
        let (freq, next) =
            read_u32(bytes, next).map_err(|err| format!("entry {entry_no} freq: {err}"))?;
        pos = next;
        let key = if is_canonical_key(pinyin) {
            pinyin.to_string()
        } else {
            normalize_key(pinyin)
        };
        insert_or_sum(map.entry(key).or_default(), hanzi.to_string(), freq);
    }
    expect_no_trailing(bytes, pos)
}

fn accumulate_ior_v2(
    bytes: &[u8],
    pos: usize,
    map: &mut BTreeMap<String, Vec<(String, u32)>>,
) -> Result<(), String> {
    let (entry_count, next) = read_u32(bytes, pos)?;
    let (key_count, mut pos) = read_u32(bytes, next)?;
    let mut keys: Vec<(&str, u32)> = Vec::with_capacity(usize::try_from(key_count).unwrap_or(0));
    for index in 0..key_count {
        let (key, values_len, next) =
            read_key_record(bytes, pos).map_err(|err| format!("key {}: {err}", index + 1))?;
        pos = next;
        keys.push((key, values_len));
    }
    let mut total_read = 0usize;
    for (index, (raw_key, values_len)) in keys.into_iter().enumerate() {
        let key = if is_canonical_key(raw_key) {
            raw_key.to_string()
        } else {
            normalize_key(raw_key)
        };
        let vals = map.entry(key).or_default();
        for value_no in 0..values_len {
            let (hanzi, freq, next) = read_value_record_ref(bytes, pos)
                .map_err(|err| format!("key {} value {}: {err}", index + 1, value_no + 1))?;
            pos = next;
            insert_or_sum(vals, hanzi.to_string(), freq);
            total_read += 1;
        }
    }
    check_v2_footer(bytes, pos, entry_count, total_read)
}

fn parse_ior_v2_with_overlay(
    bytes: &[u8],
    pos: usize,
    mut overlay: BTreeMap<String, Vec<(String, u32)>>,
) -> Result<DictImageBuilder, String> {
    let (entry_count, next) = read_u32(bytes, pos)?;
    let (key_count, mut pos) = read_u32(bytes, next)?;
    let mut keys: Vec<(&str, u32)> = Vec::with_capacity(usize::try_from(key_count).unwrap_or(0));
    let mut all_sorted_canonical = true;
    let mut total_key_bytes = 0usize;
    let mut prev_key: Option<&str> = None;
    for index in 0..key_count {
        let (key, values_len, next) =
            read_key_record(bytes, pos).map_err(|err| format!("key {}: {err}", index + 1))?;
        pos = next;
        if all_sorted_canonical
            && (!is_canonical_key(key) || prev_key.is_some_and(|prev| prev >= key))
        {
            all_sorted_canonical = false;
        }
        prev_key = Some(key);
        total_key_bytes += key.len();
        keys.push((key, values_len));
    }
    if all_sorted_canonical {
        return finish_v2_streaming(bytes, pos, entry_count, keys, total_key_bytes, overlay);
    }
    let mut total_read = 0usize;
    for (index, (raw_key, values_len)) in keys.into_iter().enumerate() {
        let key = if is_canonical_key(raw_key) {
            raw_key.to_string()
        } else {
            normalize_key(raw_key)
        };
        let vals = overlay.entry(key).or_default();
        for value_no in 0..values_len {
            let (hanzi, freq, next) = read_value_record_ref(bytes, pos)
                .map_err(|err| format!("key {} value {}: {err}", index + 1, value_no + 1))?;
            pos = next;
            insert_or_sum(vals, hanzi.to_string(), freq);
            total_read += 1;
        }
    }
    check_v2_footer(bytes, pos, entry_count, total_read)?;
    pack_btree_builder(overlay)
}

/// Zero-`String` single-pass streaming converter from sorted canonical `IORD v2`
/// plus optional overlay `BTreeMap` directly into `DictImageBuilder`.
fn finish_v2_streaming(
    bytes: &[u8],
    mut pos: usize,
    entry_count: u32,
    keys: Vec<(&str, u32)>,
    total_key_bytes: usize,
    overlay: BTreeMap<String, Vec<(String, u32)>>,
) -> Result<DictImageBuilder, String> {
    let extra_keys = overlay.len();
    let extra_vals: usize = overlay.values().map(Vec::len).sum();
    let mut builder = DictImageBuilder::with_capacity(
        keys.len() + extra_keys,
        usize::try_from(entry_count).unwrap_or(0) + extra_vals,
        total_key_bytes + extra_keys * 12,
    );
    let mut ov_iter = overlay.into_iter().peekable();
    let mut raw_group: Vec<(&str, u32)> = Vec::new();
    let mut merged_group: Vec<(String, u32)> = Vec::new();
    let mut total_read = 0usize;

    for (index, (key, values_len)) in keys.into_iter().enumerate() {
        let key_no = index + 1;
        while let Some((ov_key, _)) = ov_iter.peek() {
            if ov_key.as_str() < key {
                let (k, mut vals) = ov_iter.next().unwrap();
                sort_values(&mut vals);
                builder.push_group(k.as_bytes(), vals.iter().map(|(h, f)| (h.as_str(), *f)))?;
            } else {
                break;
            }
        }
        raw_group.clear();
        let mut strictly_sorted = true;
        for value_no in 0..values_len {
            let (hanzi, freq, next) = read_value_record_ref(bytes, pos)
                .map_err(|err| format!("key {key_no} value {}: {err}", value_no + 1))?;
            pos = next;
            if let Some(&(prev_h, prev_f)) = raw_group.last() {
                let cmp = prev_f.cmp(&freq).then_with(|| hanzi.cmp(prev_h));
                if cmp != Ordering::Greater || prev_h == hanzi {
                    strictly_sorted = false;
                }
            }
            raw_group.push((hanzi, freq));
        }
        total_read += usize::try_from(values_len).unwrap_or(0);

        let has_overlay_match = ov_iter.peek().is_some_and(|(ov_k, _)| ov_k.as_str() == key);
        if has_overlay_match {
            let (_ov_k, ov_vals) = ov_iter.next().unwrap();
            merged_group.clear();
            for &(h, f) in &raw_group {
                insert_or_sum(&mut merged_group, h.to_string(), f);
            }
            for (h, f) in ov_vals {
                insert_or_sum(&mut merged_group, h, f);
            }
            sort_values(&mut merged_group);
            builder.push_group(
                key.as_bytes(),
                merged_group.iter().map(|(h, f)| (h.as_str(), *f)),
            )?;
        } else if strictly_sorted {
            builder.push_group(key.as_bytes(), raw_group.iter().copied())?;
        } else {
            dedup_and_sort_refs(&mut raw_group);
            builder.push_group(key.as_bytes(), raw_group.iter().copied())?;
        }
    }

    for (k, mut vals) in ov_iter {
        sort_values(&mut vals);
        builder.push_group(k.as_bytes(), vals.iter().map(|(h, f)| (h.as_str(), *f)))?;
    }
    check_v2_footer(bytes, pos, entry_count, total_read)?;
    Ok(builder)
}

fn pack_btree_builder(
    map: BTreeMap<String, Vec<(String, u32)>>,
) -> Result<DictImageBuilder, String> {
    let val_count: usize = map.values().map(Vec::len).sum();
    let key_bytes: usize = map.keys().map(String::len).sum();
    let mut builder = DictImageBuilder::with_capacity(map.len(), val_count, key_bytes);
    for (key, mut vals) in map {
        sort_values(&mut vals);
        builder.push_group(key.as_bytes(), vals.iter().map(|(h, f)| (h.as_str(), *f)))?;
    }
    Ok(builder)
}

fn pack_btree_dict(map: BTreeMap<String, Vec<(String, u32)>>) -> Result<Dictionary, String> {
    let image = pack_btree_builder(map)?.finish()?;
    Ok(Dictionary {
        image: Arc::new(image),
    })
}

fn check_v2_footer(
    bytes: &[u8],
    pos: usize,
    entry_count: u32,
    total_read: usize,
) -> Result<(), String> {
    let stored = usize::try_from(entry_count).unwrap_or(usize::MAX);
    if stored != total_read {
        return Err(format!(
            "entry count mismatch: header says {entry_count}, value area holds {total_read}"
        ));
    }
    expect_no_trailing(bytes, pos)
}

fn read_key_record(bytes: &[u8], pos: usize) -> Result<(&str, u32, usize), String> {
    let (len, after_len) = read_varint(bytes, pos)?;
    let (key, after_key) = read_sized(bytes, after_len, len)?;
    let (values_len, after_count) = read_varint(bytes, after_key)?;
    Ok((key, values_len, after_count))
}

fn read_value_record_ref(bytes: &[u8], pos: usize) -> Result<(&str, u32, usize), String> {
    let (len, after_len) = read_varint(bytes, pos)?;
    let (hanzi, after_hanzi) = read_sized(bytes, after_len, len)?;
    let (freq, after_freq) = read_varint(bytes, after_hanzi)?;
    Ok((hanzi, freq, after_freq))
}

fn expect_no_trailing(bytes: &[u8], pos: usize) -> Result<(), String> {
    if pos != bytes.len() {
        return Err(format!(
            "{} trailing byte(s) after last record (at offset {pos})",
            bytes.len() - pos
        ));
    }
    Ok(())
}

fn read_u8(bytes: &[u8], pos: usize) -> Result<(u8, usize), String> {
    bytes
        .get(pos)
        .map(|value| (*value, pos + 1))
        .ok_or_else(|| truncated(1, pos, bytes.len()))
}

fn read_u32(bytes: &[u8], pos: usize) -> Result<(u32, usize), String> {
    let raw = bytes
        .get(pos..pos.saturating_add(4))
        .ok_or_else(|| truncated(4, pos, bytes.len()))?;
    Ok((
        u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]),
        pos + 4,
    ))
}

fn read_u32_field(bytes: &[u8], pos: usize) -> Result<(&str, usize), String> {
    let (len, pos) = read_u32(bytes, pos)?;
    read_sized(bytes, pos, len)
}

fn read_varint(bytes: &[u8], pos: usize) -> Result<(u32, usize), String> {
    let mut result: u32 = 0;
    let mut shift: u32 = 0;
    let mut cursor = pos;
    loop {
        let Some(&byte) = bytes.get(cursor) else {
            return Err(format!(
                "truncated varint starting at offset {pos}: buffer is {} byte(s)",
                bytes.len()
            ));
        };
        cursor += 1;
        let payload = u32::from(byte & 0x7f);
        if shift >= 28 {
            if byte > 0x0f {
                return Err(format!("varint at offset {pos} exceeds u32 range"));
            }
            return Ok((result | (payload << shift), cursor));
        }
        result |= payload << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            return Ok((result, cursor));
        }
    }
}

fn read_sized(bytes: &[u8], pos: usize, len: u32) -> Result<(&str, usize), String> {
    let len = usize::try_from(len).map_err(|_| format!("string length {len} out of range"))?;
    let end = pos
        .checked_add(len)
        .ok_or_else(|| format!("string length {len} overflows buffer offset {pos}"))?;
    let raw = bytes.get(pos..end).ok_or_else(|| {
        format!(
            "truncated string: need {len} byte(s) at offset {pos}, buffer is {} byte(s)",
            bytes.len()
        )
    })?;
    std::str::from_utf8(raw)
        .map(|value| (value, end))
        .map_err(|err| format!("invalid utf-8 at offset {pos}: {err}"))
}

fn truncated(needed: usize, pos: usize, len: usize) -> String {
    format!("truncated data: need {needed} byte(s) at offset {pos}, buffer is {len} byte(s)")
}

fn sort_values(vals: &mut [(String, u32)]) {
    vals.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

fn insert_or_sum(vals: &mut Vec<(String, u32)>, hanzi: String, freq: u32) {
    match vals.iter_mut().find(|(h, _)| *h == hanzi) {
        Some((_, existing)) => *existing = existing.saturating_add(freq),
        None => vals.push((hanzi, freq)),
    }
}

fn dedup_and_sort_refs<'a>(group: &mut Vec<(&'a str, u32)>) {
    let mut merged: Vec<(&'a str, u32)> = Vec::with_capacity(group.len());
    for (hanzi, freq) in group.drain(..) {
        match merged.iter_mut().find(|(h, _)| *h == hanzi) {
            Some((_, existing)) => *existing = existing.saturating_add(freq),
            None => merged.push((hanzi, freq)),
        }
    }
    merged.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    *group = merged;
}

fn is_canonical_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes[0] == b'\'' || bytes[bytes.len() - 1] == b'\'' {
        return false;
    }
    let mut prev_sep = false;
    for &b in bytes {
        if b == b'\'' {
            if prev_sep {
                return false;
            }
            prev_sep = true;
        } else if b.is_ascii_lowercase() {
            prev_sep = false;
        } else {
            return false;
        }
    }
    true
}

fn normalize_key(key: &str) -> String {
    key.to_lowercase()
        .split(['\'', ' '])
        .filter(|syl| !syl.is_empty())
        .collect::<Vec<_>>()
        .join("'")
}

#[cfg(test)]
#[path = "dict_tests.rs"]
mod tests;
