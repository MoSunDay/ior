//! Multi-engine TTS policy resolver & fallback chain executor.
//!
//! Pure data enums + free functions mirroring [`crate::engine`]. Freezes the
//! TTS engine chain once from `[tts]` settings (`auto` prefers configured
//! remote `/v1/audio/speech`, then cascades cleanly to local `sherpa-onnx` ->
//! `piper` -> `espeak-ng` / macOS `say` / custom command).

use crate::capture;
use crate::tts_local::{self, LocalTtsBackend};
use crate::tts_remote::{self, RemoteTtsSettings, TtsAudio};

/// Policy mirroring `ior_config::TtsEngineMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TtsPolicy {
    #[default]
    Auto,
    Remote,
    Sherpa,
    Piper,
    Espeak,
    Say,
    Custom,
}

/// Inputs to [`resolve_tts_chain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtsEngineOptions {
    pub enabled: bool,
    pub policy: TtsPolicy,
    pub fallback: bool,
    pub remote: RemoteTtsSettings,
    pub local_command: String,
    pub sherpa_model_dir: String,
    pub piper_model: String,
}

/// One frozen TTS backend in the fallback chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsEngineConfig {
    Remote(RemoteTtsSettings),
    Local(LocalTtsBackend),
}

impl TtsEngineConfig {
    pub fn label(&self) -> &'static str {
        match self {
            TtsEngineConfig::Remote(_) => "remote-tts",
            TtsEngineConfig::Local(b) => b.label(),
        }
    }
}

/// Result of synthesizing one spoken sentence through the chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtsResult {
    pub audio: TtsAudio,
    pub engine: &'static str,
    pub journal: Vec<String>,
}

/// Freezes `[tts]` policy + host CLI probes into an ordered engine chain.
pub fn resolve_tts_chain(opts: &TtsEngineOptions) -> Vec<TtsEngineConfig> {
    if !opts.enabled {
        return Vec::new();
    }
    let has_remote = !opts.remote.endpoint.trim().is_empty();
    let local_chain = probe_local_fallbacks(opts);
    match opts.policy {
        TtsPolicy::Remote => {
            let mut out = Vec::new();
            if has_remote {
                out.push(TtsEngineConfig::Remote(opts.remote.clone()));
            }
            if opts.fallback {
                out.extend(local_chain);
            }
            out
        }
        TtsPolicy::Sherpa => pick_preferred(
            tts_local::probe_sherpa(
                &opts.local_command,
                &opts.sherpa_model_dir,
                opts.remote.timeout_ms,
            ),
            opts,
            local_chain,
        ),
        TtsPolicy::Piper => pick_preferred(
            tts_local::probe_piper(
                &opts.local_command,
                &opts.piper_model,
                opts.remote.sample_rate,
                opts.remote.timeout_ms,
            ),
            opts,
            local_chain,
        ),
        TtsPolicy::Espeak => pick_preferred(probe_espeak(opts), opts, local_chain),
        TtsPolicy::Say => pick_preferred(probe_say(opts), opts, local_chain),
        TtsPolicy::Custom => pick_preferred(parse_custom(opts), opts, local_chain),
        TtsPolicy::Auto => {
            let mut out = Vec::new();
            if has_remote {
                out.push(TtsEngineConfig::Remote(opts.remote.clone()));
            }
            if opts.local_command.trim() != "auto" && !opts.local_command.trim().is_empty() {
                if let Some(custom) = parse_custom(opts) {
                    out.push(TtsEngineConfig::Local(custom));
                }
            }
            out.extend(local_chain);
            if !opts.fallback && out.len() > 1 {
                out.truncate(1);
            }
            out
        }
    }
}

/// Walks `chain` in order until one engine synthesizes audio or cancellation
/// fires. Returns an aggregated error if every engine fails.
pub fn synthesize_best_with_cancel(
    chain: &[TtsEngineConfig],
    text: &str,
    should_stop: &dyn Fn() -> bool,
) -> Result<TtsResult, String> {
    if should_stop() {
        return Err("cancelled".to_string());
    }
    if chain.is_empty() {
        return Err("no TTS engine available".to_string());
    }
    let mut journal = Vec::new();
    let mut last_err = String::new();
    for engine in chain {
        if should_stop() {
            return Err("cancelled".to_string());
        }
        let outcome = match engine {
            TtsEngineConfig::Remote(cfg) => {
                tts_remote::synthesize_remote_with_cancel(cfg, text, should_stop)
            }
            TtsEngineConfig::Local(backend) => {
                tts_local::synthesize_local_with_cancel(backend, text, should_stop)
            }
        };
        match outcome {
            Ok(audio) => {
                return Ok(TtsResult {
                    audio,
                    engine: engine.label(),
                    journal,
                });
            }
            Err(err) if err == "cancelled" => return Err("cancelled".to_string()),
            Err(err) => {
                journal.push(format!("{} failed: {err}", engine.label()));
                last_err = err;
            }
        }
    }
    Err(if journal.is_empty() {
        last_err
    } else {
        journal.join("; ")
    })
}

fn pick_preferred(
    preferred: Option<LocalTtsBackend>,
    opts: &TtsEngineOptions,
    fallbacks: Vec<TtsEngineConfig>,
) -> Vec<TtsEngineConfig> {
    let mut out = Vec::new();
    if let Some(p) = preferred {
        out.push(TtsEngineConfig::Local(p));
    }
    if opts.fallback {
        for item in fallbacks {
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
}

fn probe_local_fallbacks(opts: &TtsEngineOptions) -> Vec<TtsEngineConfig> {
    let mut out = Vec::new();
    if let Some(s) = tts_local::probe_sherpa("auto", &opts.sherpa_model_dir, opts.remote.timeout_ms)
    {
        out.push(TtsEngineConfig::Local(s));
    }
    if let Some(p) = tts_local::probe_piper(
        "auto",
        &opts.piper_model,
        opts.remote.sample_rate,
        opts.remote.timeout_ms,
    ) {
        out.push(TtsEngineConfig::Local(p));
    }
    #[cfg(target_os = "macos")]
    if let Some(say) = probe_say(opts) {
        out.push(TtsEngineConfig::Local(say));
    }
    if let Some(espeak) = probe_espeak(opts) {
        out.push(TtsEngineConfig::Local(espeak));
    }
    out
}

fn probe_espeak(opts: &TtsEngineOptions) -> Option<LocalTtsBackend> {
    let bin = if opts.local_command.trim() == "auto" {
        "espeak-ng"
    } else {
        opts.local_command.trim()
    };
    let found = if capture::find_in_path(bin).is_some() {
        bin
    } else if bin == "espeak-ng" && capture::find_in_path("espeak").is_some() {
        "espeak"
    } else {
        return None;
    };
    Some(LocalTtsBackend::Espeak {
        command: found.to_string(),
        voice: opts.remote.voice.clone(),
        speed_percent: opts.remote.speed_percent,
        timeout_ms: opts.remote.timeout_ms,
    })
}

fn probe_say(opts: &TtsEngineOptions) -> Option<LocalTtsBackend> {
    #[cfg(target_os = "macos")]
    {
        let bin = if opts.local_command.trim() == "auto" {
            "say"
        } else {
            opts.local_command.trim()
        };
        capture::find_in_path(bin)?;
        Some(LocalTtsBackend::Say {
            command: bin.to_string(),
            voice: opts.remote.voice.clone(),
            speed_percent: opts.remote.speed_percent,
            timeout_ms: opts.remote.timeout_ms,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = opts;
        None
    }
}

fn parse_custom(opts: &TtsEngineOptions) -> Option<LocalTtsBackend> {
    let argv: Vec<String> = opts
        .local_command
        .split_whitespace()
        .map(String::from)
        .collect();
    if argv.is_empty() || argv[0] == "auto" {
        return None;
    }
    Some(LocalTtsBackend::Custom {
        argv,
        sample_rate: opts.remote.sample_rate,
        timeout_ms: opts.remote.timeout_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tts_remote::TtsWireFormat;

    fn sample_opts() -> TtsEngineOptions {
        TtsEngineOptions {
            enabled: true,
            policy: TtsPolicy::Auto,
            fallback: true,
            remote: RemoteTtsSettings {
                endpoint: String::new(),
                model: "tts-1".to_string(),
                voice: "zh".to_string(),
                api_key: net::auth::Secret::default(),
                api_key_env: String::new(),
                format: TtsWireFormat::Wav,
                speed_percent: 100,
                sample_rate: 16_000,
                timeout_ms: 5_000,
            },
            local_command: "auto".to_string(),
            sherpa_model_dir: "auto".to_string(),
            piper_model: "auto".to_string(),
        }
    }

    #[test]
    fn cascades_from_failing_remote_to_custom_local_pcm_backend() {
        let mut opts = sample_opts();
        opts.remote.endpoint = "http://127.0.0.1:1/v1/audio/speech".to_string();
        let chain = vec![
            TtsEngineConfig::Remote(opts.remote.clone()),
            TtsEngineConfig::Local(LocalTtsBackend::Custom {
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    "cat >/dev/null; printf '\\001\\002\\003\\004'".into(),
                ],
                sample_rate: 16_000,
                timeout_ms: 3_000,
            }),
        ];
        let res = synthesize_best_with_cancel(&chain, "测试回退", &|| false).expect("fallback");
        assert_eq!(res.engine, "custom-tts");
        assert_eq!(res.audio.sample_rate, 16_000);
        assert_eq!(res.audio.pcm_s16le, vec![1, 2, 3, 4]);
        assert_eq!(res.journal.len(), 1);
        assert!(res.journal[0].contains("remote-tts failed"));
    }

    #[test]
    fn local_cancel_kills_slow_custom_backend_promptly() {
        let chain = vec![TtsEngineConfig::Local(LocalTtsBackend::Custom {
            argv: vec!["sh".into(), "-c".into(), "sleep 30".into()],
            sample_rate: 16_000,
            timeout_ms: 10_000,
        })];
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_bg = std::sync::Arc::clone(&stop);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            stop_bg.store(true, std::sync::atomic::Ordering::Release);
        });
        let t0 = std::time::Instant::now();
        let err = synthesize_best_with_cancel(&chain, "hi", &|| {
            stop.load(std::sync::atomic::Ordering::Acquire)
        })
        .unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn real_espeak_ng_synthesizes_non_empty_chinese_pcm_when_installed() {
        if capture::find_in_path("espeak-ng").is_none() {
            return;
        }
        let mut opts = sample_opts();
        opts.policy = TtsPolicy::Espeak;
        opts.fallback = false;
        let chain = resolve_tts_chain(&opts);
        assert_eq!(chain.len(), 1);
        let res =
            synthesize_best_with_cancel(&chain, "你好，语音全双工测试。", &|| false)
                .expect("espeak-ng synth");
        assert_eq!(res.engine, "espeak-ng");
        assert!(res.audio.sample_rate >= 8_000);
        assert!(res.audio.pcm_s16le.len() > 2_000);
    }
}
