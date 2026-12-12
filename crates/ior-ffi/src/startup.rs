//! Startup wiring: resolve the user config, dictionaries and language
//! model for a fresh client, and map the user-facing config model onto
//! engine-core's runtime config.
//!
//! Config loading is section-fault tolerant: one broken section only
//! loses that section (diagnostic line included), never the whole file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use engine_core::config::{self as core_config, EngineConfig, FuzzyConfig};
use engine_core::dict::Dictionary;
use engine_core::lm::{self, GramModel};
use ior_config as user_config;

use crate::paths::{self, RuntimePaths};

/// The full user config (engine + voice/llm sections), defaults on any
/// load failure.
pub fn startup_user_config() -> user_config::Config {
    let resolved = paths::resolve_runtime_paths(None, None, None);
    startup_user_config_from(&resolved)
}

/// Loads the first existing user config from `resolved`, or defaults.
pub fn startup_user_config_from(resolved: &RuntimePaths) -> user_config::Config {
    for path in &resolved.config_candidates {
        if path.exists() {
            return read_user_config(path).unwrap_or_default();
        }
    }
    user_config::Config::default()
}

/// Engine config for a fresh client: the user's TOML over the defaults.
pub fn startup_config() -> EngineConfig {
    to_engine_config(&startup_user_config())
}

/// Reads and validates one user config file; `None` (after one-line
/// stderr diagnostics) on errors a section drop cannot cure.
pub(crate) fn read_user_config(path: &Path) -> Option<user_config::Config> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return None,
        Err(err) => {
            eprintln!("ior: {}: {err}", path.display());
            return None;
        }
    };
    let mut table = match user_config::parse(&text) {
        Ok(table) => table,
        Err(err) => {
            eprintln!("ior: {}: {err}", path.display());
            return None;
        }
    };
    loop {
        match user_config::apply_with_warnings(&user_config::default_table(), &table) {
            Ok(loaded) => {
                for warning in loaded.warnings {
                    eprintln!("ior: {}: {warning}", path.display());
                }
                return Some(loaded.config);
            }
            Err(err) => {
                eprintln!("ior: {}: {err}", path.display());
                let section = failing_section(&err)?;
                table.get(&section)?;
                eprintln!(
                    "ior: {}: section [{section}] ignored (its defaults apply); \
                     other sections kept",
                    path.display()
                );
                table = without_section(&table, &section);
            }
        }
    }
}

/// Top-level section named at the start of a dotted-path error.
pub(crate) fn failing_section(err: &str) -> Option<String> {
    let section = err.split(['.', ':']).next()?.trim();
    (!section.is_empty()).then(|| section.to_string())
}

/// The table minus one top-level section.
fn without_section(table: &user_config::Table, section: &str) -> user_config::Table {
    user_config::Table::from_pairs(
        table
            .iter()
            .filter(|(key, _)| *key != section)
            .map(|(key, value)| (key.to_string(), value.clone())),
    )
}

/// Maps the user-facing config model onto engine-core's runtime config.
pub fn to_engine_config(cfg: &user_config::Config) -> EngineConfig {
    let enter_action = match cfg.engine.enter_action {
        user_config::EnterAction::Raw => core_config::EnterAction::CommitRaw,
        user_config::EnterAction::Candidate => core_config::EnterAction::CommitBest,
    };
    let double_pinyin = match cfg.engine.double_pinyin {
        user_config::DoublePinyin::Off => core_config::DoublePinyin::Off,
        user_config::DoublePinyin::Natural => core_config::DoublePinyin::Natural,
        user_config::DoublePinyin::Xiaohe => core_config::DoublePinyin::Xiaohe,
        user_config::DoublePinyin::Mspy => core_config::DoublePinyin::Mspy,
        user_config::DoublePinyin::Custom => core_config::DoublePinyin::Custom,
    };
    let fuzzy = &cfg.engine.fuzzy;
    EngineConfig {
        fuzzy: FuzzyConfig {
            z_zh: fuzzy.z_zh,
            c_ch: fuzzy.c_ch,
            s_sh: fuzzy.s_sh,
            n_l: fuzzy.n_l,
            f_h: fuzzy.f_h,
            an_ang: fuzzy.an_ang,
            en_eng: fuzzy.en_eng,
            in_ing: fuzzy.in_ing,
        },
        double_pinyin,
        user_learning: cfg.engine.user_learning,
        auto_learn_sentence: cfg.dict.auto_learn_sentence,
        page_size: cfg.engine.page_size,
        prev_page_keys: cfg.engine.prev_page_keys.clone(),
        next_page_keys: cfg.engine.next_page_keys.clone(),
        max_candidates: cfg.engine.max_candidates,
        chinese_punct: cfg.engine.chinese_punct,
        full_width: cfg.engine.full_width,
        enter_action,
    }
}

/// Dictionary for a fresh client using default environment paths.
pub fn startup_dictionary() -> Dictionary {
    let resolved = paths::resolve_runtime_paths(None, None, None);
    startup_dictionary_from(&resolved)
}

/// Installed `core.ior` from `resolved` when present and loadable, builtin otherwise.
pub fn startup_dictionary_from(resolved: &RuntimePaths) -> Dictionary {
    startup_dictionary_for(resolved, &user_config::Dict::default())
}

/// Loads and overlays every valid `.ior` layer listed in `dict_cfg.layers`
/// (in order, using [`Dictionary::from_ior_layers`]). Searches
/// `dict_cfg.extra_dirs` first, then `resolved.data_dirs`. Missing or corrupt
/// individual layers log a diagnostic and are skipped; if no valid layer
/// loads, falls back to [`Dictionary::builtin`].
pub fn startup_dictionary_for(resolved: &RuntimePaths, dict_cfg: &user_config::Dict) -> Dictionary {
    let search_dirs = build_dict_search_dirs(resolved, &dict_cfg.extra_dirs);
    let mut valid_buffers: Vec<Vec<u8>> = Vec::new();
    for layer in &dict_cfg.layers {
        if let Some(bytes) = read_layer_bytes(layer, &search_dirs) {
            valid_buffers.push(bytes);
        }
    }
    if valid_buffers.is_empty() {
        return Dictionary::builtin();
    }
    let refs: Vec<&[u8]> = valid_buffers.iter().map(Vec::as_slice).collect();
    Dictionary::from_ior_layers(&refs).unwrap_or_else(|err| {
        eprintln!("ior: dict overlay failed ({err}); falling back to builtin");
        Dictionary::builtin()
    })
}

pub(crate) fn build_dict_search_dirs(
    resolved: &RuntimePaths,
    extra_dirs: &[String],
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for raw in extra_dirs {
        let expanded = expand_tilde(raw, home.as_deref());
        if !dirs.contains(&expanded) {
            dirs.push(expanded);
        }
    }
    for dir in &resolved.data_dirs {
        if !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    dirs
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> PathBuf {
    if let (Some(rest), Some(h)) = (raw.strip_prefix("~/"), home) {
        h.join(rest)
    } else if raw == "~" {
        home.map_or_else(|| PathBuf::from(raw), Path::to_path_buf)
    } else {
        PathBuf::from(raw)
    }
}

fn read_layer_bytes(layer: &str, search_dirs: &[PathBuf]) -> Option<Vec<u8>> {
    let candidate_paths: Vec<PathBuf> = if Path::new(layer).is_absolute() {
        vec![PathBuf::from(layer)]
    } else {
        search_dirs.iter().map(|d| d.join(layer)).collect()
    };
    for path in candidate_paths {
        match fs::read(&path) {
            Ok(bytes) => match Dictionary::from_ior_bytes(&bytes) {
                Ok(_) => return Some(bytes),
                Err(err) => eprintln!("ior: {}: {err}", path.display()),
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => eprintln!("ior: {}: {err}", path.display()),
        }
    }
    None
}

/// Optional language model for a fresh client using default paths.
pub fn startup_lm() -> Option<GramModel> {
    let resolved = paths::resolve_runtime_paths(None, None, None);
    startup_lm_from(&resolved)
}

/// Optional `core.gram` from `resolved`.
pub fn startup_lm_from(resolved: &RuntimePaths) -> Option<GramModel> {
    read_lm(&paths::asset_paths(resolved, "core.gram"))
}

/// First readable, parseable `.gram` in `paths`; diagnostics to stderr.
pub(crate) fn read_lm(paths: &[PathBuf]) -> Option<GramModel> {
    for path in paths {
        match fs::read(path) {
            Ok(bytes) => match lm::from_gram_bytes(&bytes) {
                Ok(model) => return Some(model),
                Err(err) => eprintln!("ior: {}: {err}", path.display()),
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => eprintln!("ior: {}: {err}", path.display()),
        }
    }
    None
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
