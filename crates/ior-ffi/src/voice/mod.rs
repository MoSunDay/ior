//! Toggle voice input: press the hotkey to start a recording, press it
//! again to finish it.
//!
//! A [`VoiceRuntime`] lives on the main thread and drives a worker
//! thread ([`worker`]) that reports back through a channel drained by
//! [`poll`]. Both subprocess capture (Linux `auto` / custom commands)
//! and native host PCM streaming (macOS `AVAudioEngine`) share the exact
//! same state machine, live preview, ASR chain, and polish pipeline.

mod host_pcm;
pub mod lexicon_snapshot;
mod live;
#[cfg(test)]
mod session_tests;
pub mod settings;
pub mod worker;

use std::ffi::CString;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use voice::pcm_stream::PcmFeed;

pub use host_pcm::{host_capture_eof, push_pcm, set_host_capture, uses_host_capture};
pub use lexicon_snapshot::VoiceLexiconSnapshot;
pub use settings::VoiceSettings;
pub use worker::{VoiceEvent, WorkerSignals};

/// Session codes shared with platform shells (mirrored in `ior_engine.h`).
pub const STATE_IDLE: u32 = 0;
pub const STATE_RECORDING: u32 = 1;
pub const STATE_FINALIZING: u32 = 2;
pub const STATE_ERROR: u32 = 3;

/// Live voice state owned by the engine (one per input method instance).
pub struct VoiceRuntime {
    pub(crate) settings: VoiceSettings,
    phase: u32,
    text_buf: CString,
    taken_buf: CString,
    /// RAM-only copy of the most recently committed voice text in the active
    /// focused session (`05-4` correction helper). Never written to disk;
    /// cleared on focus loss (`clear_last_committed`) and `Drop`.
    last_committed_buf: CString,
    has_text: bool,
    answer_buf: CString,
    transcript_buf: CString,
    last_error_buf: CString,
    signals: Option<std::sync::Arc<WorkerSignals>>,
    rx: Option<Receiver<VoiceEvent>>,
    handle: Option<JoinHandle<()>>,
    zombies: Vec<JoinHandle<()>>,
    /// True when the platform host provides native microphone PCM streaming
    /// (e.g. macOS `AVAudioEngine`) for `capture_command = "auto"`.
    pub(super) host_capture_enabled: bool,
    /// Active PCM producer handle for the current host-captured session.
    pub(super) pcm_feed: Mutex<Option<PcmFeed>>,
}

/// A runtime initialized with frozen voice settings.
pub fn new_runtime(settings: VoiceSettings) -> VoiceRuntime {
    VoiceRuntime {
        settings,
        phase: STATE_IDLE,
        text_buf: empty_cstring(),
        taken_buf: empty_cstring(),
        last_committed_buf: empty_cstring(),
        has_text: false,
        answer_buf: empty_cstring(),
        transcript_buf: empty_cstring(),
        last_error_buf: empty_cstring(),
        signals: None,
        rx: None,
        handle: None,
        zombies: Vec::new(),
        host_capture_enabled: false,
        pcm_feed: Mutex::new(None),
    }
}

/// Hot-reloads the voice settings snapshot, cancelling any active session
/// first (cancelled workers keep their cloned snapshot until they exit).
pub fn reload_settings(runtime: &mut VoiceRuntime, settings: VoiceSettings) {
    if runtime.phase != STATE_IDLE {
        cancel(runtime);
    }
    reap_finished(runtime);
    runtime.settings = settings;
}

/// Lock-free hot-swap of the personal lexicon snapshot for upcoming voice
/// sessions without cancelling any in-flight recording (active workers keep
/// their already-cloned `Arc` snapshot until they finish).
pub fn set_lexicon_snapshot(
    runtime: &mut VoiceRuntime,
    snapshot: Option<Arc<VoiceLexiconSnapshot>>,
) {
    runtime.settings.lexicon = snapshot;
}

/// `(keysym, mods)` of the configured hotkey, `(0, 0)` when disabled.
pub fn hotkey(runtime: &VoiceRuntime) -> (u32, u32) {
    if runtime.settings.enabled && runtime.settings.hotkey.keysym != 0 {
        (runtime.settings.hotkey.keysym, runtime.settings.hotkey.mods)
    } else {
        (0, 0)
    }
}

/// Current phase code (`STATE_*`).
pub fn phase(runtime: &VoiceRuntime) -> u32 {
    runtime.phase
}

/// Latest lock-free packed microphone energy telemetry (`0` when not recording).
pub fn audio_level_packed(runtime: &VoiceRuntime) -> u64 {
    if runtime.phase != STATE_RECORDING {
        return 0;
    }
    runtime.signals.as_ref().map_or(0, |s| s.audio_level())
}

/// First hotkey press: starts capture and one recording session.
pub fn start(runtime: &mut VoiceRuntime, surrounding: Option<&str>, cursor: u32) -> u32 {
    let _ = (surrounding, cursor);
    if !runtime.settings.enabled {
        let context = "voice input disabled (voice.enabled = false or a dead hotkey)";
        eprintln!("ior: voice: {context}");
        runtime.last_error_buf = to_cstring(context);
        return runtime.phase;
    }
    match runtime.phase {
        STATE_RECORDING | STATE_FINALIZING => return runtime.phase,
        STATE_ERROR => {
            dismiss_error(runtime);
        }
        _ => {}
    }
    if runtime.settings.asr.is_empty() {
        note_error(
            runtime,
            "no ASR engine available (install SenseVoice via \
             scripts/download_models.sh or configure asr.endpoint)",
        );
        return runtime.phase;
    }
    reap_finished(runtime);
    if let Some(old) = runtime.handle.take() {
        runtime.zombies.push(old);
    }
    host_pcm::close_pcm_feed(runtime);
    runtime.answer_buf = empty_cstring();
    runtime.transcript_buf = empty_cstring();
    runtime.last_error_buf = empty_cstring();
    runtime.has_text = false;
    let system = build_system_prompt(&runtime.settings);
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    let reader = uses_host_capture(runtime).then(|| host_pcm::open_pcm_reader(&runtime.pcm_feed));
    settings::apply_resolved_auto_model(&mut runtime.settings);
    let settings = runtime.settings.clone();
    let worker_signals = std::sync::Arc::clone(&signals);
    let spawn = std::thread::Builder::new()
        .name("ior-voice".to_string())
        .spawn(move || {
            worker::run_event_with_reader(&settings, &worker_signals, &system, &tx, reader)
        });
    match spawn {
        Ok(handle) => {
            runtime.signals = Some(signals);
            runtime.rx = Some(rx);
            runtime.handle = Some(handle);
            runtime.phase = STATE_RECORDING;
        }
        Err(err) => {
            host_pcm::close_pcm_feed(runtime);
            let context = format!("voice worker spawn: {err}");
            eprintln!("ior: voice: {context}");
            note_error(runtime, &context);
        }
    }
    runtime.phase
}

/// Second hotkey press: stop capture and run the final ASR (+ polish) round.
pub fn finish(runtime: &mut VoiceRuntime) -> u32 {
    if runtime.phase != STATE_RECORDING {
        return runtime.phase;
    }
    if let Some(signals) = &runtime.signals {
        signals.stop_recording();
    }
    host_pcm::close_pcm_feed(runtime);
    runtime.answer_buf = empty_cstring();
    runtime.phase = STATE_FINALIZING;
    runtime.phase
}

/// `(keysym, mods)` of the polish hotkey, `(0, 0)` when unusable.
pub fn polish_hotkey(runtime: &VoiceRuntime) -> (u32, u32) {
    let settings = &runtime.settings;
    if settings.enabled && settings.llm.is_some() && settings.polish_hotkey.keysym != 0 {
        (settings.polish_hotkey.keysym, settings.polish_hotkey.mods)
    } else {
        (0, 0)
    }
}

/// Polish hotkey press: toggles LLM polish for the running recording.
pub fn polish(runtime: &mut VoiceRuntime) -> u32 {
    if runtime.phase != STATE_RECORDING || runtime.settings.llm.is_none() {
        return polish_armed(runtime);
    }
    let Some(signals) = runtime.signals.as_ref() else {
        return 0;
    };
    let armed = !signals.polish();
    signals.set_polish(armed);
    eprintln!("ior: voice: polish (state 1 -> armed={})", u32::from(armed));
    if !armed {
        runtime.answer_buf = empty_cstring();
    }
    u32::from(armed)
}

/// 1 while polish is armed for the current recording, else 0.
pub fn polish_armed(runtime: &VoiceRuntime) -> u32 {
    runtime
        .signals
        .as_ref()
        .map_or(0, |signals| u32::from(signals.polish()))
}

/// Escape / focus loss: abort the session and drop any pending result.
pub fn cancel(runtime: &mut VoiceRuntime) -> u32 {
    if runtime.phase == STATE_ERROR {
        return dismiss_error(runtime);
    }
    if let Some(signals) = &runtime.signals {
        signals.cancel();
    }
    host_pcm::close_pcm_feed(runtime);
    runtime.rx = None;
    runtime.signals = None;
    runtime.has_text = false;
    runtime.answer_buf = empty_cstring();
    runtime.transcript_buf = empty_cstring();
    runtime.phase = STATE_IDLE;
    STATE_IDLE
}

/// Drains worker events; returns 1 when final text is ready for `take_text`.
pub fn poll(runtime: &mut VoiceRuntime) -> u32 {
    reap_finished(runtime);
    while let Some(rx) = runtime.rx.as_ref() {
        match rx.try_recv() {
            Ok(VoiceEvent::Answer { transcript, answer }) => {
                if runtime.phase == STATE_RECORDING {
                    runtime.transcript_buf = to_cstring(&transcript);
                    let armed = runtime.signals.as_ref().is_some_and(|s| s.polish());
                    runtime.answer_buf = if armed {
                        to_cstring(&answer)
                    } else {
                        empty_cstring()
                    };
                }
            }
            Ok(VoiceEvent::Finalizing) => {
                if runtime.phase == STATE_RECORDING {
                    host_pcm::close_pcm_feed(runtime);
                    runtime.answer_buf = empty_cstring();
                    runtime.phase = STATE_FINALIZING;
                }
            }
            Ok(VoiceEvent::FinalAnswer { transcript, answer }) => {
                let armed = runtime.signals.as_ref().is_some_and(|s| s.polish());
                if armed {
                    runtime.transcript_buf = to_cstring(&transcript);
                    runtime.answer_buf = to_cstring(&answer);
                }
            }
            Ok(VoiceEvent::Final(result)) => {
                let mut failed = None;
                match result {
                    Ok(text) => {
                        runtime.text_buf = to_cstring(&text);
                        runtime.has_text = true;
                    }
                    Err(context) => {
                        eprintln!("ior: voice: {context}");
                        if context != "cancelled" {
                            failed = Some(context);
                        }
                    }
                }
                cleanup(runtime);
                if let Some(context) = failed {
                    note_error(runtime, &context);
                }
                break;
            }
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                let context = "voice worker exited unexpectedly";
                eprintln!("ior: voice: {context}");
                cleanup(runtime);
                note_error(runtime, context);
            }
        }
    }
    u32::from(runtime.has_text)
}

pub fn answer_text(runtime: &VoiceRuntime) -> &str {
    runtime.answer_buf.to_str().unwrap_or("")
}

pub fn transcript_text(runtime: &VoiceRuntime) -> &str {
    runtime.transcript_buf.to_str().unwrap_or("")
}

pub fn last_error(runtime: &VoiceRuntime) -> &str {
    runtime.last_error_buf.to_str().unwrap_or("")
}

/// RAM-only copy of the most recently committed voice text (empty after focus
/// loss or before any voice commit; never persisted to disk).
pub fn last_committed_text(runtime: &VoiceRuntime) -> &str {
    runtime.last_committed_buf.to_str().unwrap_or("")
}

/// Clears the RAM-only last committed voice text buffer (e.g. on focus loss).
pub fn clear_last_committed(runtime: &mut VoiceRuntime) {
    runtime.last_committed_buf = empty_cstring();
}

/// One-shot hand-out of finished text after `poll` returned 1.
pub fn take_text(runtime: &mut VoiceRuntime) -> &str {
    if !runtime.has_text {
        runtime.text_buf = empty_cstring();
        return runtime.text_buf.to_str().unwrap_or("");
    }
    runtime.has_text = false;
    std::mem::swap(&mut runtime.text_buf, &mut runtime.taken_buf);
    runtime.text_buf = empty_cstring();
    let taken = runtime.taken_buf.to_str().unwrap_or("");
    if !taken.is_empty() {
        runtime.last_committed_buf = to_cstring(taken);
    }
    taken
}

fn build_system_prompt(settings: &VoiceSettings) -> String {
    llm::prompt::build_system_prompt(&settings.system_prompt).to_string()
}

fn reap_finished(runtime: &mut VoiceRuntime) {
    runtime.zombies.retain(|handle| !handle.is_finished());
    if runtime.rx.is_none() && runtime.handle.is_some() {
        let finished = runtime
            .handle
            .as_ref()
            .is_some_and(|handle| handle.is_finished());
        if finished {
            if let Some(handle) = runtime.handle.take() {
                let _ = handle.join();
            }
        }
    }
}

fn cleanup(runtime: &mut VoiceRuntime) {
    host_pcm::close_pcm_feed(runtime);
    if let Some(handle) = runtime.handle.take() {
        let _ = handle.join();
    }
    runtime.answer_buf = empty_cstring();
    runtime.transcript_buf = empty_cstring();
    runtime.rx = None;
    runtime.signals = None;
    runtime.phase = STATE_IDLE;
}

fn note_error(runtime: &mut VoiceRuntime, context: &str) {
    runtime.last_error_buf = to_cstring(context);
    runtime.phase = STATE_ERROR;
}

fn dismiss_error(runtime: &mut VoiceRuntime) -> u32 {
    runtime.last_error_buf = empty_cstring();
    runtime.phase = STATE_IDLE;
    STATE_IDLE
}

fn to_cstring(text: &str) -> CString {
    CString::new(text).unwrap_or_else(|_| empty_cstring())
}

fn empty_cstring() -> CString {
    CString::new("").expect("empty CString")
}

impl Drop for VoiceRuntime {
    fn drop(&mut self) {
        cancel(self);
        clear_last_committed(self);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        for handle in self.zombies.drain(..) {
            let _ = handle.join();
        }
    }
}
