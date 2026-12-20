//! Linux PipeWire WebRTC acoustic echo cancellation (`module-echo-cancel`)
//! scoped session manager with clean fallback to pure-Rust software NLMS AEC.
//!
//! Zero external Rust dependencies, zero `unsafe`. On Linux hosts running
//! PipeWire with `libpipewire-module-echo-cancel.so` and
//! `libspa-aec-webrtc.so`, [`start_aec_session`] provisions an isolated
//! `ior_aec_src_<pid>_<seq>` + `ior_aec_sink_<pid>_<seq>` node pair via
//! `pactl load-module module-echo-cancel aec_method=webrtc ...` and guarantees
//! `pactl unload-module <id>` on [`Drop`] so no virtual audio nodes ever leak.

#[cfg(target_os = "linux")]
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::capture;

/// Desired AEC backend mode mirroring `ior_config::AecMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AecPreference {
    #[default]
    Auto,
    Pipewire,
    Software,
    Off,
}

/// Read-only diagnostic probe of host PipeWire WebRTC AEC support.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipewireAecProbe {
    pub has_pactl: bool,
    pub has_echo_cancel_module: bool,
    pub has_webrtc_spa: bool,
    pub pipewire_running: bool,
}

impl PipewireAecProbe {
    pub fn ready(&self) -> bool {
        self.has_pactl && self.pipewire_running && self.has_echo_cancel_module
    }
}

/// Active AEC audio-routing session; unloads its PipeWire module on `Drop`.
#[derive(Debug)]
pub struct AecAudioSession {
    pub mode_label: String,
    pub capture_target: Option<String>,
    pub playback_target: Option<String>,
    pub hardware_aec: bool,
    module_id: Option<String>,
    unload_cmd: Option<String>,
}

impl AecAudioSession {
    /// Software-only or disabled session with no OS audio graph resources.
    pub fn software_only(enabled: bool) -> Self {
        AecAudioSession {
            mode_label: if enabled {
                "software-nlms".to_string()
            } else {
                "off".to_string()
            },
            capture_target: None,
            playback_target: None,
            hardware_aec: false,
            module_id: None,
            unload_cmd: None,
        }
    }
}

impl Drop for AecAudioSession {
    fn drop(&mut self) {
        if let (Some(cmd), Some(id)) = (self.unload_cmd.take(), self.module_id.take()) {
            let _ = Command::new(cmd)
                .args(["unload-module", &id])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// Read-only probe of PipeWire WebRTC AEC readiness on this host.
pub fn probe_pipewire_aec() -> PipewireAecProbe {
    #[cfg(target_os = "linux")]
    {
        let has_pactl = capture::find_in_path("pactl").is_some();
        let has_echo_cancel_module = exists_any(&[
            "/usr/lib/x86_64-linux-gnu/pipewire-0.3/libpipewire-module-echo-cancel.so",
            "/usr/lib/aarch64-linux-gnu/pipewire-0.3/libpipewire-module-echo-cancel.so",
            "/usr/lib64/pipewire-0.3/libpipewire-module-echo-cancel.so",
            "/usr/lib/pipewire-0.3/libpipewire-module-echo-cancel.so",
        ]);
        let has_webrtc_spa = exists_any(&[
            "/usr/lib/x86_64-linux-gnu/spa-0.2/aec/libspa-aec-webrtc.so",
            "/usr/lib/aarch64-linux-gnu/spa-0.2/aec/libspa-aec-webrtc.so",
            "/usr/lib64/spa-0.2/aec/libspa-aec-webrtc.so",
            "/usr/lib/spa-0.2/aec/libspa-aec-webrtc.so",
        ]);
        let pipewire_running = has_pactl && is_pipewire_server_active("pactl");
        PipewireAecProbe {
            has_pactl,
            has_echo_cancel_module,
            has_webrtc_spa,
            pipewire_running,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        PipewireAecProbe {
            has_pactl: false,
            has_echo_cancel_module: false,
            has_webrtc_spa: false,
            pipewire_running: false,
        }
    }
}

/// Starts an AEC routing session for `pref` and `sample_rate`. Never fails:
/// degrades cleanly to `"software-nlms"` when PipeWire AEC is unavailable.
pub fn start_aec_session(pref: AecPreference, sample_rate: u32) -> AecAudioSession {
    match pref {
        AecPreference::Off => AecAudioSession::software_only(false),
        AecPreference::Software => AecAudioSession::software_only(true),
        AecPreference::Auto | AecPreference::Pipewire => {
            start_pipewire_with_runner("pactl", sample_rate, run_pactl)
        }
    }
}

/// Formats `pactl load-module` argv for one scoped WebRTC AEC node pair.
pub fn build_load_module_args(source_name: &str, sink_name: &str, sample_rate: u32) -> Vec<String> {
    vec![
        "load-module".to_string(),
        "module-echo-cancel".to_string(),
        "aec_method=webrtc".to_string(),
        format!("source_name={source_name}"),
        format!("sink_name={sink_name}"),
        format!("rate={}", sample_rate.max(8_000)),
        "channels=1".to_string(),
    ]
}

fn start_pipewire_with_runner<F>(pactl_bin: &str, sample_rate: u32, runner: F) -> AecAudioSession
where
    F: Fn(&str, &[String]) -> Result<String, String>,
{
    if capture::find_in_path(pactl_bin).is_none() {
        return AecAudioSession::software_only(true);
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let src = format!("ior_aec_src_{pid}_{seq}");
    let sink = format!("ior_aec_sink_{pid}_{seq}");
    let args = build_load_module_args(&src, &sink, sample_rate);
    match runner(pactl_bin, &args) {
        Ok(out) => {
            let trimmed = out.trim();
            if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
                AecAudioSession {
                    mode_label: "pipewire-webrtc".to_string(),
                    capture_target: Some(src),
                    playback_target: Some(sink),
                    hardware_aec: true,
                    module_id: Some(trimmed.to_string()),
                    unload_cmd: Some(pactl_bin.to_string()),
                }
            } else {
                AecAudioSession::software_only(true)
            }
        }
        Err(_) => AecAudioSession::software_only(true),
    }
}

fn run_pactl(bin: &str, args: &[String]) -> Result<String, String> {
    let out = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("pactl spawn: {err}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(target_os = "linux")]
fn is_pipewire_server_active(pactl_bin: &str) -> bool {
    Command::new(pactl_bin)
        .arg("info")
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_ascii_lowercase()
                .contains("pipewire")
        })
}

#[cfg(target_os = "linux")]
fn exists_any(paths: &[&str]) -> bool {
    paths.iter().any(|p| Path::new(p).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_load_module_args_and_handles_software_and_off_modes() {
        let args = build_load_module_args("ior_src", "ior_sink", 16_000);
        assert_eq!(args[0], "load-module");
        assert_eq!(args[1], "module-echo-cancel");
        assert!(args.iter().any(|a| a == "aec_method=webrtc"));
        assert!(args.iter().any(|a| a == "source_name=ior_src"));
        assert!(args.iter().any(|a| a == "sink_name=ior_sink"));
        assert!(args.iter().any(|a| a == "rate=16000"));

        let off = start_aec_session(AecPreference::Off, 16_000);
        assert_eq!(off.mode_label, "off");
        assert!(!off.hardware_aec);

        let sw = start_aec_session(AecPreference::Software, 16_000);
        assert_eq!(sw.mode_label, "software-nlms");
        assert!(!sw.hardware_aec);
    }

    #[test]
    fn mock_runner_builds_pipewire_session_and_falls_back_on_error() {
        // Use `/bin/true` as a harmless executable name so Drop's unload is a no-op.
        let mut session =
            start_pipewire_with_runner("true", 16_000, |_, _| Ok("536870913\n".to_string()));
        assert_eq!(session.mode_label, "pipewire-webrtc");
        assert!(session.hardware_aec);
        assert!(session
            .capture_target
            .as_deref()
            .unwrap()
            .starts_with("ior_aec_src_"));
        assert!(session
            .playback_target
            .as_deref()
            .unwrap()
            .starts_with("ior_aec_sink_"));
        session.unload_cmd = None; // skip calling `true unload-module`

        let degraded =
            start_pipewire_with_runner(
                "true",
                16_000,
                |_, _| Err("module unavailable".to_string()),
            );
        assert_eq!(degraded.mode_label, "software-nlms");
        assert!(!degraded.hardware_aec);
        assert!(degraded.capture_target.is_none());
    }
}
