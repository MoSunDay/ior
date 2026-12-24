//! Frozen settings snapshot for the voice session pipeline.
//!
//! `settings_from_config` parses `[voice]` / `[voice.asr]` / `[asr]` /
//! `[llm]` once at engine startup; the worker thread only ever sees
//! the resulting value type, including the already-probed ASR chain and
//! the optional LLM client.

use ior_config as user_config;
use llm::ChatClient;
use net::auth;
use std::ffi::CString;
use std::sync::{Arc, Mutex};
use voice::asr::{self, AsrSettings, HotwordsMode};
use voice::engine::{self, EngineConfig, EngineOptions, EnginePolicy};
use voice::hotkey::{self, Hotkey};
use voice::sensevoice::SenseVoiceConfig;

use super::lexicon_snapshot::VoiceLexiconSnapshot;

/// Frozen voice settings handed to the worker thread (cloned per session).
#[derive(Debug, Clone)]
pub struct VoiceSettings {
    /// `voice.enabled`.
    pub enabled: bool,
    /// Parsed `voice.hotkey`.
    pub hotkey: Hotkey,
    /// Display name of the hotkey (panel hints). `CString` keeps the C
    /// ABI's `const char*` NUL-terminated.
    pub hotkey_label: CString,
    /// Parsed `voice.polish_hotkey`: toggles LLM polish while recording.
    pub polish_hotkey: Hotkey,
    /// Display name of the polish hotkey (panel hints).
    pub polish_hotkey_label: CString,
    /// `voice.context_chars`: transcript tail sent as the remote ASR
    /// prompt *within one hold* (0 = off).
    pub context_chars: u32,
    /// `voice.capture_command`.
    pub capture_command: String,
    /// `voice.sample_rate`.
    pub sample_rate: u32,
    /// `voice.max_duration_ms`.
    pub max_duration_ms: u32,
    /// `voice.live`: refresh the transcript (and, when armed, the polished
    /// answer) while recording.
    pub live: bool,
    /// `voice.live_interval_ms` between live rounds.
    pub live_interval_ms: u32,
    /// `voice.lexicon_correction`: deterministic personal-lexicon correction
    /// after ASR (`04-3` / `04-4`).
    pub lexicon_correction: bool,
    /// `[voice.asr]`: resolved engine chain, preferred engine first.
    pub asr: Vec<EngineConfig>,
    /// `[llm]` chat client when `llm.enabled = true`; `None` means the
    /// polish hotkey is inert and transcripts commit raw.
    pub llm: Option<ChatClient>,
    /// `llm.system_prompt`: optional override of the built-in polish prompt.
    pub system_prompt: String,
    /// `llm.lexicon_max_entries`: max RAG entries injected per polish request.
    pub llm_lexicon_max_entries: usize,
    /// `llm.lexicon_max_chars`: max rendered chars of injected lexicon block.
    pub llm_lexicon_max_chars: usize,
    /// Immutable personal-lexicon snapshot shared lock-free across live/final
    /// voice rounds (`Arc::clone` per session, hot-swapped on lexicon reload).
    pub lexicon: Option<Arc<VoiceLexiconSnapshot>>,
    /// Non-blocking result slot filled by the background `asr.model = "auto"`
    /// probe so daemon startup never blocks on remote HTTP I/O.
    pub pending_auto_model: Option<Arc<Mutex<Option<String>>>>,
}

/// Copies the config sections into worker settings without blocking startup on
/// remote HTTP `/v1/models` probes. When `asr.model = "auto"`, uses the default
/// fallback immediately and resolves the live server model on a background
/// thread (`apply_resolved_auto_model` merges it on voice start).
pub fn settings_from_config(config: &user_config::Config) -> VoiceSettings {
    if cfg!(test) {
        settings_from_config_with(config, probe_remote_model)
    } else {
        settings_from_config_async_with(config, probe_remote_model)
    }
}

/// Non-blocking [`settings_from_config`] with an injectable probe function.
pub fn settings_from_config_async_with(
    config: &user_config::Config,
    probe: fn(&AsrSettings) -> Result<String, String>,
) -> VoiceSettings {
    if config.asr.model != asr::MODEL_AUTO {
        return settings_from_config_with(config, probe);
    }
    let slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut settings = settings_from_config_with(config, skip_sync_probe);
    settings.pending_auto_model = Some(Arc::clone(&slot));
    if let Some(EngineConfig::Remote(remote)) = settings
        .asr
        .iter()
        .find(|e| matches!(e, EngineConfig::Remote(_)))
    {
        let remote_clone = remote.clone();
        let _ = std::thread::Builder::new()
            .name("ior-asr-probe".to_string())
            .spawn(move || match probe(&remote_clone) {
                Ok(model) => {
                    let shown = asr::models_url(&remote_clone.endpoint)
                        .map(|url| url.to_url_string())
                        .unwrap_or_else(|_| format!("{}/v1/models", remote_clone.endpoint));
                    eprintln!("ior: asr model auto -> {model} (from {shown})");
                    if let Ok(mut guard) = slot.lock() {
                        *guard = Some(model);
                    }
                }
                Err(reason) => {
                    eprintln!(
                        "ior: asr model auto not resolved ({reason}); using {} \
                         (set asr.model to pin a model)",
                        asr::MODEL_FALLBACK
                    );
                }
            });
    }
    settings
}

/// Merges any asynchronously resolved `asr.model = "auto"` id into `settings`.
pub fn apply_resolved_auto_model(settings: &mut VoiceSettings) {
    let resolved = settings
        .pending_auto_model
        .as_ref()
        .and_then(|slot| slot.try_lock().ok().and_then(|guard| guard.clone()));
    if let Some(model) = resolved {
        for eng in &mut settings.asr {
            if let EngineConfig::Remote(ref mut remote) = eng {
                remote.model = model.clone();
            }
        }
        settings.pending_auto_model = None;
    }
}

fn skip_sync_probe(_remote: &AsrSettings) -> Result<String, String> {
    Err("deferred to background probe".to_string())
}

/// [`settings_from_config`] with the `/v1/models` probe injected, so the
/// resolution logic is unit-testable without a network.
pub fn settings_from_config_with(
    config: &user_config::Config,
    probe: fn(&AsrSettings) -> Result<String, String>,
) -> VoiceSettings {
    let hotkey = parse_hotkey_spec("voice.hotkey", &config.voice.hotkey);
    let mut polish_hotkey = parse_hotkey_spec("voice.polish_hotkey", &config.voice.polish_hotkey);
    if polish_hotkey.keysym != 0 && polish_hotkey == hotkey {
        // The voice hotkey is handled first and would always win, so the
        // same key can never reach the polish toggle: treat it as "none"
        // instead of showing a hint that does not work.
        eprintln!(
            "ior: voice.polish_hotkey {:?} equals voice.hotkey; polish hotkey disabled",
            config.voice.polish_hotkey
        );
        polish_hotkey = Hotkey { keysym: 0, mods: 0 };
    }
    let mut remote = AsrSettings {
        endpoint: config.asr.endpoint.clone(),
        model: config.asr.model.clone(),
        api_key: auth::Secret::new(config.asr.api_key.clone()),
        api_key_env: config.asr.api_key_env.clone(),
        language: config.asr.language.clone(),
        timeout_ms: u64::from(config.asr.timeout_ms),
        hotwords_mode: map_hotwords_mode(config.asr.hotwords_mode),
        hotwords_max_count: config.asr.hotwords_max_count as usize,
    };
    remote.model = resolve_model(remote.model.clone(), &remote, probe);
    let options = EngineOptions {
        policy: engine_policy(config.voice.asr.engine),
        fallback: config.voice.asr.fallback,
        sensevoice: SenseVoiceConfig {
            command: config.voice.asr.sensevoice_command.clone(),
            model_dir: config.voice.asr.sensevoice_model_dir.clone(),
            num_threads: config.voice.asr.sensevoice_threads,
            timeout_ms: u64::from(config.voice.asr.timeout_ms),
        },
        remote,
    };
    let asr = engine::resolve_chain(&options);
    log_engine_chain(&asr, config.voice.asr.engine);
    VoiceSettings {
        enabled: config.voice.enabled,
        hotkey_label: hotkey_label(hotkey),
        hotkey,
        polish_hotkey_label: hotkey_label(polish_hotkey),
        polish_hotkey,
        context_chars: config.voice.context_chars,
        capture_command: config.voice.capture_command.clone(),
        sample_rate: config.voice.sample_rate,
        max_duration_ms: config.voice.max_duration_ms,
        live: config.voice.live,
        live_interval_ms: config.voice.live_interval_ms,
        lexicon_correction: config.voice.lexicon_correction,
        asr,
        llm: config.llm.enabled.then(|| {
            let client = ChatClient::new(
                config.llm.endpoint.clone(),
                config.llm.model.clone(),
                config.llm.api_key_env.clone(),
                u64::from(config.llm.timeout_ms),
                config.llm.max_tokens,
            )
            .with_api_key(auth::Secret::new(config.llm.api_key.clone()));
            if config.llm.disable_thinking {
                client.with_thinking_disabled()
            } else {
                client
            }
        }),
        system_prompt: config.llm.system_prompt.clone(),
        llm_lexicon_max_entries: config.llm.lexicon_max_entries as usize,
        llm_lexicon_max_chars: config.llm.lexicon_max_chars as usize,
        lexicon: None,
        pending_auto_model: None,
    }
}

/// Parses one `voice.*_hotkey` spec. `none` (or any unparsable spec) is
/// a dead hotkey (`keysym 0`, which never matches a real key) after a
/// journal diagnostic.
fn parse_hotkey_spec(key: &str, spec: &str) -> Hotkey {
    let disabled = Hotkey { keysym: 0, mods: 0 };
    let spec = spec.trim();
    if spec.eq_ignore_ascii_case("none") {
        return disabled;
    }
    match hotkey::parse_hotkey(spec) {
        Some(hotkey) => hotkey,
        None => {
            eprintln!(
                "ior: {key} {spec:?} not recognized; hotkey disabled \
                 (use e.g. \"ctrl+grave\", or \"none\" to turn it off)"
            );
            disabled
        }
    }
}

/// Panel-facing name of a hotkey (`ctrl+\``); `none` when dead.
fn hotkey_label(hotkey: Hotkey) -> CString {
    let name = if hotkey.keysym == 0 {
        "none".to_string()
    } else {
        hotkey::hotkey_name(hotkey)
    };
    CString::new(name).expect("hotkey label has no NUL")
}

/// Maps the configured model onto the frozen one: concrete ids pass
/// through; [`asr::MODEL_AUTO`] is resolved through `probe`, falling
/// back to [`asr::MODEL_FALLBACK`] with a journal line either way.
fn resolve_model(
    configured: String,
    remote: &AsrSettings,
    probe: fn(&AsrSettings) -> Result<String, String>,
) -> String {
    if configured != asr::MODEL_AUTO {
        return configured;
    }
    match probe(remote) {
        Ok(model) => {
            let shown = asr::models_url(&remote.endpoint)
                .map(|url| url.to_url_string())
                .unwrap_or_else(|_| format!("{}/v1/models", remote.endpoint));
            eprintln!("ior: asr model auto -> {model} (from {shown})");
            model
        }
        Err(reason) => {
            if reason != "deferred to background probe" {
                eprintln!(
                    "ior: asr model auto not resolved ({reason}); using {} \
                     (set asr.model to pin a model)",
                    asr::MODEL_FALLBACK
                );
            }
            asr::MODEL_FALLBACK.to_string()
        }
    }
}

/// The deployed probe: GET `/v1/models`. Under `cfg(test)` the suite
/// must stay hermetic, so the probe reports "skipped" and the resolver
/// falls back (stub probes cover the real logic).
fn probe_remote_model(remote: &AsrSettings) -> Result<String, String> {
    if cfg!(test) {
        return Err("model probe skipped under cfg(test)".to_string());
    }
    asr::resolve_auto_model(remote)
}

fn map_hotwords_mode(mode: user_config::HotwordsMode) -> HotwordsMode {
    match mode {
        user_config::HotwordsMode::Auto => HotwordsMode::Auto,
        user_config::HotwordsMode::Hotwords => HotwordsMode::Hotwords,
        user_config::HotwordsMode::Prompt => HotwordsMode::Prompt,
        user_config::HotwordsMode::Off => HotwordsMode::Off,
    }
}

fn engine_policy(mode: user_config::AsrEngineMode) -> EnginePolicy {
    match mode {
        user_config::AsrEngineMode::Auto => EnginePolicy::Auto,
        user_config::AsrEngineMode::SenseVoice => EnginePolicy::SenseVoice,
        user_config::AsrEngineMode::Remote => EnginePolicy::Remote,
    }
}

/// Startup engine-chain journal; a missing local engine adds a hint line.
fn log_engine_chain(chain: &[EngineConfig], mode: user_config::AsrEngineMode) {
    if engine::detect_gpu() {
        eprintln!("ior: asr GPU detected (no GPU engine yet; using configured chain)");
    }
    if chain.is_empty() {
        eprintln!(
            "ior: asr no engine available (voice.asr.engine = \"sensevoice\" with fallback = false)"
        );
        return;
    }
    eprintln!("ior: asr engines: {}", engine::chain_summary(chain));
    for item in chain {
        if let EngineConfig::SenseVoice(sv) = item {
            if let Some(reason) = sv.hotwords_support.unsupported_reason() {
                eprintln!("ior: asr local sensevoice hotwords skipped ({reason})");
            }
        }
    }
    let has_local = chain
        .iter()
        .any(|engine| matches!(engine, EngineConfig::SenseVoice(_)));
    if !has_local && mode != user_config::AsrEngineMode::Remote {
        eprintln!(
            "ior: asr local SenseVoice unavailable; install sherpa-onnx-offline and run \
             scripts/download_models.sh --sensevoice (or set voice.asr.sensevoice_command / \
             voice.asr.sensevoice_model_dir)"
        );
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod settings_tests;
