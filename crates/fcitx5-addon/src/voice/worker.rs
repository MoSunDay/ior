//! Voice worker thread body: resolve the recorder, stream raw PCM until
//! stop/EOF/cap, walk the frozen ASR chain, then — only while polish is
//! armed — run the final LLM round. Every failure is a one-line `Err`
//! for the journal; an LLM failure falls back to the raw transcript so
//! voice input never depends on the model.

use super::live;
use super::settings::VoiceSettings;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use voice::capture;
use voice::engine;

/// One worker-to-runtime message. `Answer` refreshes the live preview;
/// `Final` ends the session exactly once with the text to commit (or the
/// session error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    /// Live preview while recording: the latest partial transcript plus
    /// the model's best answer so far.
    Answer { transcript: String, answer: String },
    /// Capture has ended (second press, `max_duration_ms`, or recorder EOF)
    /// and the worker is starting the final ASR (+ polish) round. Moving
    /// `Recording -> Finalizing` here keeps auto-stop sessions in sync
    /// with the UI ("整理中…") and drops late live `Answer`s.
    Finalizing,
    /// The final polish round streaming after capture ended: the final
    /// transcript plus the answer generated so far. A variant of its own
    /// so the runtime can show it while finalizing and still drop late
    /// live `Answer`s.
    FinalAnswer { transcript: String, answer: String },
    /// Authoritative final text (or the session error).
    Final(Result<String, String>),
}

/// Cross-thread signals for one recording: `stop` ends capture (the
/// worker still transcribes), `cancelled` aborts everything and the
/// result is discarded, `polish` arms the LLM rounds. Splitting the
/// first two is what makes the second press different from Esc.
pub struct WorkerSignals {
    /// Stop recording, keep transcribing.
    pub stop: std::sync::atomic::AtomicBool,
    /// Abort: skip further uploads and drop the result.
    pub cancelled: std::sync::atomic::AtomicBool,
    /// LLM polish armed through `voice.polish_hotkey`: live rounds ask
    /// the model for the current best answer and the final round
    /// polishes too. Unarmed, the model is never called.
    pub polish: std::sync::atomic::AtomicBool,
}

impl WorkerSignals {
    /// Fresh "keep going, no polish" signals.
    pub fn new() -> Self {
        WorkerSignals {
            stop: std::sync::atomic::AtomicBool::new(false),
            cancelled: std::sync::atomic::AtomicBool::new(false),
            polish: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Ends the capture read loop.
    pub fn stop_recording(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Ends the whole session.
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Arms or disarms LLM polish for the rest of the recording.
    pub fn set_polish(&self, armed: bool) {
        self.polish
            .store(armed, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the LLM rounds run.
    pub fn polish(&self) -> bool {
        self.polish.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the capture loop should stop.
    pub fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Relaxed)
            || self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the whole session was aborted.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Default for WorkerSignals {
    fn default() -> Self {
        Self::new()
    }
}

/// Worker entry used by the runtime: live mode streams `Answer` events
/// through `tx` before its one `Final`; batch mode sends only `Final`.
/// `system` is the polish prompt (the configured override or the
/// built-in one).
pub fn run_event(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
) {
    let result = if settings.live {
        live::run(settings, signals, system, tx)
    } else {
        batch(settings, signals, system, tx)
    };
    let _ = tx.send(VoiceEvent::Final(result));
}

/// Batch (non-live) session: capture everything, then final ASR + LLM.
fn batch(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
) -> Result<String, String> {
    let mut recorder = start_recorder(settings, signals)?;
    let stream = capture::read_all(
        &mut recorder,
        max_capture_bytes(settings),
        Some(&|| signals.stopped()),
    )
    .map_err(|err| format!("capture read: {err}"))?;
    drop(recorder); // kill + reap even on error paths
    signals.stop_recording();
    transcribe_stream(settings, &stream, signals, "", system, Some(tx))
}

/// Slack over `max_duration_ms` before the recorder kill-watchdog fires.
const RECORDER_DEADLINE_GRACE: Duration = Duration::from_secs(5);

/// Resolves and spawns the configured capture command behind a kill
/// watchdog: a recorder that never writes a byte blocks the worker's
/// `read` forever, so the child is killed at the auto-stop deadline or as
/// soon as stop/cancel is signalled — whichever comes first.
pub(crate) fn start_recorder(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
) -> Result<capture::Recorder, String> {
    let argv = capture::resolve_capture_command(&settings.capture_command, settings.sample_rate)
        .ok_or_else(|| {
            "no recorder: install pipewire/pulseaudio-utils/alsa-utils \
             or set voice.capture_command"
                .to_string()
        })?;
    let deadline = Instant::now()
        + Duration::from_millis(u64::from(settings.max_duration_ms))
        + RECORDER_DEADLINE_GRACE;
    let hot = Arc::clone(signals);
    let should_kill: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || hot.stopped());
    capture::start_guarded(&argv, deadline, should_kill)
        .map_err(|err| format!("capture spawn {}: {err}", argv[0]))
}

/// Turns a captured stdout stream (raw PCM or a WAV container) into the
/// final committed text: ASR chain, simplification, final LLM round.
pub(crate) fn transcribe_stream(
    settings: &VoiceSettings,
    stream: &[u8],
    signals: &WorkerSignals,
    prompt: &str,
    system: &str,
    tx: Option<&Sender<VoiceEvent>>,
) -> Result<String, String> {
    if signals.cancelled() {
        return Err("cancelled".to_string());
    }
    if stream.is_empty() {
        return Err("captured no audio (silent recorder?)".to_string());
    }
    if let Some(tx) = tx {
        let _ = tx.send(VoiceEvent::Finalizing);
    }
    let pcm = capture::strip_wav_header(stream)?;
    let wav = capture::wav_bytes(pcm, settings.sample_rate);
    let transcription =
        engine::transcribe_best_with_prompt_and_cancel(&settings.asr, &wav, prompt, &|| {
            signals.cancelled()
        })?;
    for line in &transcription.journal {
        eprintln!("ior: {line}");
    }
    // ASR models frequently answer `language=zh` in traditional script
    // (whisper-small does); commit simplified like the rest of the IME.
    let transcript = simplify_transcript(&transcription.text);
    if signals.cancelled() {
        return Err("cancelled".to_string());
    }
    Ok(match tx {
        Some(tx) => final_answer_stream(settings, &transcript, system, tx, signals)?,
        None => final_answer(settings, &transcript, system, signals.polish()),
    })
}

/// The final LLM round, streamed: every answer delta is forwarded to the
/// panel as a [`VoiceEvent::FinalAnswer`] event while the model
/// generates, then the full answer is committed. Without polish armed the transcript is returned
/// untouched (no request). A failure falls back to the raw transcript,
/// so voice input keeps working when the LLM does not.
pub(crate) fn final_answer_stream(
    settings: &VoiceSettings,
    transcript: &str,
    system: &str,
    tx: &Sender<VoiceEvent>,
    signals: &WorkerSignals,
) -> Result<String, String> {
    let Some(client) = &settings.llm else {
        return Ok(transcript.to_string());
    };
    if !signals.polish() {
        return Ok(transcript.to_string());
    }
    let session = llm::session::with_transcript(&llm::session::new(system), transcript);
    let mut partial = String::new();
    let result = client.complete_stream(
        &session,
        client.timeout_ms,
        |delta| {
            partial.push_str(delta);
            let _ = tx.send(VoiceEvent::FinalAnswer {
                transcript: transcript.to_string(),
                answer: partial.clone(),
            });
        },
        || signals.cancelled() || !signals.polish(),
    );
    if signals.cancelled() {
        return Err("cancelled".to_string());
    }
    if !signals.polish() {
        return Ok(transcript.to_string());
    }
    match result {
        Ok(answer) => Ok(answer),
        Err(err) => {
            eprintln!("ior: voice llm failed ({err}); committing raw transcript");
            Ok(transcript.to_string())
        }
    }
}

/// The final LLM round (batch mode). Without `polish` armed no request
/// is made. A failure (endpoint down, timeout, empty answer) logs one
/// journal line and commits the raw transcript instead — voice input
/// must keep working when the LLM does not.
pub(crate) fn final_answer(
    settings: &VoiceSettings,
    transcript: &str,
    system: &str,
    polish: bool,
) -> String {
    let Some(client) = settings.llm.as_ref().filter(|_| polish) else {
        return transcript.to_string();
    };
    let session = llm::session::with_transcript(&llm::session::new(system), transcript);
    match client.complete(&session, client.timeout_ms) {
        Ok(answer) => answer,
        Err(err) => {
            eprintln!("ior: voice llm failed ({err}); committing raw transcript");
            transcript.to_string()
        }
    }
}

/// Normalizes a transcript to simplified hanzi through the vendored
/// OpenCC tables. Malformed vendored data (impossible in practice) falls
/// back to the raw transcript.
pub(crate) fn simplify_transcript(transcript: &str) -> String {
    use std::sync::OnceLock;
    static TABLES: OnceLock<Option<t2s::Simplifier>> = OnceLock::new();
    match TABLES.get_or_init(|| t2s::bundled().ok()) {
        Some(s) => t2s::simplify_text(s, transcript),
        None => transcript.to_string(),
    }
}

/// s16 mono = 2 bytes/sample; the cap is the configured max duration
/// plus one chunk of slack so the auto-stop is not sample-exact.
pub(crate) fn max_capture_bytes(settings: &VoiceSettings) -> usize {
    let bytes_per_sec = u64::from(settings.sample_rate) * 2;
    let cap = bytes_per_sec * u64::from(settings.max_duration_ms) / 1_000;
    cap.saturating_add(8192) as usize
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
