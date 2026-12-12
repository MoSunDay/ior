//! Multi-source dictionary bundling, cleaning, frequency calibration, and
//! deduplication (`dict-tools bundle`).
//!
//! Accepts any mix of `.ior` binary files, ior TSV files, and Rime
//! `.dict.yaml` files. Supports phrase length limits, multi-char frequency
//! floor & outlier clamping (so rare/anomalous upstream weights cannot outrank
//! everyday words), OpenCC t2s simplification, and Mandarin syllable hygiene.

use std::fs;

use crate::format::{self, canonical_pinyin, Entry};
use crate::simplify;
use crate::source;
use crate::syllables;

/// Anchor everyday words verified against rare-word dominance regressions.
const COMMON_ANCHORS: &[(&str, &str)] = &[
    ("wo'men", "我们"),
    ("ke'yi", "可以"),
    ("yin'wei", "因为"),
    ("jiu'shi", "就是"),
    ("yi'ge", "一个"),
    ("zhe'ge", "这个"),
    ("dan'shi", "但是"),
    ("ru'guo", "如果"),
    ("ni'hao", "你好"),
    ("zhong'guo", "中国"),
];

/// Cleaning and normalization options for [`bundle_files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleOptions {
    /// Drop phrases longer than `max_len` Unicode scalars (`0` = no limit).
    pub max_len: usize,
    /// Drop multi-character phrases with raw frequency `< min_freq` (`0` = keep all).
    /// Single characters are always preserved so rare GB chars remain typable.
    pub min_freq: u32,
    /// Clamp incoming multi-character phrase frequencies to `<= max_phrase_freq`
    /// (`0` = no clamp), preventing upstream outlier weights from distorting ranks.
    pub max_phrase_freq: u32,
    /// Multiply incoming text-source frequencies by `scale` (`>= 1`).
    pub scale: u32,
    /// Convert traditional Hanzi to simplified via bundled OpenCC t2s tables.
    pub simplify: bool,
    /// Skip malformed rows and non-Mandarin syllable keys instead of aborting.
    pub lenient: bool,
}

impl Default for BundleOptions {
    fn default() -> Self {
        BundleOptions {
            max_len: 0,
            min_freq: 0,
            max_phrase_freq: 0,
            scale: 1,
            simplify: false,
            lenient: false,
        }
    }
}

/// Summary metrics reported by [`bundle_files`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BundleStats {
    pub files: usize,
    pub raw_entries: usize,
    pub kept_entries: usize,
    pub skipped_rows: usize,
    pub filtered_entries: usize,
    pub clamped_entries: usize,
    pub simplified: usize,
    pub keys: usize,
    pub bytes: usize,
    /// Non-empty when an everyday anchor word lost rank #1 for its key.
    pub common_warnings: Vec<String>,
}

/// Distinguishes IO failures (CLI exit 2) from format/content errors (exit 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleError {
    Io(String),
    Format(String),
}

/// Loads, cleans, merges, optionally simplifies, and writes an `.ior` v2 file.
pub fn bundle_files(
    inputs: &[String],
    output: &str,
    opts: &BundleOptions,
) -> Result<BundleStats, BundleError> {
    if inputs.is_empty() {
        return Err(BundleError::Format(
            "bundle requires at least one input file".to_string(),
        ));
    }
    let scale = opts.scale.max(1);
    let mut stats = BundleStats {
        files: inputs.len(),
        ..BundleStats::default()
    };
    let mut combined: Vec<Entry> = Vec::new();

    for path in inputs {
        let bytes = fs::read(path)
            .map_err(|err| BundleError::Io(format!("cannot read '{path}': {err}")))?;
        if bytes.starts_with(format::MAGIC) {
            let entries = format::deserialize(&bytes)
                .map_err(|err| BundleError::Format(format!("{path}: {err}")))?;
            stats.raw_entries += entries.len();
            filter_into(entries, opts, 1, &mut combined, &mut stats);
            continue;
        }
        let text = String::from_utf8(bytes)
            .map_err(|err| BundleError::Format(format!("{path}: invalid UTF-8: {err}")))?;
        let (entries, skipped) = parse_text_source(&text, opts.lenient)
            .map_err(|err| BundleError::Format(format!("{path}: {err}")))?;
        stats.raw_entries += entries.len();
        stats.skipped_rows += skipped;
        filter_into(entries, opts, scale, &mut combined, &mut stats);
    }

    let mut normalized = format::normalize(combined);
    if opts.simplify {
        let simplifier = simplify::bundled()
            .map_err(|err| BundleError::Format(format!("bundled OpenCC data: {err}")))?;
        stats.simplified = simplify::simplify_entries(&mut normalized, &simplifier);
        normalized = format::normalize(normalized);
    }
    stats.common_warnings = check_common_anchors(&normalized);

    let encoded = format::serialize(&normalized);
    fs::write(output, &encoded)
        .map_err(|err| BundleError::Io(format!("cannot write '{output}': {err}")))?;

    stats.kept_entries = normalized.len();
    stats.keys = distinct_keys(&normalized);
    stats.bytes = encoded.len();
    Ok(stats)
}

fn filter_into(
    entries: Vec<Entry>,
    opts: &BundleOptions,
    scale: u32,
    out: &mut Vec<Entry>,
    stats: &mut BundleStats,
) {
    for mut entry in entries {
        let char_len = entry.hanzi.chars().count();
        if opts.max_len > 0 && char_len > opts.max_len {
            stats.filtered_entries += 1;
            continue;
        }
        if opts.min_freq > 0 && char_len > 1 && entry.freq < opts.min_freq {
            stats.filtered_entries += 1;
            continue;
        }
        if opts.lenient && !syllables::all_valid_syllables(&entry.pinyin) {
            stats.skipped_rows += 1;
            continue;
        }
        if opts.max_phrase_freq > 0 && char_len > 1 && entry.freq > opts.max_phrase_freq {
            entry.freq = opts.max_phrase_freq;
            stats.clamped_entries += 1;
        }
        entry.freq = entry.freq.max(1).saturating_mul(scale);
        out.push(entry);
    }
}

/// Verifies that everyday anchor words present in `normalized` hold rank #1.
fn check_common_anchors(normalized: &[Entry]) -> Vec<String> {
    let mut warnings = Vec::new();
    for &(key, expected) in COMMON_ANCHORS {
        let start = normalized.partition_point(|e| e.pinyin.as_str() < key);
        if let Some(top) = normalized.get(start).filter(|e| e.pinyin == key) {
            let present = normalized[start..]
                .iter()
                .take_while(|e| e.pinyin == key)
                .any(|e| e.hanzi == expected);
            if present && top.hanzi != expected {
                warnings.push(format!(
                    "{key}: top-1 is '{}' ({}) instead of '{expected}'",
                    top.hanzi, top.freq
                ));
            }
        }
    }
    warnings
}

/// Parses either a Rime `dict.yaml` or ior TSV text source.
pub fn parse_text_source(text: &str, lenient: bool) -> Result<(Vec<Entry>, usize), String> {
    if !lenient {
        let src = source::load_source(text)?;
        return Ok((src.entries, 0));
    }
    let is_rime = source::is_rime_dict(text);
    let mut in_table = !is_rime;
    let mut entries = Vec::new();
    let mut skipped = 0usize;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if !in_table {
            if trimmed == "..." {
                in_table = true;
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        match parse_lenient_line(raw_line, is_rime) {
            Some(entry) => entries.push(entry),
            None => skipped += 1,
        }
    }
    Ok((entries, skipped))
}

fn parse_lenient_line(raw_line: &str, is_rime: bool) -> Option<Entry> {
    let fields: Vec<&str> = raw_line.split('\t').map(str::trim).collect();
    if fields.len() < 2 {
        return None;
    }
    let (raw_pinyin, hanzi, raw_freq) = if is_rime {
        (fields[1], fields[0], fields.get(2).copied())
    } else {
        (fields[0], fields[1], fields.get(2).copied())
    };
    if hanzi.is_empty() || hanzi.chars().any(char::is_control) {
        return None;
    }
    let pinyin = canonical_pinyin(raw_pinyin);
    if !syllables::all_valid_syllables(&pinyin) {
        return None;
    }
    let freq = parse_lenient_freq(raw_freq)?;
    Some(Entry {
        pinyin,
        hanzi: hanzi.to_string(),
        freq,
    })
}

fn parse_lenient_freq(raw: Option<&str>) -> Option<u32> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some(1);
    };
    if s.ends_with('%') {
        return Some(1);
    }
    let n = s.parse::<u64>().ok()?;
    Some(u32::try_from(n).unwrap_or(u32::MAX).max(1))
}

fn distinct_keys(entries: &[Entry]) -> usize {
    entries
        .windows(2)
        .filter(|pair| pair[0].pinyin != pair[1].pinyin)
        .count()
        + usize::from(!entries.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_rime_and_tsv_bundle_filters_clamps_and_simplifies() {
        let dir = std::env::temp_dir().join(format!("ior-bundle-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let rime = dir.join("modern.dict.yaml");
        let tsv = dir.join("extra.tsv");
        let out = dir.join("out.ior");

        fs::write(
            &rime,
            "---\nname: modern\n...\n\
             大模型\tda mo xing\t500\n\
             天氣\ttian qi\t200\n\
             孤\tgu\t2\n\
             异常高权词\tyi chang gao quan ci\t19260817\n\
             太长了不保留的短语\ttai chang le bu bao liu de duan yu\t900\n\
             低频词\tdi pin ci\t2\n\
             非拼音\txyz bad\t10\n",
        )
        .expect("write rime");
        fs::write(
            &tsv,
            "da'mo'xing\t大模型\t100\nyun'yuan'sheng\t云原生\t300\n",
        )
        .expect("write tsv");

        let opts = BundleOptions {
            max_len: 6,
            min_freq: 10,
            max_phrase_freq: 1000,
            scale: 2,
            simplify: true,
            lenient: true,
        };
        let stats = bundle_files(
            &[
                rime.to_string_lossy().into_owned(),
                tsv.to_string_lossy().into_owned(),
            ],
            &out.to_string_lossy(),
            &opts,
        )
        .expect("bundle ok");

        assert_eq!(stats.skipped_rows, 1);
        assert_eq!(stats.filtered_entries, 2);
        assert_eq!(stats.clamped_entries, 1);
        assert_eq!(stats.kept_entries, 5);
        assert!(stats.simplified >= 1);

        let entries = format::deserialize(&fs::read(&out).expect("read")).expect("parse");
        let dmx = entries.iter().find(|e| e.hanzi == "大模型").unwrap();
        assert_eq!(dmx.freq, 1200);
        let clamped = entries.iter().find(|e| e.hanzi == "异常高权词").unwrap();
        assert_eq!(clamped.freq, 2000); // clamped to 1000, then * 2
        assert!(entries.iter().any(|e| e.hanzi == "孤")); // single char preserved!
        assert!(entries.iter().any(|e| e.hanzi == "天气"));
        assert!(entries.iter().any(|e| e.hanzi == "云原生"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn common_anchor_guard_flags_suppressed_everyday_word() {
        let entries = format::normalize(vec![
            Entry {
                pinyin: "wo'men".into(),
                hanzi: "我门".into(),
                freq: 9999,
            },
            Entry {
                pinyin: "wo'men".into(),
                hanzi: "我们".into(),
                freq: 100,
            },
        ]);
        let warnings = check_common_anchors(&entries);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("wo'men"), "{warnings:?}");
    }
}
