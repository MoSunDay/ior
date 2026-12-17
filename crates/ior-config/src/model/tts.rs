//! The `[tts]` configuration section: multi-engine speech synthesis chain
//! (remote OpenAI-compatible `/v1/audio/speech` + local `sherpa-onnx` /
//! `piper` / `espeak-ng` / macOS `say` / custom command) and audio playback
//! transport settings.

use crate::value::{Table, Value};

/// `[tts].engine`: TTS backend selection policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TtsEngineMode {
    /// `"auto"`: remote `/v1/audio/speech` first (when `endpoint` is set),
    /// then local `sherpa-onnx` -> `piper` -> `espeak-ng` / macOS `say`.
    #[default]
    Auto,
    /// `"remote"`: only the OpenAI-compatible HTTP(S) `/v1/audio/speech` service.
    Remote,
    /// `"sherpa"`: local `sherpa-onnx-offline-tts` CLI.
    Sherpa,
    /// `"piper"`: local `piper` neural TTS CLI.
    Piper,
    /// `"espeak"`: local `espeak-ng` CLI.
    Espeak,
    /// `"say"`: macOS built-in `say` CLI.
    Say,
    /// `"custom"`: explicit `tts.local_command` (reads text on stdin, outputs WAV/PCM).
    Custom,
}

impl TtsEngineMode {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            TtsEngineMode::Auto => "auto",
            TtsEngineMode::Remote => "remote",
            TtsEngineMode::Sherpa => "sherpa",
            TtsEngineMode::Piper => "piper",
            TtsEngineMode::Espeak => "espeak",
            TtsEngineMode::Say => "say",
            TtsEngineMode::Custom => "custom",
        }
    }

    /// Parses one of `"auto"|"remote"|"sherpa"|"piper"|"espeak"|"say"|"custom"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(TtsEngineMode::Auto),
            "remote" => Some(TtsEngineMode::Remote),
            "sherpa" => Some(TtsEngineMode::Sherpa),
            "piper" => Some(TtsEngineMode::Piper),
            "espeak" => Some(TtsEngineMode::Espeak),
            "say" => Some(TtsEngineMode::Say),
            "custom" => Some(TtsEngineMode::Custom),
            _ => None,
        }
    }
}

/// `[tts].response_format`: wire audio format requested from remote TTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TtsAudioFormat {
    /// `"wav"`: self-describing RIFF/WAVE PCM (carries exact sample rate).
    #[default]
    Wav,
    /// `"pcm"`: raw s16le mono PCM at `tts.sample_rate`.
    Pcm,
}

impl TtsAudioFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            TtsAudioFormat::Wav => "wav",
            TtsAudioFormat::Pcm => "pcm",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "wav" => Some(TtsAudioFormat::Wav),
            "pcm" => Some(TtsAudioFormat::Pcm),
            _ => None,
        }
    }
}

/// Top-level `[tts]` section controlling voice synthesis & playback.
#[derive(Clone, PartialEq, Eq)]
pub struct Tts {
    /// Master enable flag for TTS playback.
    pub enabled: bool,
    /// Engine selection policy (`"auto"` by default).
    pub engine: TtsEngineMode,
    /// Cascade to the next available engine in the chain on failure.
    pub fallback: bool,
    /// Optional remote OpenAI-compatible `/v1/audio/speech` endpoint (`""` = skip remote).
    pub endpoint: String,
    /// Remote TTS model id (e.g. `"kokoro"`, `"tts-1"`, `"Qwen3-TTS"`).
    pub model: String,
    /// Voice preset id (e.g. `"zf_xiaoxiao"`, `"alloy"`, `"zh"`).
    pub voice: String,
    /// User-local API key (wins over `api_key_env`; redacted in `Debug`).
    pub api_key: String,
    /// Environment variable carrying the remote TTS API key.
    pub api_key_env: String,
    /// Wire audio format (`"wav"` | `"pcm"`).
    pub response_format: TtsAudioFormat,
    /// Speech rate as an integer percentage (`50..=200`, default `100` == `1.0x`).
    pub speed_percent: u32,
    /// Fallback sample rate (Hz) for raw PCM streams (default `24_000`).
    pub sample_rate: u32,
    /// Per-sentence synthesis timeout (ms).
    pub timeout_ms: u32,
    /// Playback command (`"auto"` probes `pw-play`/`paplay`/`aplay` or `afplay`).
    pub playback_command: String,
    /// Custom or override local TTS CLI (`"auto"` probes local engines).
    pub local_command: String,
    /// Optional model directory for `sherpa-onnx-offline-tts` (`"auto"` probes XDG dir).
    pub sherpa_model_dir: String,
    /// Optional `.onnx` model path for `piper` (`"auto"` probes XDG dir).
    pub piper_model: String,
}

impl Default for Tts {
    fn default() -> Self {
        Tts {
            enabled: true,
            engine: TtsEngineMode::Auto,
            fallback: true,
            endpoint: String::new(),
            model: "tts-1".to_string(),
            voice: "zh".to_string(),
            api_key: String::new(),
            api_key_env: "IOR_TTS_API_KEY".to_string(),
            response_format: TtsAudioFormat::Wav,
            speed_percent: 100,
            sample_rate: 24_000,
            timeout_ms: 15_000,
            playback_command: "auto".to_string(),
            local_command: "auto".to_string(),
            sherpa_model_dir: "auto".to_string(),
            piper_model: "auto".to_string(),
        }
    }
}

impl std::fmt::Debug for Tts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key_state = if self.api_key.trim().is_empty() {
            "<unset>"
        } else {
            "<set>"
        };
        f.debug_struct("Tts")
            .field("enabled", &self.enabled)
            .field("engine", &self.engine)
            .field("fallback", &self.fallback)
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("voice", &self.voice)
            .field("api_key", &key_state)
            .field("api_key_env", &self.api_key_env)
            .field("response_format", &self.response_format)
            .field("speed_percent", &self.speed_percent)
            .field("sample_rate", &self.sample_rate)
            .field("timeout_ms", &self.timeout_ms)
            .field("playback_command", &self.playback_command)
            .field("local_command", &self.local_command)
            .field("sherpa_model_dir", &self.sherpa_model_dir)
            .field("piper_model", &self.piper_model)
            .finish()
    }
}

/// Renders `[tts]` into a Value table with canonical key order.
pub(crate) fn tts_table(tts: &Tts) -> Table {
    let mut table = Table::new();
    table.insert("enabled".into(), Value::Bool(tts.enabled));
    table.insert("engine".into(), Value::Str(tts.engine.as_str().to_string()));
    table.insert("fallback".into(), Value::Bool(tts.fallback));
    table.insert("endpoint".into(), Value::Str(tts.endpoint.clone()));
    table.insert("model".into(), Value::Str(tts.model.clone()));
    table.insert("voice".into(), Value::Str(tts.voice.clone()));
    table.insert("api_key".into(), Value::Str(tts.api_key.clone()));
    table.insert("api_key_env".into(), Value::Str(tts.api_key_env.clone()));
    table.insert(
        "response_format".into(),
        Value::Str(tts.response_format.as_str().to_string()),
    );
    table.insert(
        "speed_percent".into(),
        Value::Int(i64::from(tts.speed_percent)),
    );
    table.insert("sample_rate".into(), Value::Int(i64::from(tts.sample_rate)));
    table.insert("timeout_ms".into(), Value::Int(i64::from(tts.timeout_ms)));
    table.insert(
        "playback_command".into(),
        Value::Str(tts.playback_command.clone()),
    );
    table.insert(
        "local_command".into(),
        Value::Str(tts.local_command.clone()),
    );
    table.insert(
        "sherpa_model_dir".into(),
        Value::Str(tts.sherpa_model_dir.clone()),
    );
    table.insert("piper_model".into(), Value::Str(tts.piper_model.clone()));
    table
}
