//! Voice worker thread body: capture raw PCM (via either a subprocess
//! recorder or a host-provided native PCM stream), walk the frozen ASR
//! chain, then — only while polish is armed — run the final LLM round.

use super::lexicon_snapshot;
use super::live;
use super::settings::VoiceSettings;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use voice::asr::AsrRequestOptions;
use voice::capture;
use voice::engine;
use voice::pcm_stream::{self, PcmReader};

/// One worker-to-runtime message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    Answer { transcript: String, answer: String },
    Finalizing,
    FinalAnswer { transcript: String, answer: String },
    Final(Result<String, String>),
}

/// Cross-thread signals for one recording.
pub struct WorkerSignals {
    pub stop: std::sync::atomic::AtomicBool,
    pub cancelled: std::sync::atomic::AtomicBool,
    pub polish: std::sync::atomic::AtomicBool,
    pub audio_level: std::sync::atomic::AtomicU64,
}

impl WorkerSignals {
    pub fn new() -> Self {
        WorkerSignals {
            stop: std::sync::atomic::AtomicBool::new(false),
            cancelled: std::sync::atomic::AtomicBool::new(false),
            polish: std::sync::atomic::AtomicBool::new(false),
            audio_level: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn set_audio_level(&self, packed: u64) {
        self.audio_level
            .store(packed, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn audio_level(&self) -> u64 {
        self.audio_level.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn stop_recording(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_polish(&self, armed: bool) {
        self.polish
            .store(armed, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn polish(&self) -> bool {
        self.polish.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Relaxed)
            || self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Default for WorkerSignals {
    fn default() -> Self {
        Self::new()
    }
}

/// Dual-mode audio capture source (pure enum, no trait objects).
pub(crate) enum AudioSource {
    Subprocess(capture::Recorder),
    HostStream(PcmReader, Instant),
}

/// Worker entry using subprocess capture (used by unit tests).
#[allow(dead_code)]
pub fn run_event(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
) {
    run_event_with_reader(settings, signals, system, tx, None);
}

/// Worker entry supporting optional host-provided PCM streaming.
pub fn run_event_with_reader(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
    reader: Option<PcmReader>,
) {
    let result = if settings.live {
        live::run_with_reader(settings, signals, system, tx, reader)
    } else {
        batch_with_reader(settings, signals, system, tx, reader)
    };
    let _ = tx.send(VoiceEvent::Final(result));
}

/// Batch (non-live) session via subprocess capture.
#[cfg(test)]
fn batch(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
) -> Result<String, String> {
    batch_with_reader(settings, signals, system, tx, None)
}

fn batch_with_reader(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    system: &str,
    tx: &Sender<VoiceEvent>,
    reader: Option<PcmReader>,
) -> Result<String, String> {
    let mut source = open_audio_source(settings, signals, reader)?;
    let stream = read_all_source_metered(
        &mut source,
        max_capture_bytes(settings),
        settings.sample_rate,
        signals,
        Some(&|| signals.stopped()),
    )?;
    drop(source);
    signals.set_audio_level(0);
    signals.stop_recording();
    transcribe_stream(settings, &stream, signals, "", system, Some(tx))
}

/// Slack over `max_duration_ms` before the capture deadline fires.
const RECORDER_DEADLINE_GRACE: Duration = Duration::from_secs(5);

pub(crate) fn open_audio_source(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    reader: Option<PcmReader>,
) -> Result<AudioSource, String> {
    let deadline = Instant::now()
        + Duration::from_millis(u64::from(settings.max_duration_ms))
        + RECORDER_DEADLINE_GRACE;
    if let Some(reader) = reader {
        return Ok(AudioSource::HostStream(reader, deadline));
    }
    start_recorder(settings, signals, deadline).map(AudioSource::Subprocess)
}

fn start_recorder(
    settings: &VoiceSettings,
    signals: &Arc<WorkerSignals>,
    deadline: Instant,
) -> Result<capture::Recorder, String> {
    let argv = capture::resolve_capture_command(&settings.capture_command, settings.sample_rate)
        .ok_or_else(|| {
            "no recorder: install pipewire/pulseaudio-utils/alsa-utils (or sox/ffmpeg on macOS) \
             or set voice.capture_command"
                .to_string()
        })?;
    let hot = Arc::clone(signals);
    let should_kill: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || hot.stopped());
    capture::start_guarded(&argv, deadline, should_kill)
        .map_err(|err| format!("capture spawn {}: {err}", argv[0]))
}

pub(crate) fn read_all_source_metered(
    source: &mut AudioSource,
    max_bytes: usize,
    sample_rate: u32,
    signals: &WorkerSignals,
    should_stop: Option<&dyn Fn() -> bool>,
) -> Result<Vec<u8>, String> {
    read_live_source_metered(
        source,
        max_bytes,
        usize::MAX,
        sample_rate,
        signals,
        should_stop,
        |_| {},
    )
}

pub(crate) fn read_live_source_metered<F>(
    source: &mut AudioSource,
    max_bytes: usize,
    interval_bytes: usize,
    sample_rate: u32,
    signals: &WorkerSignals,
    should_stop: Option<&dyn Fn() -> bool>,
    on_interval: F,
) -> Result<Vec<u8>, String>
where
    F: FnMut(&[u8]),
{
    let mut meter = voice::level::new_meter(sample_rate, false);
    let mut on_chunk = |slice: &[u8]| {
        let frame = voice::level::ingest_pcm_bytes(&mut meter, slice);
        signals.set_audio_level(voice::level::pack_level_u64(frame));
    };
    let res = match source {
        AudioSource::Subprocess(recorder) => capture::read_live_with_chunks(
            recorder,
            max_bytes,
            interval_bytes,
            should_stop,
            on_interval,
            &mut on_chunk,
        )
        .map_err(|err| format!("capture read: {err}")),
        AudioSource::HostStream(reader, deadline) => pcm_stream::read_live_with_chunks(
            reader,
            max_bytes,
            interval_bytes,
            *deadline,
            should_stop,
            on_interval,
            &mut on_chunk,
        ),
    };
    signals.set_audio_level(0);
    res
}

/// Turns a captured stream into the final committed text: ASR chain, t2s, LLM.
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
    let req_opts = AsrRequestOptions {
        prompt,
        hotwords: lexicon_snapshot::hotwords_slice(settings),
    };
    let transcription =
        engine::transcribe_best_with_options_and_cancel(&settings.asr, &wav, &req_opts, &|| {
            signals.cancelled()
        })?;
    for line in &transcription.journal {
        eprintln!("ior: {line}");
    }
    let transcript =
        lexicon_snapshot::postprocess_transcript(settings, &transcription.text, "final");
    if signals.cancelled() {
        return Err("cancelled".to_string());
    }
    Ok(match tx {
        Some(tx) => final_answer_stream(settings, &transcript, system, tx, signals)?,
        None => final_answer(settings, &transcript, system, signals.polish()),
    })
}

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
    let effective_system = lexicon_snapshot::build_polish_system_prompt(
        system,
        settings.lexicon.as_deref(),
        transcript,
        settings.llm_lexicon_max_entries,
        settings.llm_lexicon_max_chars,
    );
    let session = llm::session::with_transcript(&llm::session::new(&effective_system), transcript);
    let mut partial = String::new();
    let result = client.complete_stream(
        &session,
        client.timeout_ms,
        |delta| {
            partial.push_str(delta);
            if !partial.trim().is_empty() {
                let _ = tx.send(VoiceEvent::FinalAnswer {
                    transcript: transcript.to_string(),
                    answer: partial.clone(),
                });
            }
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

pub(crate) fn final_answer(
    settings: &VoiceSettings,
    transcript: &str,
    system: &str,
    polish: bool,
) -> String {
    let Some(client) = settings.llm.as_ref().filter(|_| polish) else {
        return transcript.to_string();
    };
    let effective_system = lexicon_snapshot::build_polish_system_prompt(
        system,
        settings.lexicon.as_deref(),
        transcript,
        settings.llm_lexicon_max_entries,
        settings.llm_lexicon_max_chars,
    );
    let session = llm::session::with_transcript(&llm::session::new(&effective_system), transcript);
    match client.complete(&session, client.timeout_ms) {
        Ok(answer) => answer,
        Err(err) => {
            eprintln!("ior: voice llm failed ({err}); committing raw transcript");
            transcript.to_string()
        }
    }
}

pub(crate) fn simplify_transcript(transcript: &str) -> String {
    use std::sync::OnceLock;
    static TABLES: OnceLock<Option<t2s::Simplifier>> = OnceLock::new();
    match TABLES.get_or_init(|| t2s::bundled().ok()) {
        Some(s) => t2s::simplify_text(s, transcript),
        None => transcript.to_string(),
    }
}

pub(crate) fn max_capture_bytes(settings: &VoiceSettings) -> usize {
    let bytes_per_sec = u64::from(settings.sample_rate) * 2;
    let cap = bytes_per_sec * u64::from(settings.max_duration_ms) / 1_000;
    cap.saturating_add(8192) as usize
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
