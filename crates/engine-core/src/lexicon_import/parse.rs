//! Format auto-detection, BOM/CRLF cleanup, row parsing, and offline pinyin
//! resolution for [`super::import_into_lexicon`].

use crate::annotator::{self, PinyinAnnotator};
use crate::lexicon::{self, default_scope, normalize_pinyin_key, LexiconEntry, DEFAULT_PRIORITY};
use crate::lexicon_store;
use crate::syllable::is_syllable;

use super::{ImportFailure, ImportFormat, ImportOptions, ImportReport, LARGE_IMPORT_THRESHOLD};

/// Strips optional UTF-8 BOM and normalizes `\r\n` / `\r` line endings to `\n`.
pub fn clean_text(raw: &str) -> String {
    let without_bom = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    without_bom.replace("\r\n", "\n").replace('\r', "\n")
}

/// Detects the format of `raw` after BOM/CRLF cleanup.
pub fn detect_format(raw: &str) -> ImportFormat {
    let text = clean_text(raw);
    if text
        .lines()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| {
            let h = l.trim_start();
            h.starts_with("# ior lexicon v1") || h.starts_with("# ior-lexicon-v1")
        })
    {
        return ImportFormat::IorLexicon;
    }
    if text.lines().any(|l| l.trim() == "...") {
        return ImportFormat::RimeYaml;
    }
    let mut tab_lines = 0usize;
    let mut pinyin_first = 0usize;
    let mut term_first = 0usize;
    let mut seven_col = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || !line.contains('\t') {
            continue;
        }
        tab_lines += 1;
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        if cols.len() == 7 {
            seven_col += 1;
        }
        if cols.len() >= 2 {
            let c0_py = looks_like_pinyin_field(cols[0]);
            let c1_py = looks_like_pinyin_field(cols[1]);
            if c0_py && !c1_py {
                pinyin_first += 1;
            } else if !c0_py && (c1_py || cols[1].parse::<u64>().is_ok()) {
                term_first += 1;
            }
        }
        if tab_lines >= 20 {
            break;
        }
    }
    if tab_lines == 0 {
        ImportFormat::PlainWordlist
    } else if seven_col == tab_lines {
        ImportFormat::IorLexicon
    } else if pinyin_first >= term_first {
        ImportFormat::TsvPinyinFirst
    } else {
        ImportFormat::TsvTermFirst
    }
}

/// Parses external vocabulary text into normalized [`LexiconEntry`] items plus
/// a diagnostic [`ImportReport`] (without touching any target lexicon).
pub fn parse_external_entries(
    raw: &str,
    annotator: Option<&PinyinAnnotator>,
    opts: &ImportOptions,
) -> (Vec<(usize, LexiconEntry)>, ImportReport) {
    let text = clean_text(raw);
    let format = detect_format(&text);
    let mut report = ImportReport {
        format: Some(format),
        ..ImportReport::default()
    };
    let mut parsed: Vec<(usize, LexiconEntry)> = Vec::new();
    let default_prio = if opts.default_priority == 0 {
        DEFAULT_PRIORITY
    } else {
        opts.default_priority
    };

    if format == ImportFormat::IorLexicon {
        parse_ior_lexicon_rows(&text, opts, &mut parsed, &mut report);
    } else {
        let mut in_table = format != ImportFormat::RimeYaml;
        for (idx, raw_line) in text.lines().enumerate() {
            let lineno = idx + 1;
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
            report.total_rows += 1;
            match parse_single_row(raw_line, format, annotator, default_prio, &opts.default_tag) {
                Ok(entry) => parsed.push((lineno, entry)),
                Err(reason) => report.failed.push(ImportFailure {
                    line: lineno,
                    raw: trimmed.to_string(),
                    reason,
                }),
            }
        }
    }

    if parsed.len() > LARGE_IMPORT_THRESHOLD {
        report.large_list_warning = Some(format!(
            "imported list has {} entries (> {LARGE_IMPORT_THRESHOLD}); consider compiling \
             a private .ior pack (`dict-tools import <file> --to-ior <pack.ior>`) and \
             mounting it in `[dict].layers` to keep the personal lexicon compact",
            parsed.len()
        ));
    }
    (parsed, report)
}

fn parse_ior_lexicon_rows(
    text: &str,
    opts: &ImportOptions,
    parsed: &mut Vec<(usize, LexiconEntry)>,
    report: &mut ImportReport,
) {
    match lexicon_store::from_tsv(text.as_bytes()) {
        Ok(loaded) => {
            for (idx, mut entry) in lexicon::list_all(&loaded).into_iter().cloned().enumerate() {
                report.total_rows += 1;
                let tag = opts.default_tag.trim();
                if !tag.is_empty() && !entry.tags.iter().any(|t| t == tag) {
                    entry.tags.push(tag.to_string());
                }
                parsed.push((idx + 1, entry));
            }
        }
        Err(reason) => {
            report.total_rows += 1;
            report.failed.push(ImportFailure {
                line: 1,
                raw: "# ior-lexicon-v1".to_string(),
                reason,
            });
        }
    }
}

fn parse_single_row(
    raw_line: &str,
    format: ImportFormat,
    annotator: Option<&PinyinAnnotator>,
    default_priority: u32,
    default_tag: &str,
) -> Result<LexiconEntry, String> {
    let (term_raw, pinyin_raw, freq_raw) = split_row_fields(raw_line, format)?;
    let term = clean_term(term_raw, format);
    if term.is_empty() {
        return Err("empty term".to_string());
    }
    let priority = parse_priority(freq_raw, default_priority)?;
    let pinyins = resolve_pinyins(&term, pinyin_raw, annotator)?;
    let tags = if default_tag.trim().is_empty() {
        Vec::new()
    } else {
        vec![default_tag.trim().to_string()]
    };
    lexicon::normalize_entry(LexiconEntry {
        term,
        pinyins,
        aliases: Vec::new(),
        tags,
        description: String::new(),
        priority,
        pinned: false,
        always_llm: false,
        scope: default_scope(),
        enabled: true,
    })
}

fn split_row_fields(
    raw_line: &str,
    format: ImportFormat,
) -> Result<(&str, Option<&str>, Option<&str>), String> {
    let cols: Vec<&str> = raw_line.split('\t').map(str::trim).collect();
    match format {
        ImportFormat::PlainWordlist => Ok((raw_line.trim(), None, None)),
        ImportFormat::TsvPinyinFirst => {
            if cols.len() < 2 {
                return Err("expected 'pinyin<TAB>term[<TAB>freq]'".to_string());
            }
            Ok((cols[1], Some(cols[0]), cols.get(2).copied()))
        }
        ImportFormat::RimeYaml | ImportFormat::TsvTermFirst => match cols.as_slice() {
            [term] => Ok((term, None, None)),
            [term, second] => {
                if second.is_empty() {
                    Ok((term, None, None))
                } else if second.parse::<u64>().is_ok() || second.ends_with('%') {
                    Ok((term, None, Some(second)))
                } else {
                    Ok((term, Some(second), None))
                }
            }
            [term, pinyin, freq, ..] => {
                let py = (!pinyin.is_empty()).then_some(*pinyin);
                let fr = (!freq.is_empty()).then_some(*freq);
                Ok((term, py, fr))
            }
            [] => Err("empty row".to_string()),
        },
        ImportFormat::IorLexicon => Err("unexpected ior-lexicon row".to_string()),
    }
}

fn clean_term(raw: &str, format: ImportFormat) -> String {
    let mut s = raw.trim();
    if format == ImportFormat::PlainWordlist {
        for prefix in ["- ", "* ", "+ "] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim();
                break;
            }
        }
        let digit_len = s.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digit_len > 0 {
            let after = &s[digit_len..];
            if let Some(rest) = after
                .strip_prefix(". ")
                .or_else(|| after.strip_prefix(") "))
            {
                s = rest.trim();
            }
        }
        if s.starts_with('`') && s.ends_with('`') && s.len() >= 2 {
            s = s[1..s.len() - 1].trim();
        }
    }
    s.to_string()
}

fn parse_priority(raw: Option<&str>, default_priority: u32) -> Result<u32, String> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default_priority);
    };
    if s.ends_with('%') {
        return Ok(default_priority);
    }
    let n = s
        .parse::<u64>()
        .map_err(|_| format!("invalid frequency/priority '{s}'"))?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX).max(1))
}

fn resolve_pinyins(
    term: &str,
    explicit: Option<&str>,
    annotator: Option<&PinyinAnnotator>,
) -> Result<Vec<String>, String> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let mut keys = Vec::new();
        for part in raw.split('|') {
            let key = normalize_pinyin_key(part)?;
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        return Ok(keys);
    }
    let Some(ann) = annotator else {
        return Err("missing pinyin column and no offline annotator available".to_string());
    };
    let auto = annotator::annotate_term(ann, term, 2);
    if !auto.unresolved.is_empty() {
        let chars: String = auto.unresolved.iter().collect();
        return Err(format!(
            "unresolved character(s) during auto-annotation: {chars}"
        ));
    }
    if auto.candidates.is_empty() {
        return Err(format!(
            "could not generate typable pinyin key for '{term}'"
        ));
    }
    Ok(auto.candidates)
}

fn looks_like_pinyin_field(field: &str) -> bool {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.split('|').all(|part| {
        let tokens: Vec<String> = part
            .to_ascii_lowercase()
            .split(['\'', ' '])
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        !tokens.is_empty()
            && tokens
                .iter()
                .all(|t| t.bytes().all(|b| b.is_ascii_lowercase()) && is_syllable(t))
    })
}
