//! The `[opencoder]` configuration section: continuous voice-control hotkey
//! (`ctrl+k`), OpenCoder CLI invocation settings, energy-VAD utterance
//! segmentation thresholds, full-duplex AEC / barge-in controls, and desktop
//! notification toggle.

use crate::value::{Table, Value};

/// `[opencoder].aec_mode`: acoustic echo cancellation strategy for full-duplex
/// voice conversations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AecMode {
    /// `"auto"` (default): use PipeWire WebRTC `module-echo-cancel` on Linux
    /// when available, layered with software NLMS double-talk suppression;
    /// otherwise fall back seamlessly to software NLMS AEC.
    #[default]
    Auto,
    /// `"pipewire"`: prefer PipeWire WebRTC echo cancellation (degrades to
    /// software NLMS if PipeWire module is absent).
    Pipewire,
    /// `"software"`: pure-Rust NLMS adaptive echo cancellation only.
    Software,
    /// `"off"`: disable AEC processing (only recommended with headphones).
    Off,
}

impl AecMode {
    pub fn as_str(self) -> &'static str {
        match self {
            AecMode::Auto => "auto",
            AecMode::Pipewire => "pipewire",
            AecMode::Software => "software",
            AecMode::Off => "off",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(AecMode::Auto),
            "pipewire" => Some(AecMode::Pipewire),
            "software" => Some(AecMode::Software),
            "off" => Some(AecMode::Off),
            _ => None,
        }
    }
}

/// The `[opencoder]` section controlling hands-free voice-to-OpenCoder CLI execution.
#[derive(Clone, PartialEq, Eq)]
pub struct Opencoder {
    /// Master toggle (hotkey is dead while false).
    pub enabled: bool,
    /// Toggle hotkey spec (default `"ctrl+k"`; `"none"` or `""` disables).
    /// First press activates continuous listening + OpenCoder session context;
    /// second press stops capture, aborts any running task, and resets context.
    pub hotkey: String,
    /// CLI executable or whitespace-separated argv prefix (default `"opencoder"`).
    pub command: String,
    /// Working directory passed via `--workdir` (`""` resolves to the dedicated
    /// UI-control workspace bound to OpenCoder Env `opencoder.env`).
    pub workdir: String,
    /// Dedicated OpenCoder Env name under `~/.opencoder/envs/<env>` used to
    /// isolate model/provider config, registered CLI (`ior-desktop`), and
    /// skills (`chrome-headless: false`) from global OpenCoder config.
    pub env: String,
    /// Provider key registered inside `~/.opencoder/envs/<env>/config.json`
    /// (default `"node03-qwen4"`).
    pub env_provider: String,
    /// OpenAI-compatible base URL written into the dedicated Env provider
    /// (default `"http://node03:9001/v1"`; `""` disables managed model sync so
    /// hand-edited Env `config.json` is preserved).
    pub env_base_url: String,
    /// Model ID served by `env_base_url` and bound as primary + `act`/`plan`
    /// model inside the dedicated Env (default `"Qwen4-35B-A3B-FP8"`; `""`
    /// disables managed model sync).
    pub env_model: String,
    /// Optional user-local API key for the dedicated Env provider (wins over
    /// `env_api_key_env`; redacted in `Debug`; empty on unauthenticated LAN).
    pub env_api_key: String,
    /// Optional environment variable name written as `{VAR}` into the
    /// dedicated Env provider's `api_key` when `env_api_key` is empty.
    pub env_api_key_env: String,
    /// Context window limit written to the dedicated Env's `config.json`
    /// (`0` omits the field; default `312_000` matching `node03` Qwen4).
    pub env_context_limit: u32,
    /// Optional `--model` override (`""` uses the dedicated Env's model).
    pub model: String,
    /// Optional `--agent` override (`""` uses OpenCoder's default agent).
    pub agent: String,
    /// Optional additional instructions appended to the built-in startup
    /// desktop UI system prompt passed via `--prompt-file`.
    pub system_prompt: String,
    /// Trailing silence (ms) after speech before an utterance auto-submits.
    pub silence_ms: u32,
    /// Minimum RMS speech energy floor (s16le scale `50..=10000`, default `450`).
    pub vad_threshold: u32,
    /// Minimum voiced speech duration (ms) to ignore clicks/coughs.
    pub min_speech_ms: u32,
    /// Hard cap (ms) on one spoken utterance before auto-flushing.
    pub max_utterance_ms: u32,
    /// Per-turn `opencoder run` execution timeout (ms).
    pub timeout_ms: u32,
    /// Emit desktop notifications (`notify-send`) on key state transitions (default `false`).
    pub notify: bool,
    /// Enable full-duplex voice conversation (streaming TTS + AEC + barge-in).
    pub duplex: bool,
    /// Acoustic echo cancellation mode (`"auto"` | `"pipewire"` | `"software"` | `"off"`).
    pub aec_mode: AecMode,
    /// Allow speaking during TTS playback to duck & interrupt playback immediately.
    pub barge_in: bool,
    /// Sustained non-echo near-end speech (ms) required to hard-stop TTS (`60..=1000`).
    pub barge_in_ms: u32,
    /// Percentage boost (`100..=400`, default `180`) applied to software-AEC onset
    /// threshold while speaker audio is actively playing to prevent echo triggers.
    pub barge_in_threshold_boost: u32,
    /// Post-playback room reverberation guard window (ms, `0..=1500`, default `250`).
    pub echo_tail_ms: u32,
    /// Briefly speak tool progress milestones in addition to final replies (default `false`).
    pub speak_progress: bool,
}

impl Default for Opencoder {
    fn default() -> Self {
        Opencoder {
            enabled: true,
            hotkey: "ctrl+k".to_string(),
            command: "opencoder".to_string(),
            workdir: String::new(),
            env: "ior-desktop-ui".to_string(),
            env_provider: "node03-qwen4".to_string(),
            env_base_url: "http://node03:9001/v1".to_string(),
            env_model: "Qwen4-35B-A3B-FP8".to_string(),
            env_api_key: String::new(),
            env_api_key_env: String::new(),
            env_context_limit: 312_000,
            model: String::new(),
            agent: String::new(),
            system_prompt: String::new(),
            silence_ms: 1_500,
            vad_threshold: 450,
            min_speech_ms: 300,
            max_utterance_ms: 30_000,
            timeout_ms: 180_000,
            notify: false,
            duplex: true,
            aec_mode: AecMode::Auto,
            barge_in: true,
            barge_in_ms: 160,
            barge_in_threshold_boost: 180,
            echo_tail_ms: 250,
            speak_progress: false,
        }
    }
}

impl std::fmt::Debug for Opencoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key_state = if self.env_api_key.trim().is_empty() {
            "<unset>"
        } else {
            "<set>"
        };
        f.debug_struct("Opencoder")
            .field("enabled", &self.enabled)
            .field("hotkey", &self.hotkey)
            .field("command", &self.command)
            .field("workdir", &self.workdir)
            .field("env", &self.env)
            .field("env_provider", &self.env_provider)
            .field("env_base_url", &self.env_base_url)
            .field("env_model", &self.env_model)
            .field("env_api_key", &key_state)
            .field("env_api_key_env", &self.env_api_key_env)
            .field("env_context_limit", &self.env_context_limit)
            .field("model", &self.model)
            .field("agent", &self.agent)
            .field("system_prompt", &self.system_prompt)
            .field("silence_ms", &self.silence_ms)
            .field("vad_threshold", &self.vad_threshold)
            .field("min_speech_ms", &self.min_speech_ms)
            .field("max_utterance_ms", &self.max_utterance_ms)
            .field("timeout_ms", &self.timeout_ms)
            .field("notify", &self.notify)
            .field("duplex", &self.duplex)
            .field("aec_mode", &self.aec_mode)
            .field("barge_in", &self.barge_in)
            .field("barge_in_ms", &self.barge_in_ms)
            .field("barge_in_threshold_boost", &self.barge_in_threshold_boost)
            .field("echo_tail_ms", &self.echo_tail_ms)
            .field("speak_progress", &self.speak_progress)
            .finish()
    }
}

/// Renders `[opencoder]` into a Value table with canonical key order.
pub(crate) fn opencoder_table(oc: &Opencoder) -> Table {
    let mut table = Table::new();
    table.insert("enabled".into(), Value::Bool(oc.enabled));
    table.insert("hotkey".into(), Value::Str(oc.hotkey.clone()));
    table.insert("command".into(), Value::Str(oc.command.clone()));
    table.insert("workdir".into(), Value::Str(oc.workdir.clone()));
    table.insert("env".into(), Value::Str(oc.env.clone()));
    table.insert("env_provider".into(), Value::Str(oc.env_provider.clone()));
    table.insert("env_base_url".into(), Value::Str(oc.env_base_url.clone()));
    table.insert("env_model".into(), Value::Str(oc.env_model.clone()));
    table.insert("env_api_key".into(), Value::Str(oc.env_api_key.clone()));
    table.insert(
        "env_api_key_env".into(),
        Value::Str(oc.env_api_key_env.clone()),
    );
    table.insert(
        "env_context_limit".into(),
        Value::Int(i64::from(oc.env_context_limit)),
    );
    table.insert("model".into(), Value::Str(oc.model.clone()));
    table.insert("agent".into(), Value::Str(oc.agent.clone()));
    table.insert("system_prompt".into(), Value::Str(oc.system_prompt.clone()));
    table.insert("silence_ms".into(), Value::Int(i64::from(oc.silence_ms)));
    table.insert(
        "vad_threshold".into(),
        Value::Int(i64::from(oc.vad_threshold)),
    );
    table.insert(
        "min_speech_ms".into(),
        Value::Int(i64::from(oc.min_speech_ms)),
    );
    table.insert(
        "max_utterance_ms".into(),
        Value::Int(i64::from(oc.max_utterance_ms)),
    );
    table.insert("timeout_ms".into(), Value::Int(i64::from(oc.timeout_ms)));
    table.insert("notify".into(), Value::Bool(oc.notify));
    table.insert("duplex".into(), Value::Bool(oc.duplex));
    table.insert(
        "aec_mode".into(),
        Value::Str(oc.aec_mode.as_str().to_string()),
    );
    table.insert("barge_in".into(), Value::Bool(oc.barge_in));
    table.insert("barge_in_ms".into(), Value::Int(i64::from(oc.barge_in_ms)));
    table.insert(
        "barge_in_threshold_boost".into(),
        Value::Int(i64::from(oc.barge_in_threshold_boost)),
    );
    table.insert(
        "echo_tail_ms".into(),
        Value::Int(i64::from(oc.echo_tail_ms)),
    );
    table.insert("speak_progress".into(), Value::Bool(oc.speak_progress));
    table
}
