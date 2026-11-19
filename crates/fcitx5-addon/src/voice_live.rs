//! Live (real-time-looking) voice mode. The configured ASR services are
//! batch-only, so this is client-synthesized streaming: while capture
//! continues, the accumulated audio is re-transcribed on a trailing
//! window and each answer is sent as a provisional `Partial`. The stop
//! path still runs the authoritative full-audio engine chain.

use crate::voice_state::{VoiceSettings, WorkerSignals};
use crate::voice_worker::{self, VoiceEvent};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use voice::asr;
use voice::capture;
use voice::engine::EngineConfig;

/// whisper-small's deployment window (`--max-model-len 448`). Partials
/// never upload more than this; the final decode is not truncated.
const MAX_PARTIAL_MS: u64 = 30_000;

/// Consecutive partial failures before live preview gives up for the
/// rest of the utterance (one journal line + one panel notice; the final
/// full-audio transcription is unaffected).
const PARTIAL_FAIL_LIMIT: u32 = 2;

/// Panel notice replacing the stale partial once live degrades. Prefix
/// matches the other `[voice]` hints so the shell renders it as-is.
pub(crate) const LIVE_DEGRADED_NOTICE: &str = "[voice] live preview offline - plain recording mode";

/// Live worker body. Partial helpers are skipped while one is in flight:
/// node02 runs transcription with `--max-num-seqs 1`, and a queued burst
/// would only add latency.
pub(crate) fn run(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    context: &str,
    tx: &Sender<VoiceEvent>,
) -> Result<String, String> {
    let mut recorder = voice_worker::start_recorder(settings, signals)?;
    let stream = match partial_engine(settings) {
        None => {
            eprintln!(
                "ior: voice live partials unavailable (need a remote ASR engine); \\
                 final transcription unchanged"
            );
            capture::read_all(
                &mut recorder,
                voice_worker::max_capture_bytes(settings),
                Some(&|| signals.stopped()),
            )
            .map_err(|err| format!("capture read: {err}"))?
        }
        Some(mut remote) => {
            remote.timeout_ms = partial_timeout_ms(remote.timeout_ms, settings.live_interval_ms);
            let busy = Arc::new(AtomicBool::new(false));
            let fails = Arc::new(AtomicU32::new(0));
            let degraded = Arc::new(AtomicBool::new(false));
            let interval_bytes = interval_bytes(settings);
            let sample_rate = settings.sample_rate;
            let prompt = Arc::new(context.to_string());
            capture::read_live(
                &mut recorder,
                voice_worker::max_capture_bytes(settings),
                interval_bytes,
                Some(&|| signals.stopped()),
                |stream| {
                    if signals.cancelled()
                        || degraded.load(Ordering::Relaxed)
                        || busy.swap(true, Ordering::Relaxed)
                    {
                        return;
                    }
                    let pcm = capture::strip_wav_header(stream)
                        .ok()
                        .map(|pcm| trailing_pcm(pcm, sample_rate))
                        .map(|pcm| capture::wav_bytes(pcm, sample_rate));
                    let wav = match pcm {
                        Some(wav) => wav,
                        None => {
                            busy.store(false, Ordering::Relaxed);
                            return;
                        }
                    };
                    let remote = remote.clone();
                    let prompt = Arc::clone(&prompt);
                    let tx = tx.clone();
                    let idle = Arc::clone(&busy);
                    let fails = Arc::clone(&fails);
                    let degraded = Arc::clone(&degraded);
                    let spawn = std::thread::Builder::new()
                        .name("ior-voice-live".to_string())
                        .spawn(move || {
                            let transcript = asr::transcribe_with_prompt(&remote, &wav, &prompt)
                                .map(|text| voice_worker::simplify_transcript(&text));
                            idle.store(false, Ordering::Relaxed);
                            match transcript {
                                Ok(text) => {
                                    fails.store(0, Ordering::Relaxed);
                                    let _ = tx.send(VoiceEvent::Partial(text));
                                }
                                Err(err) => {
                                    // Two consecutive failures = the live
                                    // endpoint is down: say so once (journal
                                    // + panel), stop hammering it, keep
                                    // recording for the final decode.
                                    let count = fails.fetch_add(1, Ordering::Relaxed) + 1;
                                    if count >= PARTIAL_FAIL_LIMIT
                                        && !degraded.swap(true, Ordering::Relaxed)
                                    {
                                        eprintln!(
                                            "ior: voice live partials failing ({err}); \
                                             degrading to plain recording for this utterance"
                                        );
                                        let _ = tx.send(VoiceEvent::Partial(
                                            LIVE_DEGRADED_NOTICE.to_string(),
                                        ));
                                    }
                                }
                            }
                        });
                    if let Err(err) = spawn {
                        busy.store(false, Ordering::Relaxed);
                        eprintln!("ior: voice live partial spawn failed: {err}");
                    }
                },
            )
            .map_err(|err| format!("capture read: {err}"))?
        }
    };
    drop(recorder); // kill + reap even on error paths
    voice_worker::transcribe_stream(settings, &stream, signals, context)
}

/// Live partials use the remote engine only: the local SenseVoice CLI
/// reloads its model on every invocation and cannot keep up with a
/// partial cadence.
fn partial_engine(settings: &VoiceSettings) -> Option<asr::AsrSettings> {
    settings.asr.iter().find_map(|engine| match engine {
        EngineConfig::Remote(remote) => Some(remote.clone()),
        EngineConfig::SenseVoice(_) => None,
    })
}

/// Bounds a partial's contention with the final request without a new
/// config knob: at least two intervals, at least two seconds, never more
/// than the endpoint's own timeout.
fn partial_timeout_ms(endpoint_ms: u64, interval_ms: u32) -> u64 {
    let budget = u64::from(interval_ms).saturating_mul(3).max(2_000);
    endpoint_ms.min(budget)
}

fn interval_bytes(settings: &VoiceSettings) -> usize {
    let bytes_per_sec = u64::from(settings.sample_rate).saturating_mul(2);
    let bytes = bytes_per_sec.saturating_mul(u64::from(settings.live_interval_ms)) / 1_000;
    usize::try_from(bytes.max(1)).unwrap_or(usize::MAX)
}

/// Latest `MAX_PARTIAL_MS` of PCM, aligned to the fixed 2-byte samples.
fn trailing_pcm(pcm: &[u8], sample_rate: u32) -> &[u8] {
    let bytes_per_sec = u64::from(sample_rate).saturating_mul(2);
    let window = bytes_per_sec.saturating_mul(MAX_PARTIAL_MS) / 1_000;
    let window = usize::try_from(window).unwrap_or(usize::MAX) & !1;
    if pcm.len() <= window {
        pcm
    } else {
        let start = pcm.len() - window;
        &pcm[start..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_timeouts_stay_within_the_endpoint_budget() {
        assert_eq!(partial_timeout_ms(30_000, 2_000), 6_000);
        assert_eq!(partial_timeout_ms(1_000, 2_000), 1_000);
        assert_eq!(partial_timeout_ms(30_000, 500), 2_000);
    }

    #[test]
    fn repeated_partial_failures_degrade_to_plain_recording() {
        use crate::voice_settings::settings_from_config;
        use ior_config::Config;
        use std::net::TcpListener;
        use std::sync::mpsc;

        // A live endpoint that accepts and drops every request.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..16 {
                if let Ok((sock, _)) = listener.accept() {
                    drop(sock); // instant EOF -> one partial failure each
                }
            }
        });

        // Trickle PCM so read_live snapshots at the partial cadence.
        let script =
            std::env::temp_dir().join(format!("ior-voice-live-fail-{}.sh", std::process::id()));
        std::fs::write(
            &script,
            "#!/bin/sh\nwhile :; do\n  dd if=/dev/zero bs=3200 count=1 2>/dev/null\n  sleep 0.05\ndone\n",
        )
        .expect("write script");

        let mut config = Config::default();
        config.voice.capture_command = format!("sh {}", script.display());
        config.voice.live = true;
        config.voice.live_interval_ms = 120;
        config.voice.max_duration_ms = 3_000;
        config.llm.asr.endpoint = format!("http://127.0.0.1:{port}/x");
        config.llm.asr.timeout_ms = 500;
        config.llm.asr.model = "stub-model".to_string(); // hermetic: no probe
        config.voice.asr.engine = ior_config::AsrEngineMode::Remote;
        let settings = settings_from_config(&config);

        let signals = Arc::new(crate::voice_state::WorkerSignals::new());
        let (tx, rx) = mpsc::channel();
        let stop_flag = Arc::clone(&signals);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(700));
            stop_flag.stop_recording();
        });
        let _final = run(&settings, &signals, "", &tx); // final decode also fails; irrelevant here

        let mut partials = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let crate::voice_worker::VoiceEvent::Partial(text) = event {
                partials.push(text);
            }
        }
        let notices = partials
            .iter()
            .filter(|text| text.as_str() == LIVE_DEGRADED_NOTICE)
            .count();
        assert_eq!(notices, 1, "exactly one degrade notice, got {partials:?}");
        let _ = std::fs::remove_file(&script);
    }

    #[test]
    fn trailing_pcm_caps_to_the_whisper_window_on_an_even_boundary() {
        let rate: u32 = 16_000;
        let window: usize = 30 * usize::try_from(rate).expect("rate fits usize") * 2;
        let pcm = vec![0u8; window + 3];
        assert_eq!(trailing_pcm(&pcm, rate).len(), window);
        assert_eq!(trailing_pcm(&pcm[..window], rate).len(), window);
    }
}
