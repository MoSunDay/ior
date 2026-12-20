//! Multi-source dictionary bundling, cleaning, frequency calibration, and
//! deduplication (`dict-tools bundle`).
//!
//! Accepts any mix of `.ior` binary files, ior TSV files, and Rime
//! `.dict.yaml` files. Supports phrase length limits, multi-char frequency
//! floor & outlier clamping (so rare/anomalous upstream weights cannot outrank
//! everyday words), OpenCC t2s simplification, and Mandarin syllable hygiene.

use std::fs;

use crate::format::{self, canonical_pinyin, Entry};
use crate::preset;
use crate::simplify;
use crate::source;
use crate::syllables;

/// Cap polyphonic combinations per auto-encoded phrase (prevents noise bloat).
const UNANNOTATED_DFS_LIMIT: usize = 2;
/// Cap auto-encoded un-annotated phrases (`tencent.dict.yaml`) at 4 chars so
/// `core.ior` stays comfortably below GitHub's 50 MiB limit (~44 MiB, ~1.6M
/// entries) while keeping all 3..=4-char idioms/phrases (explicit dicts still
/// honor the full `--max-len`).
const UNANNOTATED_MAX_LEN: usize = 4;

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
    let mut unannotated: Vec<(String, u32)> = Vec::new();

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
        let parsed = parse_text_source_with_phrases(&text, opts.lenient)
            .map_err(|err| BundleError::Format(format!("{path}: {err}")))?;
        stats.raw_entries += parsed.entries.len() + parsed.phrases.len();
        stats.skipped_rows += parsed.skipped;
        filter_into(parsed.entries, opts, scale, &mut combined, &mut stats);
        unannotated.extend(parsed.phrases);
    }

    if !unannotated.is_empty() {
        let encoded = encode_unannotated(&combined, &unannotated, opts, &mut stats);
        filter_into(encoded, opts, scale, &mut combined, &mut stats);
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

/// Parsed entries, un-annotated `(phrase, weight)` rows, and skipped line count.
struct ParsedTextSource {
    entries: Vec<Entry>,
    phrases: Vec<(String, u32)>,
    skipped: usize,
}

/// Parses either a Rime `dict.yaml` or ior TSV text source.
pub fn parse_text_source(text: &str, lenient: bool) -> Result<(Vec<Entry>, usize), String> {
    let parsed = parse_text_source_with_phrases(text, lenient)?;
    Ok((parsed.entries, parsed.skipped))
}

fn parse_text_source_with_phrases(text: &str, lenient: bool) -> Result<ParsedTextSource, String> {
    if !lenient {
        let src = source::load_source(text)?;
        return Ok(ParsedTextSource {
            entries: src.entries,
            phrases: Vec::new(),
            skipped: 0,
        });
    }
    let is_rime = source::is_rime_dict(text);
    let mut in_table = !is_rime;
    let mut entries = Vec::new();
    let mut phrases = Vec::new();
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
            None => {
                if is_rime {
                    if let Some(phrase) = parse_unannotated_rime_line(raw_line) {
                        phrases.push(phrase);
                        continue;
                    }
                }
                skipped += 1;
            }
        }
    }
    Ok(ParsedTextSource {
        entries,
        phrases,
        skipped,
    })
}

/// Parses Rime `text<TAB>weight` rows (e.g. `tencent.dict.yaml`) that omit
/// explicit pinyin and rely on character-table auto-encoding.
fn parse_unannotated_rime_line(raw_line: &str) -> Option<(String, u32)> {
    let fields: Vec<&str> = raw_line.split('\t').map(str::trim).collect();
    if fields.len() != 2 {
        return None;
    }
    let hanzi = fields[0];
    let weight: u32 = fields[1].parse::<u64>().ok().and_then(|v| {
        if v == 0 {
            None
        } else {
            Some(u32::try_from(v).unwrap_or(u32::MAX))
        }
    })?;
    if hanzi.chars().count() < 2 || !is_clean_cjk_phrase(hanzi) {
        return None;
    }
    Some((hanzi.to_string(), weight))
}

/// Filters out numeral-like `〇` sequences, ASCII, and punctuation from
/// un-annotated wordlists so only clean Hanzi phrases get auto-encoded.
fn is_clean_cjk_phrase(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|ch| {
            ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch)
        })
}

fn encode_unannotated(
    base: &[Entry],
    phrases: &[(String, u32)],
    opts: &BundleOptions,
    stats: &mut BundleStats,
) -> Vec<Entry> {
    let max_len = if opts.max_len == 0 {
        UNANNOTATED_MAX_LEN
    } else {
        opts.max_len.min(UNANNOTATED_MAX_LEN)
    };
    let min_freq = opts.min_freq;
    let mut kept = Vec::new();
    for (word, freq) in phrases {
        let len = word.chars().count();
        if (max_len > 0 && len > max_len) || (min_freq > 0 && *freq < min_freq) {
            stats.filtered_entries += 1;
            continue;
        }
        kept.push((word.as_str(), *freq));
    }
    preset::encode_phrase_weights(
        base,
        kept,
        max_len,
        f64::from(min_freq),
        1,
        UNANNOTATED_DFS_LIMIT,
    )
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

    #[test]
    fn bundle_auto_encodes_unannotated_rime_phrases_and_skips_noise() {
        let dir = std::env::temp_dir().join(format!("ior-bundle-tencent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let chars = dir.join("chars.dict.yaml");
        let tencent = dir.join("tencent.dict.yaml");
        let out = dir.join("out.ior");

        fs::write(
            &chars,
            "---\nname: chars\n...\n\
             人\tren\t1000\n\
             工\tgong\t1000\n\
             智\tzhi\t1000\n\
             能\tneng\t1000\n\
             体\tti\t1000\n\
             人工智能\tren gong zhi neng\t5000\n",
        )
        .expect("write chars");
        fs::write(
            &tencent,
            "---\nname: tencent\ncolumns:\n  - text\n  - weight\n...\n\
             人工智能\t100\n\
             智能体\t100\n\
             〇〇八\t100\n",
        )
        .expect("write tencent");

        let opts = BundleOptions {
            max_len: 8,
            min_freq: 10,
            max_phrase_freq: 600_000,
            scale: 1,
            simplify: true,
            lenient: true,
        };
        let stats = bundle_files(
            &[
                chars.to_string_lossy().into_owned(),
                tencent.to_string_lossy().into_owned(),
            ],
            &out.to_string_lossy(),
            &opts,
        )
        .expect("bundle ok");
        assert!(stats.kept_entries >= 7);

        let entries = format::deserialize(&fs::read(&out).expect("read")).expect("parse");
        // Explicit "人工智能" keeps its explicit 5000 weight (not duplicated by tencent's 100).
        let ai = entries.iter().find(|e| e.hanzi == "人工智能").unwrap();
        assert_eq!(ai.freq, 5000);
        // Un-annotated "智能体" auto-encoded cleanly from chars table.
        let agent = entries.iter().find(|e| e.hanzi == "智能体").unwrap();
        assert_eq!(agent.pinyin, "zhi'neng'ti");
        assert_eq!(agent.freq, 100);
        // Numeral-like "〇〇八" noise rejected cleanly.
        assert!(!entries.iter().any(|e| e.hanzi == "〇〇八"));
        let _ = fs::remove_dir_all(&dir);
    }
}
