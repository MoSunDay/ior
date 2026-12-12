//! `[asr]` and `[llm]`: the two OpenAI-compatible endpoints (remote
//! transcription, polish chat). Split from `model.rs` to keep that module
//! inside the repo line budget; semantics are plain data + free functions.

use crate::value::{Table, Value};

/// `[asr].protocol` / `[llm].protocol`: wire protocol of the endpoint.
/// Only OpenAI-compatible HTTP exists; the enum exists so an unknown
/// value is a precise schema error instead of a silent guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApiProtocol {
    /// `"openai"`: OpenAI-compatible HTTP(S) (`/v1/audio/transcriptions`,
    /// `/v1/chat/completions`).
    #[default]
    OpenAi,
}

impl ApiProtocol {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            ApiProtocol::OpenAi => "openai",
        }
    }

    /// Parses `"openai"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "openai" => Some(ApiProtocol::OpenAi),
            _ => None,
        }
    }
}

/// `[asr].hotwords_mode`: how personal lexicon hotwords are sent to the
/// remote `/v1/audio/transcriptions` endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HotwordsMode {
    /// `"auto"` (default): sends `hotwords` only to engines known to honor it
    /// safely without echo (Fun-ASR / Paraformer), and never stuffs wordlists
    /// into `prompt` on Qwen3-ASR / Whisper.
    #[default]
    Auto,
    /// `"hotwords"`: always attach a `hotwords` multipart form field.
    Hotwords,
    /// `"prompt"`: opt-in wordlist bias via `prompt` (for Whisper-style servers).
    Prompt,
    /// `"off"`: never send hotwords to remote ASR.
    Off,
}

impl HotwordsMode {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            HotwordsMode::Auto => "auto",
            HotwordsMode::Hotwords => "hotwords",
            HotwordsMode::Prompt => "prompt",
            HotwordsMode::Off => "off",
        }
    }

    /// Parses `"auto"` | `"hotwords"` | `"prompt"` | `"off"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(HotwordsMode::Auto),
            "hotwords" => Some(HotwordsMode::Hotwords),
            "prompt" => Some(HotwordsMode::Prompt),
            "off" => Some(HotwordsMode::Off),
            _ => None,
        }
    }
}

/// The `[asr]` section: the remote transcription service (OpenAI-
/// compatible `/v1/audio/transcriptions`; the defaults point at the
/// node02 service, `docs/NODE04-DEPLOY.md` describes the node04 GPU
/// deployment). Formerly `[llm.asr]`, which still parses as a
/// deprecated alias.
#[derive(Clone, PartialEq, Eq)]
pub struct Asr {
    /// Wire protocol (only `"openai"`).
    pub protocol: ApiProtocol,
    /// Service URL (`http://` or `https://`).
    pub endpoint: String,
    /// Model id, `"auto"` (default) probes the service's `/v1/models`
    /// and picks its audio model; any concrete id is sent verbatim.
    pub model: String,
    /// API key written directly in the (user-local, never committed)
    /// config file; trimmed, empty = unused. Wins over `api_key_env`.
    pub api_key: String,
    /// Environment variable holding the API key; the key itself never
    /// enters the config file (unset = no Authorization header).
    pub api_key_env: String,
    /// ISO language hint passed to the service (`"zh"`).
    pub language: String,
    /// Per-request network timeout.
    pub timeout_ms: u32,
    /// Remote hotword injection strategy (`"auto"` | `"hotwords"` | `"prompt"` | `"off"`).
    pub hotwords_mode: HotwordsMode,
    /// Maximum number of personal lexicon terms sent per remote ASR request (0..=500).
    pub hotwords_max_count: u32,
}

impl Default for Asr {
    fn default() -> Self {
        Asr {
            protocol: ApiProtocol::default(),
            endpoint: "http://node02:8000/v1/audio/transcriptions".to_string(),
            model: "auto".to_string(),
            api_key: String::new(),
            api_key_env: "IOR_ASR_API_KEY".to_string(),
            language: "zh".to_string(),
            timeout_ms: 15_000,
            hotwords_mode: HotwordsMode::Auto,
            hotwords_max_count: 50,
        }
    }
}

impl std::fmt::Debug for Asr {
    /// Debug output never contains the key: it prints `<set>` / `<unset>`
    /// so a journal line cannot leak a credential.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asr")
            .field("protocol", &self.protocol)
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("api_key", &secret_state(&self.api_key))
            .field("api_key_env", &self.api_key_env)
            .field("language", &self.language)
            .field("timeout_ms", &self.timeout_ms)
            .field("hotwords_mode", &self.hotwords_mode)
            .field("hotwords_max_count", &self.hotwords_max_count)
            .finish()
    }
}

/// `<set>` / `<unset>` marker for a raw config key.
fn secret_state(key: &str) -> &'static str {
    if key.trim().is_empty() {
        "<unset>"
    } else {
        "<set>"
    }
}

/// The `[llm]` section: the polish chat endpoint. The LLM only runs when
/// the user armed polish (`voice.polish_hotkey`) during a recording; when
/// the endpoint is unavailable the raw transcript is committed instead, so
/// voice input never depends on the model. There is no live flag and no
/// cursor context any more: the prompt is one system prompt plus the
/// current transcript.
#[derive(Clone, PartialEq, Eq)]
pub struct Llm {
    /// Offer polish at all (`false` also disables the polish hotkey).
    pub enabled: bool,
    /// Wire protocol (only `"openai"`).
    pub protocol: ApiProtocol,
    /// OpenAI-compatible chat completions URL.
    pub endpoint: String,
    /// Chat model id.
    pub model: String,
    /// API key written directly in the (user-local, never committed)
    /// config file; trimmed, empty = unused. Wins over `api_key_env`.
    pub api_key: String,
    /// Environment variable holding the API key (see `Asr::api_key_env`).
    pub api_key_env: String,
    /// Per-request network timeout, milliseconds (100..=600000).
    pub timeout_ms: u32,
    /// Generation cap per request (16..=8192).
    pub max_tokens: u32,
    /// Optional override of the built-in polish system prompt
    /// (supports multiline via `\n`; empty = built-in).
    pub system_prompt: String,
    /// Serialize `chat_template_kwargs.enable_thinking = false` for
    /// Qwen3-style thinking models (default true for node04 Qwen3.8-27B).
    pub disable_thinking: bool,
    /// Maximum personal-lexicon entries retrieved per LLM polish call (0..=100).
    pub lexicon_max_entries: u32,
    /// Maximum rendered character budget for the injected lexicon block (0..=8000).
    pub lexicon_max_chars: u32,
}

impl Default for Llm {
    fn default() -> Self {
        Llm {
            enabled: true,
            protocol: ApiProtocol::default(),
            endpoint: "http://node04:8081/v1/chat/completions".to_string(),
            model: "Qwen3.8-27B".to_string(),
            api_key: String::new(),
            api_key_env: "IOR_LLM_API_KEY".to_string(),
            timeout_ms: 30_000,
            max_tokens: 1_024,
            system_prompt: String::new(),
            disable_thinking: true,
            lexicon_max_entries: 24,
            lexicon_max_chars: 1_200,
        }
    }
}

impl std::fmt::Debug for Llm {
    /// Debug output never contains the key: it prints `<set>` / `<unset>`
    /// so a journal line cannot leak a credential.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Llm")
            .field("enabled", &self.enabled)
            .field("protocol", &self.protocol)
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("api_key", &secret_state(&self.api_key))
            .field("api_key_env", &self.api_key_env)
            .field("timeout_ms", &self.timeout_ms)
            .field("max_tokens", &self.max_tokens)
            .field("system_prompt", &self.system_prompt)
            .field("disable_thinking", &self.disable_thinking)
            .field("lexicon_max_entries", &self.lexicon_max_entries)
            .field("lexicon_max_chars", &self.lexicon_max_chars)
            .finish()
    }
}

/// Renders the `[asr]` section in canonical key order (9 keys).
pub(super) fn asr_table(asr: &Asr) -> Table {
    let mut table = Table::new();
    table.insert(
        "protocol".into(),
        Value::Str(asr.protocol.as_str().to_string()),
    );
    table.insert("endpoint".into(), Value::Str(asr.endpoint.clone()));
    table.insert("model".into(), Value::Str(asr.model.clone()));
    table.insert("api_key".into(), Value::Str(asr.api_key.clone()));
    table.insert("api_key_env".into(), Value::Str(asr.api_key_env.clone()));
    table.insert("language".into(), Value::Str(asr.language.clone()));
    table.insert("timeout_ms".into(), Value::Int(i64::from(asr.timeout_ms)));
    table.insert(
        "hotwords_mode".into(),
        Value::Str(asr.hotwords_mode.as_str().to_string()),
    );
    table.insert(
        "hotwords_max_count".into(),
        Value::Int(i64::from(asr.hotwords_max_count)),
    );
    table
}

/// Renders the `[llm]` section in canonical key order (10 keys).
pub(super) fn llm_table(llm: &Llm) -> Table {
    let mut table = Table::new();
    table.insert("enabled".into(), Value::Bool(llm.enabled));
    table.insert(
        "protocol".into(),
        Value::Str(llm.protocol.as_str().to_string()),
    );
    table.insert("endpoint".into(), Value::Str(llm.endpoint.clone()));
    table.insert("model".into(), Value::Str(llm.model.clone()));
    table.insert("api_key".into(), Value::Str(llm.api_key.clone()));
    table.insert("api_key_env".into(), Value::Str(llm.api_key_env.clone()));
    table.insert("timeout_ms".into(), Value::Int(i64::from(llm.timeout_ms)));
    table.insert("max_tokens".into(), Value::Int(i64::from(llm.max_tokens)));
    table.insert(
        "system_prompt".into(),
        Value::Str(llm.system_prompt.clone()),
    );
    table.insert("disable_thinking".into(), Value::Bool(llm.disable_thinking));
    table.insert(
        "lexicon_max_entries".into(),
        Value::Int(i64::from(llm.lexicon_max_entries)),
    );
    table.insert(
        "lexicon_max_chars".into(),
        Value::Int(i64::from(llm.lexicon_max_chars)),
    );
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_protocol_roundtrips() {
        assert_eq!(ApiProtocol::default(), ApiProtocol::OpenAi);
        assert_eq!(ApiProtocol::parse("openai"), Some(ApiProtocol::OpenAi));
        assert_eq!(ApiProtocol::OpenAi.as_str(), "openai");
        assert_eq!(ApiProtocol::parse("grpc"), None);
        assert_eq!(
            ApiProtocol::parse("OpenAi"),
            None,
            "case-sensitive like the other enums"
        );
    }

    #[test]
    fn keys_render_in_canonical_order() {
        let asr = asr_table(&Asr::default());
        assert_eq!(asr.len(), 9);
        let keys: Vec<&str> = asr.iter().map(|(key, _)| key).collect();
        assert_eq!(
            keys,
            [
                "protocol",
                "endpoint",
                "model",
                "api_key",
                "api_key_env",
                "language",
                "timeout_ms",
                "hotwords_mode",
                "hotwords_max_count",
            ]
        );
        let llm = llm_table(&Llm::default());
        assert_eq!(llm.len(), 12);
        let keys: Vec<&str> = llm.iter().map(|(key, _)| key).collect();
        assert_eq!(
            keys,
            [
                "enabled",
                "protocol",
                "endpoint",
                "model",
                "api_key",
                "api_key_env",
                "timeout_ms",
                "max_tokens",
                "system_prompt",
                "disable_thinking",
                "lexicon_max_entries",
                "lexicon_max_chars",
            ]
        );
    }

    #[test]
    fn debug_output_never_contains_the_api_key() {
        let asr = Asr {
            api_key: "sk-asr-secret".to_string(),
            ..Asr::default()
        };
        let llm = Llm {
            api_key: "sk-llm-secret".to_string(),
            ..Llm::default()
        };
        let text = format!("{asr:?} {llm:?}");
        assert!(text.contains("<set>"), "{text}");
        assert!(!text.contains("sk-asr-secret"), "{text}");
        assert!(!text.contains("sk-llm-secret"), "{text}");
        assert!(!format!("{:?}", Asr::default()).contains("<set>"));
    }

    #[test]
    fn section_tables_roundtrip_through_the_schema() {
        let loaded = crate::schema::from_table(&crate::model::default_table()).expect("defaults");
        assert_eq!(loaded.config.asr, Asr::default());
        assert_eq!(loaded.config.llm, Llm::default());
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }
}
