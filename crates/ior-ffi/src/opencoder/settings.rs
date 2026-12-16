//! Frozen settings snapshot for the continuous OpenCoder voice-control runtime.

use std::ffi::CString;
use std::path::PathBuf;

use ior_config as user_config;
use voice::hotkey::{self, Hotkey, MOD_ALT, MOD_CTRL, MOD_SUPER};

use super::oc_env;

/// Frozen `[opencoder]` settings handed to capture & executor worker threads.
#[derive(Debug, Clone)]
pub struct OpencoderSettings {
    /// Master enable flag (`opencoder.enabled`).
    pub enabled: bool,
    /// Parsed `opencoder.hotkey` (`keysym == 0` when disabled/conflicting).
    pub hotkey: Hotkey,
    /// Display name of the hotkey (e.g. `"ctrl+k"`), NUL-terminated for C ABI.
    pub hotkey_label: CString,
    /// Executable + fixed prefix args split from `opencoder.command`.
    pub command_argv: Vec<String>,
    /// Resolved working directory (`--workdir`).
    pub workdir: PathBuf,
    /// True when `opencoder.workdir` was empty and resolved to the dedicated
    /// `ior-desktop-ui` Env workspace.
    pub uses_dedicated_env: bool,
    /// Optional `--model` override.
    pub model: String,
    /// Optional `--agent` override.
    pub agent: String,
    /// Optional `--prompt-file` text override.
    pub system_prompt: String,
    /// Trailing silence (ms) before an utterance auto-submits.
    pub silence_ms: u32,
    /// Minimum RMS speech amplitude floor (s16le).
    pub vad_threshold: u32,
    /// Minimum voiced speech duration (ms).
    pub min_speech_ms: u32,
    /// Hard cap per single utterance (ms).
    pub max_utterance_ms: u32,
    /// Per-turn `opencoder run` wall-clock timeout (ms).
    pub timeout_ms: u64,
    /// Emit desktop notifications (`notify-send`) on key transitions.
    pub notify: bool,
}

/// Freezes `[opencoder]` settings from `config`, disabling the hotkey if it
/// lacks a non-Shift modifier or collides with `voice_hk` / `polish_hk`.
pub fn settings_from_config(
    config: &user_config::Config,
    voice_hk: (u32, u32),
    polish_hk: (u32, u32),
) -> OpencoderSettings {
    let oc = &config.opencoder;
    let hotkey = resolve_hotkey(&oc.hotkey, voice_hk, polish_hk);
    let hotkey_label = make_hotkey_label(hotkey);
    let command_argv = parse_command_argv(&oc.command);
    let uses_dedicated_env = oc.workdir.trim().is_empty();
    let workdir = resolve_workdir(&oc.workdir);
    OpencoderSettings {
        enabled: oc.enabled,
        hotkey,
        hotkey_label,
        command_argv,
        workdir,
        uses_dedicated_env,
        model: oc.model.trim().to_string(),
        agent: oc.agent.trim().to_string(),
        system_prompt: oc.system_prompt.trim().to_string(),
        silence_ms: oc.silence_ms,
        vad_threshold: oc.vad_threshold,
        min_speech_ms: oc.min_speech_ms,
        max_utterance_ms: oc.max_utterance_ms,
        timeout_ms: u64::from(oc.timeout_ms),
        notify: oc.notify,
    }
}

/// Parses `opencoder.hotkey` with modifier and collision checks.
pub fn resolve_hotkey(spec: &str, voice_hk: (u32, u32), polish_hk: (u32, u32)) -> Hotkey {
    let disabled = Hotkey { keysym: 0, mods: 0 };
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return disabled;
    }
    let Some(parsed) = hotkey::parse_hotkey(trimmed) else {
        eprintln!("ior: opencoder.hotkey {trimmed:?} not recognized; disabled");
        return disabled;
    };
    let non_shift_mods = MOD_CTRL | MOD_ALT | MOD_SUPER;
    if (parsed.mods & non_shift_mods) == 0 {
        eprintln!(
            "ior: opencoder.hotkey {trimmed:?} must include ctrl/alt/super to avoid typing conflict; disabled"
        );
        return disabled;
    }
    let pair = (parsed.keysym, parsed.mods);
    if (voice_hk.0 != 0 && pair == voice_hk) || (polish_hk.0 != 0 && pair == polish_hk) {
        eprintln!("ior: opencoder.hotkey {trimmed:?} conflicts with voice hotkey; disabled");
        return disabled;
    }
    parsed
}

/// Splits `opencoder.command` into argv tokens (defaults to `["opencoder"]`).
pub fn parse_command_argv(spec: &str) -> Vec<String> {
    let argv: Vec<String> = spec.split_whitespace().map(String::from).collect();
    if argv.is_empty() {
        vec!["opencoder".to_string()]
    } else {
        argv
    }
}

/// Resolves `opencoder.workdir`: empty defaults to the dedicated UI-control
/// workspace bound to OpenCoder Env `ior-desktop-ui`; leading `~/` expands.
pub fn resolve_workdir(spec: &str) -> PathBuf {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return oc_env::default_ui_workspace_dir();
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if trimmed == "~" {
        return home.unwrap_or_else(|| PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(h) = home {
            return h.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn make_hotkey_label(hk: Hotkey) -> CString {
    let label = if hk.keysym == 0 {
        String::new()
    } else {
        hotkey::hotkey_name(hk)
    };
    CString::new(label).expect("hotkey label has no NUL")
}

/// Validates that OpenCoder CLI voice mode can launch with `oc` and `voice`.
pub fn preflight_check(
    oc: &OpencoderSettings,
    voice: &crate::voice::VoiceSettings,
) -> Result<(), String> {
    if !oc.enabled {
        return Err("opencoder voice mode disabled (opencoder.enabled = false)".to_string());
    }
    if voice.asr.is_empty() {
        return Err("no ASR engine available (configure [asr] or install SenseVoice)".to_string());
    }
    let cmd_bin = oc
        .command_argv
        .first()
        .map(String::as_str)
        .unwrap_or("opencoder");
    if ::voice::capture::find_in_path(cmd_bin).is_none() {
        return Err(format!("opencoder CLI '{cmd_bin}' not found on PATH"));
    }
    Ok(())
}
