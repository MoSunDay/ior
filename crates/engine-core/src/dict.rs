//! Static pinyin-to-hanzi dictionary.
//!
//! A [`Dictionary`] stores one map from a **canonical** pinyin key
//! (syllables joined by `'`, lowercased, separators folded) to
//! `(hanzi, freq)` entries sorted by frequency descending, then hanzi
//! ascending. Since P1 no fuzzy rules are baked into the keys: fuzzy
//! matching happens at query time in [`crate::spelling`]/[`crate::decoder`],
//! which probe every spelling variant of the typed input against the
//! canonical keys kept here.
//!
//! A secondary **initials index** (`BTreeMap<String, Vec<String>>`) maps the
//! first letters of each syllable of a key (`ni'hao` -> `nh`, `xi'an` -> `xa`)
//! to the keys sharing them, powering simplified-pinyin (简拼) lookups via
//! [`Dictionary::lookup_initials`]. A third index stores every key sorted by
//! its separator-free spelling (`ni'hao` -> `nihao`) so unfinished inputs
//! such as `nih` can still offer the longest matching vocabulary entries via
//! [`Dictionary::lookup_prefix`].

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// One key entry in the flat sorted dictionary table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct KeySlot {
    pub(crate) key_off: u32,
    pub(crate) key_len: u16,
    pub(crate) val_off: u32,
    pub(crate) val_len: u32,
}

/// Magic bytes at the start of every `.ior` file (matches dict-tools).
const IOR_MAGIC: &[u8; 4] = b"IORD";

/// `.ior` format version 2: grouped key-index layout (matches dict-tools).
const IOR_VERSION_V2: u8 = 2;

/// `.ior` format version 1: legacy flat per-entry layout (matches
/// dict-tools files built before the v2 switch; still readable).
const IOR_VERSION_V1: u8 = 1;

/// Parses a `.ior` binary (v2 grouped layout or legacy v1 flat layout) into a
/// flat sorted [`Dictionary`]. Byte-for-byte compatible with `dict_tools::format`.
fn parse_ior_dict(bytes: &[u8]) -> Result<Dictionary, String> {
    if bytes.get(0..IOR_MAGIC.len()) != Some(IOR_MAGIC.as_slice()) {
        let found = bytes.get(0..IOR_MAGIC.len()).unwrap_or(&[]);
        return Err(format!(
            "bad magic: expected {:?} (\"IORD\"), found {found:?}",
            IOR_MAGIC
        ));
    }
    let (version, pos) = read_u8(bytes, IOR_MAGIC.len())?;
    match version {
        IOR_VERSION_V1 => parse_ior_v1_dict(bytes, pos),
        IOR_VERSION_V2 => parse_ior_v2_dict(bytes, pos),
        other => Err(format!(
            "unsupported version {other}: expected {IOR_VERSION_V1} or {IOR_VERSION_V2}"
        )),
    }
}

/// Legacy v1: `entry_count u32`, then per entry `pinyin_len u32 | pinyin |
/// hanzi_len u32 | hanzi | freq u32`.
fn parse_ior_v1_dict(bytes: &[u8], pos: usize) -> Result<Dictionary, String> {
    let (count, mut pos) = read_u32(bytes, pos)?;
    let mut map: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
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
    expect_no_trailing(bytes, pos)?;
    Ok(pack_btree(map))
}

/// v2: `entry_count u32 | key_count u32`, then key index, then value area.
/// Uses a zero-hash direct pack when keys are already canonical and strictly
/// sorted (100% of `dict-tools` output), falling back to a `BTreeMap` otherwise.
fn parse_ior_v2_dict(bytes: &[u8], pos: usize) -> Result<Dictionary, String> {
    let (entry_count, next) = read_u32(bytes, pos)?;
    let (key_count, mut pos) = read_u32(bytes, next)?;
    let key_cap = usize::try_from(key_count).unwrap_or(0);
    let mut keys: Vec<(&str, u32)> = Vec::with_capacity(key_cap);
    let mut all_sorted_canonical = true;
    let mut total_key_bytes: usize = 0;
    let mut prev_key: Option<&str> = None;
    for index in 0..key_count {
        let key_no = index + 1;
        let (key, values_len, next) =
            read_key_record(bytes, pos).map_err(|err| format!("key {key_no}: {err}"))?;
        pos = next;
        if all_sorted_canonical
            && (!is_canonical_key(key)
                || prev_key.is_some_and(|prev| prev >= key)
                || u16::try_from(key.len()).is_err())
        {
            all_sorted_canonical = false;
        }
        prev_key = Some(key);
        total_key_bytes += key.len();
        keys.push((key, values_len));
    }
    if all_sorted_canonical {
        return finish_v2_fast(bytes, pos, entry_count, keys, total_key_bytes);
    }
    finish_v2_general(bytes, pos, entry_count, keys)
}

fn finish_v2_fast(
    bytes: &[u8],
    mut pos: usize,
    entry_count: u32,
    keys: Vec<(&str, u32)>,
    total_key_bytes: usize,
) -> Result<Dictionary, String> {
    let mut key_buf = Vec::with_capacity(total_key_bytes);
    let mut slots = Vec::with_capacity(keys.len());
    let mut values: Vec<(String, u32)> =
        Vec::with_capacity(usize::try_from(entry_count).unwrap_or(0));
    let mut total_read: usize = 0;
    for (index, (key, values_len)) in keys.into_iter().enumerate() {
        let key_no = index + 1;
        let key_off = u32::try_from(key_buf.len()).unwrap_or(u32::MAX);
        key_buf.extend_from_slice(key.as_bytes());
        let val_start = values.len();
        let mut strictly_sorted = true;
        for value_no in 0..values_len {
            let (hanzi, freq, next) = read_value_record(bytes, pos)
                .map_err(|err| format!("key {key_no} value {}: {err}", value_no + 1))?;
            pos = next;
            if values.len() > val_start {
                let (prev_h, prev_f) = &values[values.len() - 1];
                let cmp = prev_f.cmp(&freq).then_with(|| hanzi.cmp(prev_h));
                if cmp != std::cmp::Ordering::Greater || prev_h == &hanzi {
                    strictly_sorted = false;
                }
            }
            values.push((hanzi, freq));
        }
        total_read += usize::try_from(values_len).unwrap_or(0);
        if !strictly_sorted {
            let mut group: Vec<(String, u32)> = values.drain(val_start..).collect();
            dedup_and_sort(&mut group);
            values.extend(group);
        }
        slots.push(KeySlot {
            key_off,
            key_len: key.len() as u16,
            val_off: u32::try_from(val_start).unwrap_or(u32::MAX),
            val_len: u32::try_from(values.len() - val_start).unwrap_or(u32::MAX),
        });
    }
    check_v2_footer(bytes, pos, entry_count, total_read)?;
    Ok(Dictionary {
        key_buf,
        slots,
        values,
        total_freq: OnceLock::new(),
        initials: OnceLock::new(),
        prefix_keys: OnceLock::new(),
    })
}

fn finish_v2_general(
    bytes: &[u8],
    mut pos: usize,
    entry_count: u32,
    keys: Vec<(&str, u32)>,
) -> Result<Dictionary, String> {
    let mut map: BTreeMap<String, Vec<(String, u32)>> = BTreeMap::new();
    let mut total_read: usize = 0;
    for (index, (raw_key, values_len)) in keys.into_iter().enumerate() {
        let key_no = index + 1;
        let key = if is_canonical_key(raw_key) {
            raw_key.to_string()
        } else {
            normalize_key(raw_key)
        };
        let vals = map.entry(key).or_default();
        for value_no in 0..values_len {
            let (hanzi, freq, next) = read_value_record(bytes, pos)
                .map_err(|err| format!("key {key_no} value {}: {err}", value_no + 1))?;
            pos = next;
            insert_or_sum(vals, hanzi, freq);
            total_read += 1;
        }
    }
    check_v2_footer(bytes, pos, entry_count, total_read)?;
    Ok(pack_btree(map))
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

/// One key-index record: `varint(len) key-utf8 varint(values_len)`.
fn read_key_record(bytes: &[u8], pos: usize) -> Result<(&str, u32, usize), String> {
    let (len, after_len) = read_varint(bytes, pos)?;
    let (key, after_key) = read_sized(bytes, after_len, len)?;
    let (values_len, after_count) = read_varint(bytes, after_key)?;
    Ok((key, values_len, after_count))
}

/// One value record: `varint(len) hanzi-utf8 varint(freq)`.
fn read_value_record(bytes: &[u8], pos: usize) -> Result<(String, u32, usize), String> {
    let (len, after_len) = read_varint(bytes, pos)?;
    let (hanzi, after_hanzi) = read_sized(bytes, after_len, len)?;
    let (freq, after_freq) = read_varint(bytes, after_hanzi)?;
    Ok((hanzi.to_string(), freq, after_freq))
}

/// Reject trailing bytes after the last record.
fn expect_no_trailing(bytes: &[u8], pos: usize) -> Result<(), String> {
    if pos != bytes.len() {
        return Err(format!(
            "{} trailing byte(s) after last record (at offset {pos})",
            bytes.len() - pos
        ));
    }
    Ok(())
}

/// Read one byte at `pos`; returns `(value, next_pos)`.
fn read_u8(bytes: &[u8], pos: usize) -> Result<(u8, usize), String> {
    bytes
        .get(pos)
        .map(|value| (*value, pos + 1))
        .ok_or_else(|| truncated(1, pos, bytes.len()))
}

/// Read one little-endian u32 at `pos`; returns `(value, next_pos)`.
fn read_u32(bytes: &[u8], pos: usize) -> Result<(u32, usize), String> {
    let raw = bytes
        .get(pos..pos.saturating_add(4))
        .ok_or_else(|| truncated(4, pos, bytes.len()))?;
    let mut buf = [0u8; 4];
    buf.copy_from_slice(raw);
    Ok((u32::from_le_bytes(buf), pos + 4))
}

/// Read one u32-length-prefixed utf8 field (v1 layout).
fn read_u32_field(bytes: &[u8], pos: usize) -> Result<(&str, usize), String> {
    let (len, pos) = read_u32(bytes, pos)?;
    read_sized(bytes, pos, len)
}

/// Read one LEB128 u32 varint at `pos` (v2 layout); strict about the
/// 5-byte / 4-payload-bit u32 limit.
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
            // Fifth (final) group: only four payload bits fit into a u32.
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

/// Read `len` utf8 bytes at `pos`, validating the length against the buffer.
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

/// Describe a truncated read.
fn truncated(needed: usize, pos: usize, len: usize) -> String {
    format!("truncated data: need {needed} byte(s) at offset {pos}, buffer is {len} byte(s)")
}

/// Pinyin key -> `(hanzi, freq)` entries, freq desc / hanzi asc, stored in a
/// compact sorted arena with lazily initialized initials and prefix indexes.
#[derive(Debug, Clone)]
pub struct Dictionary {
    key_buf: Vec<u8>,
    slots: Vec<KeySlot>,
    values: Vec<(String, u32)>,
    total_freq: OnceLock<u64>,
    initials: OnceLock<crate::prefix_index::InitialsIndex>,
    prefix_keys: OnceLock<crate::prefix_index::PrefixIndex>,
}

impl Dictionary {
    fn key_bytes(&self, slot: KeySlot) -> &[u8] {
        let start = slot.key_off as usize;
        &self.key_buf[start..start + usize::from(slot.key_len)]
    }

    fn key_str(&self, slot: KeySlot) -> &str {
        std::str::from_utf8(self.key_bytes(slot)).unwrap_or("")
    }

    fn val_slice(&self, slot: KeySlot) -> &[(String, u32)] {
        let start = slot.val_off as usize;
        &self.values[start..start + slot.val_len as usize]
    }

    /// Parses TSV text: `pinyin<TAB>hanzi<TAB>freq` per line. The frequency
    /// field is optional (default 1). Blank lines and lines starting with
    /// `#` are skipped. Pinyin separators may be `'` or spaces (normalized
    /// to `'`); everything is lowercased. Keys stay **canonical** — no fuzzy
    /// rules are applied here (fuzzy matching is query-side, see
    /// [`crate::spelling`]). Duplicate `(key, hanzi)` pairs have their
    /// frequencies summed. Returns `Err` with the 1-based line number on
    /// malformed lines.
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
        Ok(pack_btree(map))
    }

    /// The builtin core dictionary (`assets/core.tsv`).
    pub fn builtin() -> Dictionary {
        Self::from_tsv(include_str!("../assets/core.tsv"))
            .expect("builtin core.tsv must be well-formed")
    }

    /// Loads a `.ior` binary dictionary (v2 grouped layout or legacy v1
    /// flat layout, byte-identical to what `dict-tools` writes). Keys are
    /// normalized exactly like [`Dictionary::from_tsv`] — lowercase,
    /// separators folded to `'`, no fuzzy rules — and duplicate
    /// `(key, hanzi)` frequencies are summed, so `.ior` and TSV sources of
    /// the same data behave identically.
    pub fn from_ior_bytes(bytes: &[u8]) -> Result<Dictionary, String> {
        parse_ior_dict(bytes)
    }

    /// Loads and overlays `.ior` layers in the given order (base first,
    /// then domain, then user dictionaries). Semantically equivalent to
    /// loading each layer with [`Dictionary::from_ior_bytes`] and
    /// [`Dictionary::merge`]-ing them in order: frequencies of identical
    /// `(key, hanzi)` pairs add up. An empty layer list yields an empty
    /// dictionary.
    pub fn from_ior_layers(layers: &[&[u8]]) -> Result<Dictionary, String> {
        let mut combined: Option<Dictionary> = None;
        for bytes in layers {
            let layer = Self::from_ior_bytes(bytes)?;
            combined = match combined {
                Some(mut acc) => {
                    acc.merge(&layer);
                    Some(acc)
                }
                None => Some(layer),
            };
        }
        Ok(combined.unwrap_or_else(empty_dict))
    }

    /// Looks up a joined key (`ni'hao`, `xian`, ...) after folding it to
    /// the canonical form (lowercase, separators collapsed), so both raw
    /// and pre-normalized keys work. Fuzzy spellings are **not** matched
    /// here: the caller expands them with [`crate::spelling::key_variants`].
    pub fn lookup(&self, key: &str) -> Option<&[(String, u32)]> {
        let query_owned;
        let query = if is_canonical_key(key) {
            key.as_bytes()
        } else {
            query_owned = normalize_key(key);
            query_owned.as_bytes()
        };
        let idx = self
            .slots
            .binary_search_by(|&slot| self.key_bytes(slot).cmp(query))
            .ok()?;
        Some(self.val_slice(self.slots[idx]))
    }

    /// Simplified-pinyin (简拼) probe: up to `limit` canonical keys whose
    /// initials string (`ni'hao` -> `nh`) starts with `prefix`, in key
    /// lexicographic order. An empty prefix matches nothing.
    pub fn lookup_initials(&self, prefix: &str, limit: usize) -> Vec<&str> {
        let index = self
            .initials
            .get_or_init(|| crate::prefix_index::build_initials(&self.key_buf, &self.slots));
        crate::prefix_index::lookup_initials(index, &self.key_buf, &self.slots, prefix, limit)
    }

    /// Prefix fallback for unfinished input: up to `limit` entries whose
    /// canonical key starts with `prefix` after separators are ignored
    /// (`nih` reaches `ni'hao`, `n` reaches every `n*` syllable). See
    /// [`crate::prefix_index`].
    pub fn lookup_prefix(&self, prefix: &str, limit: usize) -> Vec<(String, String, u32)> {
        let index = self
            .prefix_keys
            .get_or_init(|| crate::prefix_index::build_prefix(&self.key_buf, &self.slots));
        crate::prefix_index::lookup_prefix(
            index,
            &self.key_buf,
            &self.slots,
            &self.values,
            prefix,
            limit,
        )
    }

    /// Number of distinct keys.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// True when there are no keys at all.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Sum of entry frequencies across the whole dictionary (at least `1`),
    /// cached lazily so lattice word probabilities `freq / total_freq` stay
    /// normalized across dictionaries of any size.
    pub fn total_freq(&self) -> u64 {
        *self.total_freq.get_or_init(|| {
            self.values
                .iter()
                .fold(0u64, |acc, (_, f)| acc.saturating_add(u64::from(*f)))
                .max(1)
        })
    }

    /// Iterates over `(key, entries)` pairs in sorted key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[(String, u32)])> + '_ {
        self.slots
            .iter()
            .map(|&slot| (self.key_str(slot), self.val_slice(slot)))
    }

    /// Unions `other` into `self` via a linear sorted merge, summing
    /// frequencies of identical `(key, hanzi)` pairs.
    pub fn merge(&mut self, other: &Dictionary) {
        if other.is_empty() {
            return;
        }
        let mut key_buf = Vec::with_capacity(self.key_buf.len() + other.key_buf.len());
        let mut slots = Vec::with_capacity(self.slots.len() + other.slots.len());
        let mut values = Vec::with_capacity(self.values.len() + other.values.len());
        let (mut i, mut j) = (0usize, 0usize);
        while i < self.slots.len() && j < other.slots.len() {
            let sa = self.slots[i];
            let sb = other.slots[j];
            match self.key_bytes(sa).cmp(other.key_bytes(sb)) {
                std::cmp::Ordering::Less => {
                    push_slot(
                        &mut key_buf,
                        &mut slots,
                        &mut values,
                        self.key_bytes(sa),
                        self.val_slice(sa),
                    );
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    push_slot(
                        &mut key_buf,
                        &mut slots,
                        &mut values,
                        other.key_bytes(sb),
                        other.val_slice(sb),
                    );
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    let mut merged: Vec<(String, u32)> = self.val_slice(sa).to_vec();
                    for (hanzi, freq) in other.val_slice(sb) {
                        insert_or_sum(&mut merged, hanzi.clone(), *freq);
                    }
                    sort_values(&mut merged);
                    push_slot(
                        &mut key_buf,
                        &mut slots,
                        &mut values,
                        self.key_bytes(sa),
                        &merged,
                    );
                    i += 1;
                    j += 1;
                }
            }
        }
        for &sa in &self.slots[i..] {
            push_slot(
                &mut key_buf,
                &mut slots,
                &mut values,
                self.key_bytes(sa),
                self.val_slice(sa),
            );
        }
        for &sb in &other.slots[j..] {
            push_slot(
                &mut key_buf,
                &mut slots,
                &mut values,
                other.key_bytes(sb),
                other.val_slice(sb),
            );
        }
        self.key_buf = key_buf;
        self.slots = slots;
        self.values = values;
        self.total_freq = OnceLock::new();
        self.initials = OnceLock::new();
        self.prefix_keys = OnceLock::new();
    }
}

fn empty_dict() -> Dictionary {
    Dictionary {
        key_buf: Vec::new(),
        slots: Vec::new(),
        values: Vec::new(),
        total_freq: OnceLock::new(),
        initials: OnceLock::new(),
        prefix_keys: OnceLock::new(),
    }
}

fn push_slot(
    key_buf: &mut Vec<u8>,
    slots: &mut Vec<KeySlot>,
    values: &mut Vec<(String, u32)>,
    key: &[u8],
    vals: &[(String, u32)],
) {
    let key_off = u32::try_from(key_buf.len()).unwrap_or(u32::MAX);
    key_buf.extend_from_slice(key);
    let val_off = u32::try_from(values.len()).unwrap_or(u32::MAX);
    values.extend_from_slice(vals);
    slots.push(KeySlot {
        key_off,
        key_len: u16::try_from(key.len()).unwrap_or(u16::MAX),
        val_off,
        val_len: u32::try_from(vals.len()).unwrap_or(u32::MAX),
    });
}

fn pack_btree(map: BTreeMap<String, Vec<(String, u32)>>) -> Dictionary {
    let mut key_buf = Vec::new();
    let mut slots = Vec::with_capacity(map.len());
    let mut values = Vec::new();
    for (key, mut vals) in map {
        sort_values(&mut vals);
        let key_off = u32::try_from(key_buf.len()).unwrap_or(u32::MAX);
        key_buf.extend_from_slice(key.as_bytes());
        let val_off = u32::try_from(values.len()).unwrap_or(u32::MAX);
        let val_len = u32::try_from(vals.len()).unwrap_or(u32::MAX);
        values.extend(vals);
        slots.push(KeySlot {
            key_off,
            key_len: u16::try_from(key.len()).unwrap_or(u16::MAX),
            val_off,
            val_len,
        });
    }
    Dictionary {
        key_buf,
        slots,
        values,
        total_freq: OnceLock::new(),
        initials: OnceLock::new(),
        prefix_keys: OnceLock::new(),
    }
}

/// Sorts entries by frequency descending, then hanzi ascending.
fn sort_values(vals: &mut [(String, u32)]) {
    vals.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
}

/// Inserts `(hanzi, freq)` into `vals`, summing frequency on duplicate hanzi.
fn insert_or_sum(vals: &mut Vec<(String, u32)>, hanzi: String, freq: u32) {
    match vals.iter_mut().find(|(h, _)| *h == hanzi) {
        Some((_, existing)) => *existing = existing.saturating_add(freq),
        None => vals.push((hanzi, freq)),
    }
}

/// Deduplicates identical hanzi entries in `group` (summing frequencies) and
/// sorts by frequency descending, then hanzi ascending.
fn dedup_and_sort(group: &mut Vec<(String, u32)>) {
    let mut merged: Vec<(String, u32)> = Vec::with_capacity(group.len());
    for (hanzi, freq) in group.drain(..) {
        insert_or_sum(&mut merged, hanzi, freq);
    }
    sort_values(&mut merged);
    *group = merged;
}

/// Fast check: true when `key` is already lowercase canonical (`[a-z]` and
/// single internal `'` separators), avoiding allocations on the hot path.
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

/// Builds a dictionary key in canonical form: lowercase, separators
/// (`'` or space) normalized to `'`, empty segments dropped. No fuzzy
/// rules are applied — that is query-side work ([`crate::spelling`]).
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
