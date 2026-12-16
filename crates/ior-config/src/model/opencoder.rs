//! The `[opencoder]` configuration section: continuous voice-control hotkey
//! (`ctrl+k`), OpenCoder CLI invocation settings, energy-VAD utterance
//! segmentation thresholds, and desktop notification toggle.

use crate::value::{Table, Value};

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
    table
}
