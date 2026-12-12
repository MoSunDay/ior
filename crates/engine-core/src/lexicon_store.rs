//! Deterministic UTF-8 TSV serialization and parsing for [`crate::lexicon::Lexicon`].
//!
//! Designed to be both machine-exact (byte-identical round trips, Git/Syncthing
//! friendly) and directly human-editable:
//!
//! ```text
//! # ior lexicon v1
//! # term<TAB>pinyins<TAB>aliases<TAB>tags<TAB>description<TAB>priority<TAB>flags
//! Opencoder<TAB>opencoder|ou'peng'kou'de<TAB>欧鹏扣德<TAB>AI|项目<TAB>控制台<TAB>100<TAB>enabled,pinyin,voice_asr,voice_llm
//! ```
//!
//! - Lists (`pinyins`, `aliases`, `tags`) use `|` as item separator; literal
//!   `\` and `|` inside items or `description` are escaped (`\\`, `\|`).
//! - Hand-edited shorthand rows with 2..=6 columns are accepted (missing
//!   trailing fields receive defaults: empty lists/description, priority
//!   [`DEFAULT_PRIORITY`], all scopes enabled).
//! - Unknown future header versions (`# ior lexicon vX`) and unknown flags fail
//!   loudly with 1-based line numbers so edits never silently corrupt data.

use crate::lexicon::{
    default_scope, from_entries, list_all, Lexicon, LexiconEntry, LexiconScope, DEFAULT_PRIORITY,
};

/// Canonical header line of every persisted lexicon file.
pub const LEXICON_HEADER: &str = "# ior lexicon v1";

/// Column legend comment emitted below the header for hand-editing clarity.
const COLUMN_COMMENT: &str = "# term\tpinyins\taliases\ttags\tdescription\tpriority\tflags";

/// Serializes `lex` into deterministic UTF-8 TSV bytes (terms sorted ascending;
/// pinyins, aliases, tags sorted ascending; canonical flag order).
pub fn to_tsv(lex: &Lexicon) -> Vec<u8> {
    let mut out = String::from(LEXICON_HEADER);
    out.push('\n');
    out.push_str(COLUMN_COMMENT);
    out.push('\n');
    for entry in list_all(lex) {
        out.push_str(&escape_field(&entry.term));
        out.push('\t');
        out.push_str(&encode_list(&entry.pinyins));
        out.push('\t');
        out.push_str(&encode_list(&entry.aliases));
        out.push('\t');
        out.push_str(&encode_list(&entry.tags));
        out.push('\t');
        out.push_str(&escape_field(&entry.description));
        out.push('\t');
        out.push_str(&entry.priority.to_string());
        out.push('\t');
        out.push_str(&encode_flags(entry));
        out.push('\n');
    }
    out.into_bytes()
}

/// Parses UTF-8 TSV bytes produced by [`to_tsv`] (or hand-edited shorthand
/// rows with 2..=7 tab-separated columns). Errors carry 1-based line numbers.
pub fn from_tsv(bytes: &[u8]) -> Result<Lexicon, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "lexicon: invalid UTF-8".to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut entries = Vec::new();
    for (lineno, line) in numbered_lines(text) {
        if is_skipped(line, lineno)? {
            continue;
        }
        let entry = parse_row(line, lineno)?;
        entries.push(entry);
    }
    from_entries(entries)
}

fn numbered_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .enumerate()
        .map(|(idx, line)| (idx + 1, line))
}

fn is_skipped(line: &str, lineno: usize) -> Result<bool, String> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("# ior lexicon") {
        if rest != " v1" {
            return Err(format!(
                "line {lineno}: unsupported lexicon header `{trimmed}`"
            ));
        }
        return Ok(true);
    }
    Ok(trimmed.is_empty() || trimmed.starts_with('#'))
}

fn parse_row(line: &str, lineno: usize) -> Result<LexiconEntry, String> {
    let cols: Vec<&str> = line.split('\t').collect();
    if cols.len() < 2 || cols.len() > 7 {
        return Err(format!(
            "line {lineno}: expected 2..=7 tab-separated columns, got {}",
            cols.len()
        ));
    }
    let term = unescape_field(cols[0], lineno)?;
    let pinyins = decode_list(cols[1], lineno)?;
    let aliases = match cols.get(2) {
        Some(raw) => decode_list(raw, lineno)?,
        None => Vec::new(),
    };
    let tags = match cols.get(3) {
        Some(raw) => decode_list(raw, lineno)?,
        None => Vec::new(),
    };
    let description = match cols.get(4) {
        Some(raw) => unescape_field(raw, lineno)?,
        None => String::new(),
    };
    let priority = match cols.get(5).map(|s| s.trim()) {
        None | Some("") => DEFAULT_PRIORITY,
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| format!("line {lineno}: invalid priority `{raw}`"))?,
    };
    let (enabled, pinned, always_llm, scope) = match cols.get(6).map(|s| s.trim()) {
        None | Some("") => (true, false, false, default_scope()),
        Some(raw) => decode_flags(raw, lineno)?,
    };
    let entry = LexiconEntry {
        term,
        pinyins,
        aliases,
        tags,
        description,
        priority,
        pinned,
        always_llm,
        scope,
        enabled,
    };
    crate::lexicon::normalize_entry(entry).map_err(|err| format!("line {lineno}: {err}"))
}

fn encode_flags(entry: &LexiconEntry) -> String {
    let mut parts = Vec::new();
    if entry.enabled {
        parts.push("enabled");
    }
    if entry.pinned {
        parts.push("pinned");
    }
    if entry.always_llm {
        parts.push("always_llm");
    }
    if entry.scope.pinyin {
        parts.push("pinyin");
    }
    if entry.scope.voice_asr {
        parts.push("voice_asr");
    }
    if entry.scope.voice_llm {
        parts.push("voice_llm");
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join(",")
    }
}

fn decode_flags(raw: &str, lineno: usize) -> Result<(bool, bool, bool, LexiconScope), String> {
    let mut enabled = false;
    let mut pinned = false;
    let mut always_llm = false;
    let mut scope = LexiconScope {
        pinyin: false,
        voice_asr: false,
        voice_llm: false,
    };
    if raw.eq_ignore_ascii_case("none") {
        return Ok((enabled, pinned, always_llm, scope));
    }
    for token in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match token {
            "enabled" => enabled = true,
            "pinned" => pinned = true,
            "always_llm" => always_llm = true,
            "pinyin" => scope.pinyin = true,
            "voice_asr" => scope.voice_asr = true,
            "voice_llm" => scope.voice_llm = true,
            "none" => {}
            other => return Err(format!("line {lineno}: unknown flag `{other}`")),
        }
    }
    Ok((enabled, pinned, always_llm, scope))
}

fn encode_list(items: &[String]) -> String {
    items
        .iter()
        .map(|item| escape_list_item(item))
        .collect::<Vec<_>>()
        .join("|")
}

fn decode_list(raw: &str, lineno: usize) -> Result<Vec<String>, String> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '|' => {
                out.push(std::mem::take(&mut cur));
            }
            '\\' => match chars.next() {
                Some('\\') => cur.push('\\'),
                Some('|') => cur.push('|'),
                Some('t') => cur.push('\t'),
                Some('n') => cur.push('\n'),
                Some(other) => {
                    return Err(format!("line {lineno}: invalid escape `\\{other}`"));
                }
                None => return Err(format!("line {lineno}: trailing backslash")),
            },
            other => cur.push(other),
        }
    }
    out.push(cur);
    Ok(out)
}

fn escape_list_item(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn escape_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

fn unescape_field(raw: &str, lineno: usize) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('|') => out.push('|'),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(other) => return Err(format!("line {lineno}: invalid escape `\\{other}`")),
                None => return Err(format!("line {lineno}: trailing backslash")),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "lexicon_store_tests.rs"]
mod tests;
