//! Live preview while the recording runs (client-synthesized streaming
//! over either subprocess capture or host-pushed PCM streams).

use super::lexicon_snapshot::{self, PromptCache, VoiceLexiconSnapshot};
use super::settings::VoiceSettings;
use super::worker::{self, VoiceEvent, WorkerSignals};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use voice::asr::{self, AsrRequestOptions, AsrSettings};
use voice::capture;
use voice::engine::EngineConfig;
use voice::pcm_stream::PcmReader;

/// Trailing window cap for live partials; final decode is never truncated.
const MAX_PARTIAL_MS: u64 = 30_000;

/// Consecutive live failures before degrading to plain recording.
const PARTIAL_FAIL_LIMIT: u32 = 2;

#[derive(Default)]
struct LiveShared {
    transcript: Mutex<String>,
    answer: Mutex<String>,
    /// Transcript that produced `answer`: skip redundant LLM rounds when
    /// live ASR returns the exact same text while `answer` is already shown.
    polished_transcript: Mutex<String>,
    /// Cached rendered system prompt keyed by retrieved RAG term set.
    cached_prompt: Mutex<Option<PromptCache>>,
    busy: AtomicBool,
    fails: AtomicU32,
    degraded: AtomicBool,
}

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

struct LiveRounds {
    remote: Arc<AsrSettings>,
    lexicon: Option<Arc<VoiceLexiconSnapshot>>,
    lexicon_correction: bool,
    shared: Arc<LiveShared>,
    signals: Arc<WorkerSignals>,
    threads: LiveThreads,
    system: String,
    tx: Sender<VoiceEvent>,
}

/// Live worker body using subprocess capture (used by unit tests).
#[cfg(test)]
pub(crate) fn run(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
) -> Result<String, String> {
    run_with_reader(settings, signals, system, tx, None)
}

/// Live worker body supporting both subprocess and native host PCM capture.
pub(crate) fn run_with_reader(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
    reader: Option<PcmReader>,
) -> Result<String, String> {
    let mut source = worker::open_audio_source(settings, signals, reader)?;
    let Some(mut remote) = partial_engine(settings) else {
        eprintln!(
            "ior: voice live unavailable (need a remote ASR engine); \
             final transcription unchanged"
        );
        let stream = worker::read_all_source_metered(
            &mut source,
            worker::max_capture_bytes(settings),
            settings.sample_rate,
            signals,
            Some(&|| signals.stopped()),
        )?;
        drop(source);
        signals.stop_recording();
        return worker::transcribe_stream(settings, &stream, signals, "", system, Some(tx));
    };
    remote.timeout_ms = partial_timeout_ms(remote.timeout_ms, settings.live_interval_ms);
    let rounds = LiveRounds {
        remote: Arc::new(remote),
        lexicon: settings.lexicon.clone(),
        lexicon_correction: settings.lexicon_correction,
        shared: Arc::new(LiveShared::default()),
        signals: Arc::clone(signals),
        threads: LiveThreads::new(),
        system: system.to_string(),
        tx: tx.clone(),
    };
    let stream = worker::read_live_source_metered(
        &mut source,
        worker::max_capture_bytes(settings),
        interval_bytes(settings),
        settings.sample_rate,
        signals,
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
    )?;
    drop(source);

    signals.stop_recording();
    let result = worker::transcribe_stream(settings, &stream, signals, "", system, Some(tx));
    rounds.threads.join_all();
    result
}

fn spawn_live_round(
    rounds: &LiveRounds,
    settings: &VoiceSettings,
    wav: Vec<u8>,
) -> std::io::Result<()> {
    let remote = Arc::clone(&rounds.remote);
    let lexicon = rounds.lexicon.clone();
    let lexicon_correction = rounds.lexicon_correction;
    let shared = Arc::clone(&rounds.shared);
    let signals = Arc::clone(&rounds.signals);
    let tx = rounds.tx.clone();
    let system = rounds.system.clone();
    let llm = settings.llm.clone();
    let llm_max_entries = settings.llm_lexicon_max_entries;
    let llm_max_chars = settings.llm_lexicon_max_chars;
    let interval_ms = settings.live_interval_ms;
    let handle = std::thread::Builder::new()
        .name("ior-voice-live".to_string())
        .spawn(move || {
            let LiveShared {
                transcript,
                answer,
                polished_transcript,
                cached_prompt,
                busy,
                fails,
                degraded,
            } = &*shared;
            let mut asr_ok = true;
            let hotwords = lexicon
                .as_deref()
                .map_or(&[][..], |snap| snap.hotwords.as_slice());
            let req_opts = AsrRequestOptions {
                prompt: "",
                hotwords,
            };
            let heard =
                match asr::transcribe_with_options_and_cancel(&remote, &wav, &req_opts, &|| {
                    signals.stopped()
                }) {
                    Ok(text) => {
                        let text = lexicon_snapshot::postprocess_transcript_with(
                            lexicon_correction,
                            lexicon.as_deref(),
                            &text,
                            "live",
                        );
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
            if !signals.polish() {
                answer.lock().unwrap_or_else(|e| e.into_inner()).clear();
                polished_transcript
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
            }
            if asr_ok && !signals.stopped() && signals.polish() && !heard.is_empty() {
                let prev_answer = answer.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let prev_transcript = polished_transcript
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let unchanged = !prev_answer.is_empty() && prev_transcript == heard;
                if !unchanged {
                    if let Some(client) = &llm {
                        if !prev_answer.is_empty() {
                            let _ = tx.send(VoiceEvent::Answer {
                                transcript: heard.clone(),
                                answer: prev_answer.clone(),
                            });
                        }
                        let prev_base_chars = base_answer_chars(&prev_answer);
                        let effective_system = {
                            let mut guard = cached_prompt.lock().unwrap_or_else(|e| e.into_inner());
                            lexicon_snapshot::build_polish_system_prompt_cached(
                                &system,
                                lexicon.as_deref(),
                                &heard,
                                llm_max_entries,
                                llm_max_chars,
                                &mut guard,
                            )
                        };
                        let session = llm::session::with_transcript(
                            &llm::session::new(&effective_system),
                            &heard,
                        );
                        let transcript_for_stream = heard.clone();
                        let tx_for_stream = tx.clone();
                        let mut partial = String::new();
                        let result = client.complete_stream(
                            &session,
                            client.live_timeout_ms(interval_ms),
                            |delta| {
                                partial.push_str(delta);
                                if should_emit_live_delta(&partial, prev_base_chars) {
                                    let _ = tx_for_stream.send(VoiceEvent::Answer {
                                        transcript: transcript_for_stream.clone(),
                                        answer: partial.clone(),
                                    });
                                }
                            },
                            || signals.stopped() || !signals.polish(),
                        );
                        match result {
                            Ok(next) if !signals.stopped() && signals.polish() => {
                                *answer.lock().unwrap_or_else(|e| e.into_inner()) = next;
                                *polished_transcript
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner()) = heard.clone();
                            }
                            Ok(_) => {}
                            Err(err) if !signals.stopped() && signals.polish() => eprintln!(
                                "ior: voice live llm failed ({err}); keeping the previous answer"
                            ),
                            Err(_) => {}
                        }
                    }
                }
            }
            if !signals.stopped() {
                let mut shown = answer.lock().unwrap_or_else(|e| e.into_inner());
                if !signals.polish() {
                    shown.clear();
                    polished_transcript
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear();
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

/// Character count of the previously shown answer excluding trailing sentence
/// punctuation, so live continuations stream smoothly past what is visible.
fn base_answer_chars(prev: &str) -> usize {
    prev.trim_end_matches(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '。' | '！'
                    | '？'
                    | '…'
                    | '，'
                    | '、'
                    | '；'
                    | '：'
                    | '.'
                    | '!'
                    | '?'
                    | ','
                    | ';'
                    | ':'
            )
    })
    .chars()
    .count()
}

/// First round streams every non-blank token; later rounds hold back prefix
/// regeneration so the preview never collapses to 1 character every interval.
fn should_emit_live_delta(partial: &str, prev_base_chars: usize) -> bool {
    !partial.trim().is_empty() && partial.chars().count() > prev_base_chars
}

fn partial_engine(settings: &VoiceSettings) -> Option<AsrSettings> {
    settings.asr.iter().find_map(|engine| match engine {
        EngineConfig::Remote(remote) => Some(remote.clone()),
        EngineConfig::SenseVoice(_) => None,
    })
}

fn partial_timeout_ms(endpoint_ms: u64, interval_ms: u32) -> u64 {
    let budget = u64::from(interval_ms).saturating_mul(3).max(2_000);
    endpoint_ms.min(budget)
}

fn interval_bytes(settings: &VoiceSettings) -> usize {
    let bytes_per_sec = u64::from(settings.sample_rate).saturating_mul(2);
    let bytes = bytes_per_sec.saturating_mul(u64::from(settings.live_interval_ms)) / 1_000;
    usize::try_from(bytes.max(1)).unwrap_or(usize::MAX)
}

fn stream_to_wav(stream: &[u8], sample_rate: u32) -> Option<Vec<u8>> {
    let pcm = capture::strip_wav_header(stream).ok()?;
    Some(capture::wav_bytes(
        trailing_pcm(pcm, sample_rate),
        sample_rate,
    ))
}

fn trailing_pcm(pcm: &[u8], sample_rate: u32) -> &[u8] {
    let bytes_per_sec = u64::from(sample_rate).saturating_mul(2);
    let window = bytes_per_sec.saturating_mul(MAX_PARTIAL_MS) / 1_000;
    let window = usize::try_from(window).unwrap_or(usize::MAX) & !1;
    let end = pcm.len() & !1;
    &pcm[end.saturating_sub(window)..end]
}

#[cfg(test)]
#[path = "live_polish_tests.rs"]
mod polish_tests;
#[cfg(test)]
#[path = "live_session_tests.rs"]
mod session_tests;
#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
