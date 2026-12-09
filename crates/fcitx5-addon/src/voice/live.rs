//! Live preview while the recording runs. The ASR services are
//! batch-only, so this is client-synthesized streaming: every
//! `live_interval_ms` the accumulated audio is re-transcribed on a
//! trailing window and the shared transcript refreshed; while polish is
//! armed (`voice.polish_hotkey`), the LLM is asked for the current best
//! answer. The second press still runs the authoritative full-audio
//! chain.

use super::settings::VoiceSettings;
use super::worker::{self, VoiceEvent, WorkerSignals};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use voice::asr::{self, AsrSettings};
use voice::capture;
use voice::engine::EngineConfig;

/// whisper-small's deployment window (`--max-model-len 448`). Partials
/// never upload more than this; the final decode is not truncated.
const MAX_PARTIAL_MS: u64 = 30_000;

/// Consecutive live failures before live preview gives up for the rest
/// of the recording (the final full-audio transcription is unaffected).
const PARTIAL_FAIL_LIMIT: u32 = 2;

/// State shared between the capture thread and the live rounds.
#[derive(Default)]
struct LiveShared {
    transcript: Mutex<String>,
    answer: Mutex<String>,
    /// At most one live round may be in flight.
    busy: AtomicBool,
    fails: AtomicU32,
    degraded: AtomicBool,
}

/// Handles of the live-round threads. Dropping joins every one: a live
/// round blocked in HTTP must not outlive the worker (or the library).
struct LiveThreads(Mutex<Vec<JoinHandle<()>>>);

impl LiveThreads {
    fn new() -> Self {
        LiveThreads(Mutex::new(Vec::new()))
    }

    fn push(&self, handle: JoinHandle<()>) {
        let mut guard = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let mut idx = 0;
        while idx < guard.len() {
            if guard[idx].is_finished() {
                let _ = guard.swap_remove(idx).join();
            } else {
                idx += 1;
            }
        }
        guard.push(handle);
    }

    fn join_all(&self) {
        for handle in self
            .0
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .drain(..)
        {
            let _ = handle.join();
        }
    }
}

impl Drop for LiveThreads {
    fn drop(&mut self) {
        self.join_all();
    }
}

/// Everything a live round needs from the capture thread: the
/// partial-window engine, the preview state, the worker signals, the
/// registry that joins the rounds before the worker returns, the system
/// prompt and the event sender.
struct LiveRounds {
    remote: Arc<AsrSettings>,
    shared: Arc<LiveShared>,
    signals: Arc<WorkerSignals>,
    threads: LiveThreads,
    system: String,
    tx: Sender<VoiceEvent>,
}

/// Live worker body. Returns the final committed text; `tx` receives
/// `Answer` events while capture continues.
pub(crate) fn run(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
) -> Result<String, String> {
    let mut recorder = worker::start_recorder(settings, signals)?;
    let Some(mut remote) = partial_engine(settings) else {
        eprintln!(
            "ior: voice live unavailable (need a remote ASR engine); \\
             final transcription unchanged"
        );
        let stream = capture::read_all(
            &mut recorder,
            worker::max_capture_bytes(settings),
            Some(&|| signals.stopped()),
        )
        .map_err(|err| format!("capture read: {err}"))?;
        drop(recorder);
        signals.stop_recording();
        return worker::transcribe_stream(settings, &stream, signals, "", system, Some(tx));
    };
    remote.timeout_ms = partial_timeout_ms(remote.timeout_ms, settings.live_interval_ms);
    let rounds = LiveRounds {
        remote: Arc::new(remote),
        shared: Arc::new(LiveShared::default()),
        signals: Arc::clone(signals),
        threads: LiveThreads::new(),
        system: system.to_string(),
        tx: tx.clone(),
    };
    let stream = capture::read_live(
        &mut recorder,
        worker::max_capture_bytes(settings),
        interval_bytes(settings),
        Some(&|| signals.stopped()),
        |stream| {
            let shared = &rounds.shared;
            if signals.stopped()
                || shared.degraded.load(Ordering::Relaxed)
                || shared.busy.swap(true, Ordering::Relaxed)
            {
                return;
            }
            let spawn = match stream_to_wav(stream, settings.sample_rate) {
                Some(wav) => spawn_live_round(&rounds, settings, wav),
                None => {
                    shared.busy.store(false, Ordering::Relaxed);
                    Ok(())
                }
            };
            if let Err(err) = spawn {
                shared.busy.store(false, Ordering::Relaxed);
                eprintln!("ior: voice live spawn failed: {err}");
            }
        },
    )
    .map_err(|err| format!("capture read: {err}"))?;
    drop(recorder); // kill + reap even on error paths

    // Capture ended (second press, max_duration_ms, or recorder EOF):
    // interrupt any in-flight live round before starting the final decode.
    signals.stop_recording();
    // Never feed a live partial hypothesis back as the final ASR prompt:
    // Qwen3-ASR treats `prompt` as already-decoded prefix text, so a
    // mid-word-cut partial triggers prompt-echo repetition loops even
    // inside the 30 s window.
    let result = worker::transcribe_stream(settings, &stream, signals, "", system, Some(tx));
    // Join the live rounds before the worker returns: they are the only
    // threads this module spawns, and none may survive the library.
    rounds.threads.join_all();
    result
}

/// One background live round: trailing-window ASR -> shared transcript
/// refresh -> optional LLM answer -> `Answer` event. The `busy` gate is
/// released on every path, so a panic inside the thread would only cost
/// the gate (the session still finalizes normally).
fn spawn_live_round(
    rounds: &LiveRounds,
    settings: &VoiceSettings,
    wav: Vec<u8>,
) -> std::io::Result<()> {
    let remote = Arc::clone(&rounds.remote);
    let shared = Arc::clone(&rounds.shared);
    let signals = Arc::clone(&rounds.signals);
    let tx = rounds.tx.clone();
    let system = rounds.system.clone();
    let llm = settings.llm.clone();
    let interval_ms = settings.live_interval_ms;
    let handle = std::thread::Builder::new()
        .name("ior-voice-live".to_string())
        .spawn(move || {
            let LiveShared {
                transcript,
                answer,
                busy,
                fails,
                degraded,
            } = &*shared;
            // Live snapshots re-transcribe overlapping audio from t=0 (or a
            // sliding 30 s window); feeding the previous partial back as
            // `prompt` causes Qwen3-ASR echo-duplication loops whenever a
            // chunk cuts mid-word. Always decode each snapshot cleanly.
            let mut asr_ok = true;
            let heard = match asr::transcribe_with_prompt_and_cancel(&remote, &wav, "", &|| {
                signals.stopped()
            }) {
                Ok(text) => {
                    let text = worker::simplify_transcript(&text);
                    *transcript.lock().unwrap_or_else(|e| e.into_inner()) = text.clone();
                    fails.store(0, Ordering::Relaxed);
                    text
                }
                Err(err) => {
                    if signals.stopped() {
                        busy.store(false, Ordering::Relaxed);
                        return;
                    }
                    asr_ok = false;
                    // Two consecutive failures = the live endpoint is
                    // down: say so once, stop hammering it, and keep the
                    // last transcript for the final decode.
                    let count = fails.fetch_add(1, Ordering::Relaxed) + 1;
                    if count >= PARTIAL_FAIL_LIMIT && !degraded.swap(true, Ordering::Relaxed) {
                        eprintln!(
                            "ior: voice live partials failing ({err}); \
                             degrading to plain recording for this session"
                        );
                    }
                    transcript.lock().unwrap_or_else(|e| e.into_inner()).clone()
                }
            };
            if signals.stopped() {
                busy.store(false, Ordering::Relaxed);
                return;
            }
            // One stateless polish request per live round (system prompt
            // + current transcript, no history) — only while recording and
            // armed, and only when this round's ASR succeeded.
            if asr_ok && !signals.stopped() && signals.polish() && !heard.is_empty() {
                if let Some(client) = &llm {
                    let session =
                        llm::session::with_transcript(&llm::session::new(&system), &heard);
                    let transcript = heard.clone();
                    let tx = tx.clone();
                    let mut partial = String::new();
                    let result = client.complete_stream(
                        &session,
                        client.live_timeout_ms(interval_ms),
                        |delta| {
                            partial.push_str(delta);
                            let _ = tx.send(VoiceEvent::Answer {
                                transcript: transcript.clone(),
                                answer: partial.clone(),
                            });
                        },
                        || signals.stopped() || !signals.polish(),
                    );
                    match result {
                        Ok(next) if !signals.stopped() && signals.polish() => {
                            *answer.lock().unwrap_or_else(|e| e.into_inner()) = next;
                        }
                        Ok(_) => {}
                        Err(err) if !signals.stopped() && signals.polish() => eprintln!(
                            "ior: voice live llm failed ({err}); keeping the previous answer"
                        ),
                        Err(_) => {}
                    }
                }
            }
            if !signals.stopped() {
                let mut shown = answer.lock().unwrap_or_else(|e| e.into_inner());
                if !signals.polish() {
                    shown.clear(); // disarmed: the raw transcript is the preview
                }
                let _ = tx.send(VoiceEvent::Answer {
                    transcript: heard,
                    answer: shown.clone(),
                });
            }
            busy.store(false, Ordering::Relaxed);
        })?;
    rounds.threads.push(handle);
    Ok(())
}

/// The first remote engine on the chain, or `None` when the chain is
/// local-only (SenseVoice reloads its model per call, so it is never
/// used for partials).
fn partial_engine(settings: &VoiceSettings) -> Option<AsrSettings> {
    settings.asr.iter().find_map(|engine| match engine {
        EngineConfig::Remote(remote) => Some(remote.clone()),
        EngineConfig::SenseVoice(_) => None,
    })
}

/// Live ASR budget: at least three intervals (and 2s), never more than
/// the endpoint's own timeout.
fn partial_timeout_ms(endpoint_ms: u64, interval_ms: u32) -> u64 {
    let budget = u64::from(interval_ms).saturating_mul(3).max(2_000);
    endpoint_ms.min(budget)
}

fn interval_bytes(settings: &VoiceSettings) -> usize {
    let bytes_per_sec = u64::from(settings.sample_rate).saturating_mul(2);
    let bytes = bytes_per_sec.saturating_mul(u64::from(settings.live_interval_ms)) / 1_000;
    usize::try_from(bytes.max(1)).unwrap_or(usize::MAX)
}

/// Captured stream (PCM or WAV) -> trailing-window WAV for the ASR call.
fn stream_to_wav(stream: &[u8], sample_rate: u32) -> Option<Vec<u8>> {
    let pcm = capture::strip_wav_header(stream).ok()?;
    Some(capture::wav_bytes(
        trailing_pcm(pcm, sample_rate),
        sample_rate,
    ))
}

/// Latest `MAX_PARTIAL_MS` of PCM, aligned to the fixed 2-byte samples
/// at both ends: a stream cut mid-sample (odd length) would otherwise
/// shift every 16-bit sample by one byte.
fn trailing_pcm(pcm: &[u8], sample_rate: u32) -> &[u8] {
    let bytes_per_sec = u64::from(sample_rate).saturating_mul(2);
    let window = bytes_per_sec.saturating_mul(MAX_PARTIAL_MS) / 1_000;
    let window = usize::try_from(window).unwrap_or(usize::MAX) & !1;
    let end = pcm.len() & !1;
    &pcm[end.saturating_sub(window)..end]
}

#[cfg(test)]
#[path = "live_session_tests.rs"]
mod session_tests;
#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
