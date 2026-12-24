//! Secondary lookup indexes (initials and apostrophe-free prefix) over a
//! zero-copy [`crate::dict_image::DictImage`].
//!
//! Both indexes concatenate their ASCII lookup strings into a single `Vec<u8>`
//! arena and store compact `(arena_off, arena_len, slot_idx)` tuples (12 bytes
//! per key, zero per-key heap allocations).

use crate::dict_image::DictImage;

/// Arena-backed initials index (`ni'hao` -> `nh`) sorted by `(initials, key)`.
#[derive(Debug, Clone, Default)]
pub(crate) struct InitialsIndex {
    buf: Vec<u8>,
    rows: Vec<(u32, u16, u32)>,
}

/// Arena-backed apostrophe-free prefix index (`ni'hao` -> `nihao`) sorted by
/// `(flat, key)`.
#[derive(Debug, Clone, Default)]
pub(crate) struct PrefixIndex {
    buf: Vec<u8>,
    rows: Vec<(u32, u16, u32)>,
}

fn arena_slice(buf: &[u8], off: u32, len: u16) -> &str {
    let start = off as usize;
    let end = start + usize::from(len);
    std::str::from_utf8(&buf[start..end]).unwrap_or("")
}

/// Builds the initials index over all canonical dictionary slots.
pub(crate) fn build_initials(image: &DictImage) -> InitialsIndex {
    let count = image.key_count();
    let mut buf = Vec::with_capacity(count * 4);
    let mut rows = Vec::with_capacity(count);
    image.for_each_key(|idx, key_bytes, _| {
        let key = std::str::from_utf8(key_bytes).unwrap_or("");
        let offset = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let before = buf.len();
        for syl in key.split('\'') {
            if let Some(ch) = syl.chars().next() {
                let mut enc = [0u8; 4];
                buf.extend_from_slice(ch.encode_utf8(&mut enc).as_bytes());
            }
        }
        let len = u16::try_from(buf.len() - before).unwrap_or(u16::MAX);
        rows.push((offset, len, idx as u32));
    });
    rows.sort_unstable_by(|a, b| {
        let a_init = &buf[a.0 as usize..a.0 as usize + usize::from(a.1)];
        let b_init = &buf[b.0 as usize..b.0 as usize + usize::from(b.1)];
        // `DictImage` keys are already sorted by key, so slot index order == key order.
        a_init.cmp(b_init).then_with(|| a.2.cmp(&b.2))
    });
    InitialsIndex { buf, rows }
}

/// Up to `limit` canonical keys whose initials string starts with `prefix`,
/// returned in key lexicographic order.
pub(crate) fn lookup_initials(
    index: &InitialsIndex,
    image: &DictImage,
    prefix: &str,
    limit: usize,
) -> Vec<String> {
    if prefix.is_empty() || limit == 0 {
        return Vec::new();
    }
    let start = index
        .rows
        .partition_point(|&(off, len, _)| arena_slice(&index.buf, off, len) < prefix);
    let mut keys: Vec<String> = Vec::new();
    for &(off, len, slot_idx) in &index.rows[start..] {
        if !arena_slice(&index.buf, off, len).starts_with(prefix) {
            break;
        }
        keys.push(image.key_string(slot_idx as usize));
    }
    keys.sort_unstable();
    keys.truncate(limit);
    keys
}

/// Builds the apostrophe-free prefix index over all canonical dictionary slots.
pub(crate) fn build_prefix(image: &DictImage) -> PrefixIndex {
    let count = image.key_count();
    let mut buf = Vec::with_capacity(count.saturating_mul(12));
    let mut rows = Vec::with_capacity(count);
    image.for_each_key(|idx, key, _| {
        let offset = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let before = buf.len();
        buf.extend(key.iter().copied().filter(|&b| b != b'\''));
        let len = u16::try_from(buf.len() - before).unwrap_or(u16::MAX);
        rows.push((offset, len, idx as u32));
    });
    rows.sort_unstable_by(|a, b| {
        let a_flat = &buf[a.0 as usize..a.0 as usize + usize::from(a.1)];
        let b_flat = &buf[b.0 as usize..b.0 as usize + usize::from(b.1)];
        a_flat.cmp(b_flat).then_with(|| a.2.cmp(&b.2))
    });
    PrefixIndex { buf, rows }
}

/// Up to `limit` highest-frequency entries whose key starts with `prefix`
/// after separators are removed. One entry per key, deduped by hanzi.
pub(crate) fn lookup_prefix(
    index: &PrefixIndex,
    image: &DictImage,
    prefix: &str,
    limit: usize,
) -> Vec<(String, String, u32)> {
    if limit == 0 {
        return Vec::new();
    }
    let flat: String = prefix.chars().filter(|ch| *ch != '\'').collect();
    if flat.is_empty() || !flat.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return Vec::new();
    }
    let start = index
        .rows
        .partition_point(|&(off, len, _)| arena_slice(&index.buf, off, len) < flat.as_str());
    let mut hits: Vec<(u32, String, &str)> = Vec::new();
    for &(off, len, slot_idx) in &index.rows[start..] {
        if !arena_slice(&index.buf, off, len).starts_with(flat.as_str()) {
            break;
        }
        if let Some((key, hanzi, freq)) = image.key_and_top_entry(slot_idx as usize) {
            hits.push((freq, key, hanzi));
        }
    }
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(b.2))
    });
    let mut out: Vec<(String, String, u32)> = Vec::new();
    for (freq, key, hanzi) in hits {
        if out.iter().any(|(_, text, _)| text == hanzi) {
            continue;
        }
        out.push((key, hanzi.to_string(), freq));
        if out.len() == limit {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::dict::Dictionary;

    #[test]
    fn prefix_matches_ignore_apostrophes_and_rank_by_frequency() {
        let dict = Dictionary::from_tsv(
            "ni\t你\t100\nna\t那\t90\nni'hao\t你好\t200\nni'hai\t你害\t80\nxian\t先\t70\nxi'an\t西安\t60\n",
        )
        .unwrap();
        assert_eq!(
            dict.lookup_prefix("n", 2),
            vec![
                ("ni'hao".to_string(), "你好".to_string(), 200),
                ("ni".to_string(), "你".to_string(), 100),
            ]
        );
        assert_eq!(
            dict.lookup_prefix("nih", 10),
            vec![
                ("ni'hao".to_string(), "你好".to_string(), 200),
                ("ni'hai".to_string(), "你害".to_string(), 80),
            ]
        );
        assert_eq!(dict.lookup_prefix("ni'h", 10).len(), 2);
        assert!(dict.lookup_prefix("NI", 10).is_empty());
        assert!(dict.lookup_prefix("", 10).is_empty());
        assert!(dict.lookup_prefix("n", 0).is_empty());
    }

    #[test]
    fn flat_collisions_are_both_reachable() {
        let dict = Dictionary::from_tsv("xian\t先\t70\nxi'an\t西安\t60\n").unwrap();
        let hits = dict.lookup_prefix("xian", 10);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|(_, text, _)| text == "先"));
        assert!(hits.iter().any(|(_, text, _)| text == "西安"));
    }
}
