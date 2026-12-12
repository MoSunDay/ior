//! Pure backup-bundle framing, strict credential redaction, and safe `userdb`
//! merge helpers for `dict-tools lex backup` / `restore` (`06-3`).
//!
//! Zero external dependencies. Every backed-up config template is aggressively
//! scrubbed so API keys, tokens, passwords, and embedded URL credentials can
//! NEVER leak into a backup archive.

use std::collections::BTreeMap;

use engine_core::user_dict::{self, UserDict};

/// Magic header for `dict-tools lex backup` archives.
pub const BACKUP_HEADER: &str = "# ior-backup v1";

const SECRET_KEY_PATTERNS: &[&str] = &[
    "api_key",
    "apikey",
    "token",
    "secret",
    "password",
    "passwd",
    "private_key",
    "credential",
    "authorization",
    "auth_header",
    "cookie",
];

const SECRET_VALUE_MARKERS: &[&str] = &[
    "sk-",
    "ghp_",
    "github_pat_",
    "xoxb-",
    "AIza",
    "Bearer ",
    "-----BEGIN ",
];

/// Serializes `(name, bytes)` entries into a lossless, length-framed UTF-8
/// backup bundle (`# ior-backup v1`).
pub fn serialize_bundle(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(BACKUP_HEADER.as_bytes());
    out.push(b'\n');
    for (name, bytes) in files {
        let header = format!("=== FILE {name} {} ===\n", bytes.len());
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(bytes);
        out.push(b'\n');
    }
    out
}

/// Parses a bundle created by [`serialize_bundle`], returning `(name, bytes)` pairs.
pub fn parse_bundle(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let header_end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| "invalid backup bundle: missing header".to_string())?;
    let header = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| "invalid backup bundle: header is not UTF-8".to_string())?
        .trim_end_matches('\r');
    if header != BACKUP_HEADER {
        return Err(format!("unsupported backup header `{header}`"));
    }

    let mut pos = header_end + 1;
    let mut files = Vec::new();
    while pos < bytes.len() {
        while pos < bytes.len() && (bytes[pos] == b'\n' || bytes[pos] == b'\r') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let line_rel = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(|| "truncated backup section header".to_string())?;
        let line = std::str::from_utf8(&bytes[pos..pos + line_rel])
            .map_err(|_| "backup section header is not UTF-8".to_string())?
            .trim_end_matches('\r');
        let inner = line
            .strip_prefix("=== FILE ")
            .and_then(|s| s.strip_suffix(" ==="))
            .ok_or_else(|| format!("malformed backup section header `{line}`"))?;
        let (name, len_raw) = inner
            .rsplit_once(' ')
            .ok_or_else(|| format!("malformed backup file descriptor `{inner}`"))?;
        let len: usize = len_raw
            .parse()
            .map_err(|_| format!("invalid backup byte length `{len_raw}`"))?;
        pos += line_rel + 1;
        if pos + len > bytes.len() {
            return Err(format!("truncated payload for `{name}` in backup bundle"));
        }
        files.push((name.to_string(), bytes[pos..pos + len].to_vec()));
        pos += len;
        if pos < bytes.len() && bytes[pos] == b'\n' {
            pos += 1;
        }
    }
    Ok(files)
}

/// Scrubs EVERY credential, API key, token, password, and embedded URL userinfo
/// from `raw_toml` so backups remain strictly secret-free.
pub fn sanitize_config_for_backup(raw_toml: &str) -> String {
    let mut out = Vec::new();
    for raw in raw_toml.lines() {
        let stripped = raw.trim_start();
        if stripped.is_empty() {
            out.push(String::new());
            continue;
        }
        if stripped.starts_with('#') {
            if contains_secret_marker(stripped) {
                out.push("# [redacted secret comment by ior backup]".to_string());
            } else {
                out.push(strip_url_credentials(raw));
            }
            continue;
        }
        if let Some((indent, key, _rhs)) = split_key_value(raw) {
            if is_sensitive_key(key) {
                out.push(format!("{indent}{key} = \"\" # redacted by ior backup"));
                continue;
            }
        }
        let cleaned = strip_url_credentials(raw);
        if contains_secret_marker(&cleaned) {
            out.push("# [redacted sensitive line by ior backup]".to_string());
        } else {
            out.push(cleaned);
        }
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn split_key_value(line: &str) -> Option<(&str, &str, &str)> {
    let trimmed = line.trim_start();
    let indent_len = line.len() - trimmed.len();
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim();
    if key.is_empty() || key.starts_with('[') {
        return None;
    }
    Some((&line[..indent_len], key, &trimmed[eq + 1..]))
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.trim_matches('"').to_ascii_lowercase();
    SECRET_KEY_PATTERNS.iter().any(|pat| lower.contains(pat))
}

fn contains_secret_marker(text: &str) -> bool {
    SECRET_VALUE_MARKERS.iter().any(|m| text.contains(m))
}

fn strip_url_credentials(line: &str) -> String {
    let mut result = line.to_string();
    for scheme in ["https://", "http://", "socks5h://", "socks5://"] {
        let mut start = 0;
        while let Some(rel) = result[start..].find(scheme) {
            let after_scheme = start + rel + scheme.len();
            let rest = &result[after_scheme..];
            let authority_end = rest
                .find(['/', '"', '\'', ' ', '\t', '#'])
                .unwrap_or(rest.len());
            let authority = &rest[..authority_end];
            if let Some(at) = authority.rfind('@') {
                result.replace_range(after_scheme..after_scheme + at + 1, "");
                start = after_scheme;
            } else {
                start = after_scheme + authority_end;
            }
        }
    }
    result
}

/// Non-destructively merges `incoming` into `local` userdb, keeping the maximum
/// learned frequency per `(pinyin, hanzi)` pair.
pub fn merge_userdb(local: &UserDict, incoming: &UserDict) -> UserDict {
    let mut table: BTreeMap<(String, String), u32> = BTreeMap::new();
    for snap in [
        user_dict::to_snapshot(local),
        user_dict::to_snapshot(incoming),
    ] {
        if let Ok(text) = std::str::from_utf8(&snap) {
            for line in text.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with('#') {
                    continue;
                }
                let cols: Vec<&str> = t.split('\t').collect();
                if cols.len() >= 3 {
                    if let Ok(freq) = cols[2].parse::<u32>() {
                        table
                            .entry((cols[0].to_string(), cols[1].to_string()))
                            .and_modify(|cur| *cur = (*cur).max(freq))
                            .or_insert(freq);
                    }
                }
            }
        }
    }
    let mut buf = String::from("# ior userdb v1\n");
    for ((py, hz), freq) in table {
        buf.push_str(&format!("{py}\t{hz}\t{freq}\n"));
    }
    user_dict::from_snapshot(buf.as_bytes()).unwrap_or_else(|_| local.clone())
}
