//! Comment-preserving TOML patcher for the `[asr]` and `[llm]` model fields.
//!
//! Keeps unrelated sections, keys and comments untouched, and verifies the
//! output parses back with exact target values (falling back to canonical
//! `ior_config::serialize_table` for non-section layouts such as root-level
//! dotted keys).

use ior_config::{self as user_config, Table, Value};

use crate::config_store::ModelConfig;

/// Patches `[asr]` and `[llm]` keys in `existing` while keeping comments and
/// untouched sections intact; falls back to canonical serialization if the
/// file uses non-section layouts (e.g. root-level dotted keys `asr.model`).
pub fn patch_toml_text(existing: &str, cfg: &ModelConfig) -> Result<String, String> {
    let mut parsed = user_config::parse(existing).map_err(|err| err.to_string())?;
    let candidate = patch_lines(existing, cfg);
    if matches_model_config(&candidate, cfg) {
        return Ok(candidate);
    }
    apply_to_table(&mut parsed, cfg);
    Ok(user_config::serialize_table(&parsed))
}

/// Patches `[dict].layers` in `existing` while preserving comments and other
/// sections (falling back to canonical serialization for dotted-key files).
pub fn patch_dict_layers(existing: &str, layers: &[String]) -> Result<String, String> {
    let mut parsed = user_config::parse(existing).map_err(|err| err.to_string())?;
    let formatted = format_toml_str_array(layers);
    let candidate = patch_dict_layers_lines(existing, &formatted);
    if matches_dict_layers(&candidate, layers) {
        return Ok(candidate);
    }
    if !matches!(parsed.get("dict"), Some(Value::Table(_))) {
        parsed.insert("dict".to_string(), Value::Table(Table::new()));
    }
    let table = parsed.get_table_mut("dict").expect("dict table");
    table.insert(
        "layers".to_string(),
        Value::Array(layers.iter().cloned().map(Value::Str).collect()),
    );
    Ok(user_config::serialize_table(&parsed))
}

fn format_toml_str_array(items: &[String]) -> String {
    let inner = items
        .iter()
        .map(|s| format!("\"{}\"", user_config::escape_string(s)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{inner}]")
}

fn matches_dict_layers(text: &str, want: &[String]) -> bool {
    let Ok(table) = user_config::parse(text) else {
        return false;
    };
    let Some(Value::Array(arr)) = table.get_table("dict").and_then(|t| t.get("layers")) else {
        return false;
    };
    arr.len() == want.len()
        && arr
            .iter()
            .zip(want)
            .all(|(v, w)| matches!(v, Value::Str(s) if s == w))
}

fn patch_dict_layers_lines(existing: &str, formatted_array: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_dict = false;
    let mut saw_dict = false;
    let mut saw_layers = false;
    let mut indent = String::new();

    for raw in existing.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            if in_dict && !saw_layers {
                insert_before_trailing_blanks(
                    &mut out,
                    format!("{indent}layers = {formatted_array}"),
                );
                saw_layers = true;
            }
            in_dict = trimmed
                .find(']')
                .is_some_and(|c| trimmed[1..c].trim() == "dict");
            if in_dict {
                saw_dict = true;
            }
            out.push(raw.to_string());
            continue;
        }
        if in_dict {
            if let Some((ind, key, _rest)) = split_assignment(raw) {
                if indent.is_empty() && !ind.is_empty() {
                    indent = ind.to_string();
                }
                if key == "layers" {
                    out.push(format!("{ind}layers = {formatted_array}"));
                    saw_layers = true;
                    continue;
                }
            }
        }
        out.push(raw.to_string());
    }
    if in_dict && !saw_layers {
        insert_before_trailing_blanks(&mut out, format!("{indent}layers = {formatted_array}"));
        saw_layers = true;
    }
    if !saw_dict {
        if !out.is_empty() && !out.last().is_some_and(|line| line.trim().is_empty()) {
            out.push(String::new());
        }
        out.push("[dict]".to_string());
        out.push(format!("layers = {formatted_array}"));
    } else if !saw_layers {
        out.push(format!("layers = {formatted_array}"));
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn insert_before_trailing_blanks(out: &mut Vec<String>, line: String) {
    let mut pos = out.len();
    while pos > 0 && out[pos - 1].trim().is_empty() {
        pos -= 1;
    }
    out.insert(pos, line);
}

/// Inserts the editable model keys into `root`'s `[asr]` and `[llm]` tables.
pub fn apply_to_table(root: &mut Table, cfg: &ModelConfig) {
    set_section_keys(
        root,
        "asr",
        &[
            ("endpoint", &cfg.asr_endpoint),
            ("model", &cfg.asr_model),
            ("api_key", &cfg.asr_api_key),
        ],
    );
    set_section_keys(
        root,
        "llm",
        &[
            ("endpoint", &cfg.llm_endpoint),
            ("model", &cfg.llm_model),
            ("api_key", &cfg.llm_api_key),
            ("system_prompt", &cfg.llm_system_prompt),
        ],
    );
}

fn set_section_keys(root: &mut Table, section: &str, entries: &[(&str, &str)]) {
    if !matches!(root.get(section), Some(Value::Table(_))) {
        root.insert(section.to_string(), Value::Table(Table::new()));
    }
    let table = root.get_table_mut(section).expect("table inserted above");
    for (key, value) in entries {
        table.insert((*key).to_string(), Value::Str((*value).to_string()));
    }
}

fn matches_model_config(text: &str, cfg: &ModelConfig) -> bool {
    let Ok(table) = user_config::parse(text) else {
        return false;
    };
    let eq = |section: &str, key: &str, want: &str| {
        matches!(
            table.get_table(section).and_then(|t| t.get(key)),
            Some(Value::Str(s)) if s == want
        )
    };
    eq("asr", "endpoint", &cfg.asr_endpoint)
        && eq("asr", "model", &cfg.asr_model)
        && eq("asr", "api_key", &cfg.asr_api_key)
        && eq("llm", "endpoint", &cfg.llm_endpoint)
        && eq("llm", "model", &cfg.llm_model)
        && eq("llm", "api_key", &cfg.llm_api_key)
        && eq("llm", "system_prompt", &cfg.llm_system_prompt)
}

#[derive(Default)]
struct SeenKeys {
    section: bool,
    endpoint: bool,
    model: bool,
    api_key: bool,
    system_prompt: bool,
    indent: Option<String>,
}

fn patch_lines(existing: &str, cfg: &ModelConfig) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut current: Option<&str> = None;
    let mut asr_seen = SeenKeys::default();
    let mut llm_seen = SeenKeys::default();

    for raw in existing.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            flush_missing_keys(&mut out, current, &mut asr_seen, &mut llm_seen, cfg);
            current = parse_target_section(trimmed);
            match current {
                Some("asr") => asr_seen.section = true,
                Some("llm") => llm_seen.section = true,
                _ => {}
            }
            out.push(raw.to_string());
            continue;
        }
        if let Some(section) = current {
            if let Some((indent, key, rest)) = split_assignment(raw) {
                let (seen, replacement) = match (section, key) {
                    ("asr", "endpoint") => (&mut asr_seen, Some((0u8, cfg.asr_endpoint.as_str()))),
                    ("asr", "model") => (&mut asr_seen, Some((1u8, cfg.asr_model.as_str()))),
                    ("asr", "api_key") => (&mut asr_seen, Some((2u8, cfg.asr_api_key.as_str()))),
                    ("llm", "endpoint") => (&mut llm_seen, Some((0u8, cfg.llm_endpoint.as_str()))),
                    ("llm", "model") => (&mut llm_seen, Some((1u8, cfg.llm_model.as_str()))),
                    ("llm", "api_key") => (&mut llm_seen, Some((2u8, cfg.llm_api_key.as_str()))),
                    ("llm", "system_prompt") => {
                        (&mut llm_seen, Some((3u8, cfg.llm_system_prompt.as_str())))
                    }
                    ("asr", _) => (&mut asr_seen, None),
                    ("llm", _) => (&mut llm_seen, None),
                    _ => unreachable!(),
                };
                if seen.indent.is_none() {
                    seen.indent = Some(indent.to_string());
                }
                if let Some((slot, val)) = replacement {
                    match slot {
                        0 => seen.endpoint = true,
                        1 => seen.model = true,
                        2 => seen.api_key = true,
                        _ => seen.system_prompt = true,
                    }
                    let tail = trailing_comment(rest);
                    out.push(format!(
                        "{indent}{key} = \"{}\"{tail}",
                        user_config::escape_string(val)
                    ));
                    continue;
                }
            }
        }
        out.push(raw.to_string());
    }
    flush_missing_keys(&mut out, current, &mut asr_seen, &mut llm_seen, cfg);

    if !asr_seen.section {
        append_section(
            &mut out,
            "asr",
            &[
                ("endpoint", &cfg.asr_endpoint),
                ("model", &cfg.asr_model),
                ("api_key", &cfg.asr_api_key),
            ],
        );
    }
    if !llm_seen.section {
        append_section(
            &mut out,
            "llm",
            &[
                ("endpoint", &cfg.llm_endpoint),
                ("model", &cfg.llm_model),
                ("api_key", &cfg.llm_api_key),
                ("system_prompt", &cfg.llm_system_prompt),
            ],
        );
    }

    let mut joined = out.join("\n");
    if !joined.is_empty() && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn flush_missing_keys(
    out: &mut Vec<String>,
    section: Option<&str>,
    asr_seen: &mut SeenKeys,
    llm_seen: &mut SeenKeys,
    cfg: &ModelConfig,
) {
    let (seen, endpoint, model, api_key, prompt) = match section {
        Some("asr") => (
            asr_seen,
            &cfg.asr_endpoint,
            &cfg.asr_model,
            &cfg.asr_api_key,
            None,
        ),
        Some("llm") => (
            llm_seen,
            &cfg.llm_endpoint,
            &cfg.llm_model,
            &cfg.llm_api_key,
            Some(&cfg.llm_system_prompt),
        ),
        _ => return,
    };
    let indent = seen.indent.as_deref().unwrap_or("");
    let mut insert_at = out.len();
    while insert_at > 0 && out[insert_at - 1].trim().is_empty() {
        insert_at -= 1;
    }
    let mut extra = Vec::new();
    for (flag, name, val) in [
        (&mut seen.endpoint, "endpoint", endpoint),
        (&mut seen.model, "model", model),
        (&mut seen.api_key, "api_key", api_key),
    ] {
        if !*flag {
            extra.push(format!(
                "{indent}{name} = \"{}\"",
                user_config::escape_string(val)
            ));
            *flag = true;
        }
    }
    if let Some(prompt_val) = prompt {
        if !seen.system_prompt {
            extra.push(format!(
                "{indent}system_prompt = \"{}\"",
                user_config::escape_string(prompt_val)
            ));
            seen.system_prompt = true;
        }
    }
    if !extra.is_empty() {
        out.splice(insert_at..insert_at, extra);
    }
}

fn append_section(out: &mut Vec<String>, header: &str, entries: &[(&str, &str)]) {
    if !out.is_empty() && !out.last().is_some_and(|line| line.trim().is_empty()) {
        out.push(String::new());
    }
    out.push(format!("[{header}]"));
    for (name, val) in entries {
        out.push(format!("{name} = \"{}\"", user_config::escape_string(val)));
    }
}

fn parse_target_section(trimmed: &str) -> Option<&'static str> {
    let close = trimmed.find(']')?;
    match trimmed[1..close].trim() {
        "asr" => Some("asr"),
        "llm" => Some("llm"),
        _ => None,
    }
}

fn split_assignment(raw: &str) -> Option<(&str, &str, &str)> {
    let trimmed = raw.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let indent_len = raw.len() - trimmed.len();
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim();
    if key.is_empty() || key.contains('.') || key.contains('"') {
        return None;
    }
    Some((&raw[..indent_len], key, &trimmed[eq + 1..]))
}

/// Preserves an inline `# comment` after a quoted string value, ignoring `#`
/// inside the string literal itself.
fn trailing_comment(after_eq: &str) -> &str {
    let Some(rest) = after_eq.trim_start().strip_prefix('"') else {
        return "";
    };
    let mut escaped = false;
    for (idx, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            let tail = &rest[idx + 1..];
            return if tail.trim_start().starts_with('#') {
                tail
            } else {
                ""
            };
        }
    }
    ""
}
