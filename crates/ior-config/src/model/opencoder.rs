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
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// UI-control workspace bound to OpenCoder Env `ior-desktop-ui`).
    pub workdir: String,
    /// Optional `--model` override (`""` uses OpenCoder's default model).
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
    /// Emit desktop notifications (`notify-send`) on key state transitions.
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
            model: String::new(),
            agent: String::new(),
            system_prompt: String::new(),
            silence_ms: 1_500,
            vad_threshold: 450,
            min_speech_ms: 300,
            max_utterance_ms: 30_000,
            timeout_ms: 180_000,
            notify: true,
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

/// Renders `[opencoder]` into a Value table with canonical key order.
pub(crate) fn opencoder_table(oc: &Opencoder) -> Table {
    let mut table = Table::new();
    table.insert("enabled".into(), Value::Bool(oc.enabled));
    table.insert("hotkey".into(), Value::Str(oc.hotkey.clone()));
    table.insert("command".into(), Value::Str(oc.command.clone()));
    table.insert("workdir".into(), Value::Str(oc.workdir.clone()));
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
