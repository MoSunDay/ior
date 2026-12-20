//! Validation, `0600` atomic persistence, and hot reload for `[asr]` / `[llm]`
//! model settings shared across Linux (`config_ui.cpp`) and macOS
//! (`PreferencesWindow.swift`).

use std::ffi::CString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use engine_core::double_pinyin;
use ior_config as user_config;

use crate::config_patch;
use crate::engine_state::{self, IorEngine};
use crate::opencoder;
use crate::paths;
use crate::startup::{startup_dictionary_for, startup_user_config_from, to_engine_config};
use crate::voice;

/// Editable ASR + LLM fields exposed in Linux and macOS settings UIs.
#[derive(Clone, PartialEq, Eq)]
pub struct ModelConfig {
    pub asr_endpoint: String,
    pub asr_model: String,
    pub asr_api_key: String,
    pub llm_endpoint: String,
    pub llm_model: String,
    pub llm_api_key: String,
    pub llm_system_prompt: String,
}

/// Redacts API keys so debug/log lines never leak credentials.
impl fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redact = |k: &str| if k.trim().is_empty() { "" } else { "<set>" };
        f.debug_struct("ModelConfig")
            .field("asr_endpoint", &self.asr_endpoint)
            .field("asr_model", &self.asr_model)
            .field("asr_api_key", &redact(&self.asr_api_key))
            .field("llm_endpoint", &self.llm_endpoint)
            .field("llm_model", &self.llm_model)
            .field("llm_api_key", &redact(&self.llm_api_key))
            .field("llm_system_prompt_len", &self.llm_system_prompt.len())
            .finish()
    }
}

/// Cached NUL-terminated C strings backing `ior_engine_config_*` getters.
pub struct ModelConfigBufs {
    pub asr_endpoint: CString,
    pub asr_model: CString,
    pub asr_api_key: CString,
    pub llm_endpoint: CString,
    pub llm_model: CString,
    pub llm_api_key: CString,
    pub llm_system_prompt: CString,
    pub dict_layers: CString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSaveError {
    Invalid(String),
    Io(String),
}

/// Extracts the editable model fields from a full `ior_config::Config`.
pub fn from_config(cfg: &user_config::Config) -> ModelConfig {
    ModelConfig {
        asr_endpoint: cfg.asr.endpoint.clone(),
        asr_model: cfg.asr.model.clone(),
        asr_api_key: cfg.asr.api_key.clone(),
        llm_endpoint: cfg.llm.endpoint.clone(),
        llm_model: cfg.llm.model.clone(),
        llm_api_key: cfg.llm.api_key.clone(),
        llm_system_prompt: cfg.llm.system_prompt.clone(),
    }
}

/// Builds NUL-terminated getter buffers (blank prompt displays the built-in prompt).
pub fn model_config_bufs(cfg: &user_config::Config) -> ModelConfigBufs {
    let prompt = llm::prompt::build_system_prompt(&cfg.llm.system_prompt);
    ModelConfigBufs {
        asr_endpoint: engine_state::to_cstring(&cfg.asr.endpoint),
        asr_model: engine_state::to_cstring(&cfg.asr.model),
        asr_api_key: engine_state::to_cstring(&cfg.asr.api_key),
        llm_endpoint: engine_state::to_cstring(&cfg.llm.endpoint),
        llm_model: engine_state::to_cstring(&cfg.llm.model),
        llm_api_key: engine_state::to_cstring(&cfg.llm.api_key),
        llm_system_prompt: engine_state::to_cstring(prompt),
        dict_layers: engine_state::to_cstring(&cfg.dict.layers.join("|")),
    }
}

/// Normalizes CRLF -> LF and collapses blank or built-in-identical prompts to `""`.
pub fn normalize_system_prompt(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() || trimmed == llm::prompt::SYSTEM_PROMPT.trim() {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// Trims and validates `ModelConfig` against the canonical `ior-config` schema.
pub fn validate_model_config(raw: &ModelConfig) -> Result<ModelConfig, String> {
    let clean = ModelConfig {
        asr_endpoint: raw.asr_endpoint.trim().to_string(),
        asr_model: raw.asr_model.trim().to_string(),
        asr_api_key: raw.asr_api_key.trim().to_string(),
        llm_endpoint: raw.llm_endpoint.trim().to_string(),
        llm_model: raw.llm_model.trim().to_string(),
        llm_api_key: raw.llm_api_key.trim().to_string(),
        llm_system_prompt: normalize_system_prompt(&raw.llm_system_prompt),
    };
    let mut table = user_config::Table::new();
    config_patch::apply_to_table(&mut table, &clean);
    user_config::apply(&user_config::default_table(), &table)?;
    Ok(clean)
}

/// Comment-preserving TOML patcher wrapper.
pub fn patch_toml_text(existing: &str, cfg: &ModelConfig) -> Result<String, String> {
    config_patch::patch_toml_text(existing, cfg)
}

/// Validates and atomically persists `cfg` to `path` with mode `0600`.
pub fn save_model_config_to(
    path: &Path,
    raw: &ModelConfig,
) -> Result<ModelConfig, ConfigSaveError> {
    let clean = validate_model_config(raw).map_err(ConfigSaveError::Invalid)?;
    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(ConfigSaveError::Io(err.to_string())),
    };
    let updated = patch_toml_text(&existing, &clean).map_err(ConfigSaveError::Io)?;
    write_private_atomic(path, updated.as_bytes())
        .map_err(|e| ConfigSaveError::Io(e.to_string()))?;
    Ok(clean)
}

/// Validates, saves to the active platform `config.toml`, and hot-reloads
/// `[asr]` / `[llm]` settings on `engine`. Returns `0` ok, `1` invalid, `2` IO.
pub fn set_model_config(engine: &mut IorEngine, raw: &ModelConfig) -> i32 {
    let clean = if let Some(path) = paths::active_config_path(&engine.paths) {
        match save_model_config_to(&path, raw) {
            Ok(clean) => clean,
            Err(ConfigSaveError::Invalid(err)) => {
                eprintln!("ior: config: invalid model config: {err}");
                return 1;
            }
            Err(ConfigSaveError::Io(err)) => {
                eprintln!("ior: config: failed saving {}: {err}", path.display());
                return 2;
            }
        }
    } else {
        match validate_model_config(raw) {
            Ok(clean) => clean,
            Err(err) => {
                eprintln!("ior: config: invalid model config: {err}");
                return 1;
            }
        }
    };

    let mut next_user = engine.user_config.clone();
    next_user.asr.endpoint = clean.asr_endpoint;
    next_user.asr.model = clean.asr_model;
    next_user.asr.api_key = clean.asr_api_key;
    next_user.llm.endpoint = clean.llm_endpoint;
    next_user.llm.model = clean.llm_model;
    next_user.llm.api_key = clean.llm_api_key;
    next_user.llm.system_prompt = clean.llm_system_prompt;

    let settings = voice::settings::settings_from_config(&next_user);
    voice::reload_settings(&mut engine.voice, settings);
    engine.model_config_bufs = model_config_bufs(&next_user);
    engine.user_config = next_user;
    crate::lexicon_store::sync_voice_lexicon(engine);
    0
}

/// Reloads `config.toml` from disk and applies both engine and voice settings live.
pub fn reload_config(engine: &mut IorEngine) -> i32 {
    let fresh = startup_user_config_from(&engine.paths);
    let voice_settings = voice::settings::settings_from_config(&fresh);
    voice::reload_settings(&mut engine.voice, voice_settings);
    let oc_settings = opencoder::settings::settings_from_config(
        &fresh,
        voice::hotkey(&engine.voice),
        voice::polish_hotkey(&engine.voice),
    );
    opencoder::reload_settings(&mut engine.opencoder, oc_settings);

    let eng_cfg = to_engine_config(&fresh);
    engine.page_keys = crate::keysym::resolve(&eng_cfg);
    engine.session.dp_table = double_pinyin::builtin(eng_cfg.double_pinyin);
    engine.session.full_width = eng_cfg.full_width;
    engine.session.config = eng_cfg;
    let dict_changed = fresh.dict.layers != engine.user_config.dict.layers
        || fresh.dict.extra_dirs != engine.user_config.dict.extra_dirs;
    if dict_changed {
        engine.session.dict = startup_dictionary_for(&engine.paths, &fresh.dict);
        engine.lexicon_annotator = None;
        engine.voice_dict_arc = None;
    }
    engine.model_config_bufs = model_config_bufs(&fresh);
    engine.host.quick_add_hotkey = crate::host_state::resolve_quick_add_hotkey(
        &fresh.dict.quick_add_hotkey,
        voice::hotkey(&engine.voice),
        voice::polish_hotkey(&engine.voice),
    );
    engine.user_config = fresh;
    crate::cui_bridge::invalidate_cache(engine);
    let _ = crate::lexicon_store::reload_engine_lexicon(engine);
    engine_state::refresh(engine);
    0
}

/// Parses a `|`-separated `[dict].layers` list (deduplicated, order-preserving).
pub fn parse_layers_pipe(raw: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for seg in raw.split('|').map(str::trim).filter(|s| !s.is_empty()) {
        if seg.chars().any(char::is_control) {
            return Err(format!("dict.layers: invalid layer name `{seg}`"));
        }
        if !out.iter().any(|existing| existing == seg) {
            out.push(seg.to_string());
        }
    }
    if out.is_empty() {
        return Err(
            "dict.layers: at least one dictionary layer (e.g. core.ior) is required".into(),
        );
    }
    Ok(out)
}

/// Validates and atomically persists `[dict].layers` to `path` with mode `0600`.
pub fn save_dict_layers_to(path: &Path, layers: &[String]) -> Result<Vec<String>, ConfigSaveError> {
    let clean = parse_layers_pipe(&layers.join("|")).map_err(ConfigSaveError::Invalid)?;
    let mut probe = user_config::Table::new();
    let mut dict_tbl = user_config::Table::new();
    dict_tbl.insert(
        "layers".into(),
        user_config::Value::Array(clean.iter().cloned().map(user_config::Value::Str).collect()),
    );
    probe.insert("dict".into(), user_config::Value::Table(dict_tbl));
    user_config::apply(&user_config::default_table(), &probe).map_err(ConfigSaveError::Invalid)?;

    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(ConfigSaveError::Io(err.to_string())),
    };
    let updated =
        config_patch::patch_dict_layers(&existing, &clean).map_err(ConfigSaveError::Io)?;
    write_private_atomic(path, updated.as_bytes())
        .map_err(|e| ConfigSaveError::Io(e.to_string()))?;
    Ok(clean)
}

/// Persists `[dict].layers` (`|`-separated) and hot-reloads the live engine's
/// multi-layer `.ior` dictionary + annotator + voice snapshot without restart.
pub fn set_dict_layers(engine: &mut IorEngine, layers_pipe: &str) -> i32 {
    let parsed = match parse_layers_pipe(layers_pipe) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("ior: config: {err}");
            return 1;
        }
    };
    if let Some(path) = paths::active_config_path(&engine.paths) {
        match save_dict_layers_to(&path, &parsed) {
            Ok(_) => {}
            Err(ConfigSaveError::Invalid(err)) => {
                eprintln!("ior: config: {err}");
                return 1;
            }
            Err(ConfigSaveError::Io(err)) => {
                eprintln!("ior: config: failed saving {}: {err}", path.display());
                return 2;
            }
        }
    }
    engine.user_config.dict.layers = parsed;
    engine.model_config_bufs = model_config_bufs(&engine.user_config);
    engine.session.dict = startup_dictionary_for(&engine.paths, &engine.user_config.dict);
    engine.lexicon_annotator = None;
    engine.voice_dict_arc = None;
    crate::lexicon_store::sync_voice_lexicon(engine);
    engine_state::refresh(engine);
    0
}

/// Discovers installed `*.ior` dictionary packs across `extra_dirs` and
/// `resolved.data_dirs` (plus any configured layer missing on disk) and formats
/// deterministic `name<TAB>size_bytes<TAB>enabled<TAB>path` lines.
pub fn format_available_dict_packs(
    resolved: &paths::RuntimePaths,
    dict_cfg: &user_config::Dict,
) -> String {
    let dirs = crate::startup::build_dict_search_dirs(resolved, &dict_cfg.extra_dirs);
    let mut found: std::collections::BTreeMap<String, (u64, String)> =
        std::collections::BTreeMap::new();
    for dir in &dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("ior") || !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            found
                .entry(name.to_string())
                .or_insert_with(|| (size, path.display().to_string()));
        }
    }
    for layer in &dict_cfg.layers {
        let p = Path::new(layer);
        if p.is_absolute() {
            let size = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            found
                .entry(layer.clone())
                .or_insert_with(|| (size, p.display().to_string()));
        } else {
            found
                .entry(layer.clone())
                .or_insert_with(|| (0, String::new()));
        }
    }
    let mut ordered: Vec<(String, u64, String)> = found
        .into_iter()
        .map(|(name, (size, path))| (name, size, path))
        .collect();
    ordered.sort_by(|a, b| {
        let a_core = a.0 == "core.ior";
        let b_core = b.0 == "core.ior";
        b_core.cmp(&a_core).then_with(|| a.0.cmp(&b.0))
    });
    ordered
        .into_iter()
        .map(|(name, size, path)| {
            let enabled = u32::from(dict_cfg.layers.iter().any(|l| l == &name));
            format!("{name}\t{size}\t{enabled}\t{path}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("toml.tmp.{}-{seq}", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)
}

#[cfg(test)]
#[path = "config_store_tests.rs"]
mod tests;
