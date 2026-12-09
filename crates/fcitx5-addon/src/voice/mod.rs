//! Toggle voice input: press the hotkey to start a recording, press it
//! again to finish it.
//!
//! A [`VoiceRuntime`] lives on the main thread and drives a worker
//! thread ([`worker`]) that reports back through a channel drained by
//! [`poll`]. The first press starts capture and live transcription; the
//! second stops capture, runs the final ASR round — plus one LLM polish
//! round when the polish hotkey armed it — and leaves the text for
//! [`take_text`]. Escape/focus loss cancels the whole session without
//! committing anything. Nothing is persisted: no transcript history, no
//! dictionary entries, no files.

mod live;
#[cfg(test)]
mod session_tests;
pub mod settings;
pub mod worker;

use std::ffi::CString;
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

pub use settings::VoiceSettings;
pub use worker::{VoiceEvent, WorkerSignals};

/// Session codes shared with the C++ shell (mirrored in cpp/ioraddon.h).
pub const STATE_IDLE: u32 = 0;
/// Capture is streaming; live transcript/answers refresh the panel.
pub const STATE_RECORDING: u32 = 1;
/// Capture ended; the worker is running the final ASR (+ polish) round.
pub const STATE_FINALIZING: u32 = 2;
/// The last session failed; `last_error` carries the one-line reason.
pub const STATE_ERROR: u32 = 3;

/// Live voice state owned by the engine (one per input method instance).
pub struct VoiceRuntime {
    /// Frozen `[voice]`/`[llm]` snapshot.
    pub(crate) settings: VoiceSettings,
    /// Current `STATE_*` code.
    phase: u32,
    /// Final text backing store (set by a `Final` event).
    text_buf: CString,
    /// Text handed out by the last [`take_text`]; keeps the C pointer
    /// valid until the next call while making the hand-out one-shot.
    taken_buf: CString,
    /// True between `Final` and the matching `take_text`.
    has_text: bool,
    /// Latest live best answer (preview only).
    answer_buf: CString,
    /// Latest live raw transcript (aux line).
    transcript_buf: CString,
    /// Last failure summary.
    last_error_buf: CString,
    /// Stop/cancel flags shared with the worker.
    signals: Option<std::sync::Arc<WorkerSignals>>,
    /// Worker-to-runtime events; dropped to unblock sends on cancel.
    rx: Option<Receiver<VoiceEvent>>,
    /// Worker handle, reaped lazily by `poll` and joined on `Drop`.
    handle: Option<JoinHandle<()>>,
    /// Handles of cancelled workers that were still blocked in a request
    /// when the next session started. They are never detached: `Drop`
    /// joins every one of them (a live thread in an unloaded library
    /// aborts the process).
    zombies: Vec<JoinHandle<()>>,
}

/// A runtime that never starts a worker (tests, `voice.enabled = false`).
pub fn new_runtime(settings: VoiceSettings) -> VoiceRuntime {
    VoiceRuntime {
        settings,
        phase: STATE_IDLE,
        text_buf: empty_cstring(),
        taken_buf: empty_cstring(),
        has_text: false,
        answer_buf: empty_cstring(),
        transcript_buf: empty_cstring(),
        last_error_buf: empty_cstring(),
        signals: None,
        rx: None,
        handle: None,
        zombies: Vec::new(),
    }
}

/// `(keysym, mods)` of the configured hotkey, `(0, 0)` when disabled —
/// either `voice.enabled = false` or a dead hotkey spec (a keysym of 0
/// never matches a real key).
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

/// Hotkey press: starts capture and one recording session. `surrounding`
/// and `cursor` are accepted for ABI compatibility only — cursor context
/// no longer enters the prompt, so both are ignored. A press while
/// recording/finalizing is a no-op; pressing in the error state
/// dismisses it and starts fresh. Returns the new state.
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
    // A cancelled worker may still be blocked in its in-flight request
    // (ASR up to its timeout, LLM up to the final timeout). Keep its
    // handle: overwriting it would detach the thread, and a detached
    // thread in an unloaded library aborts the process. `Drop` joins it.
    if let Some(old) = runtime.handle.take() {
        runtime.zombies.push(old);
    }
    runtime.answer_buf = empty_cstring();
    runtime.transcript_buf = empty_cstring();
    runtime.last_error_buf = empty_cstring();
    runtime.has_text = false;
    let system = build_system_prompt(&runtime.settings);
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    let settings = runtime.settings.clone();
    let worker_signals = std::sync::Arc::clone(&signals);
    let spawn = std::thread::Builder::new()
        .name("ior-voice".to_string())
        .spawn(move || worker::run_event(&settings, &worker_signals, &system, &tx));
    match spawn {
        Ok(handle) => {
            runtime.signals = Some(signals);
            runtime.rx = Some(rx);
            runtime.handle = Some(handle);
            runtime.phase = STATE_RECORDING;
        }
        Err(err) => {
            let context = format!("voice worker spawn: {err}");
            eprintln!("ior: voice: {context}");
            note_error(runtime, &context);
        }
    }
    runtime.phase
}

/// Second hotkey press: stop capture and run the final ASR (+ polish,
/// when armed) round. A no-op outside `Recording`, so nothing else can
/// end a session early.
pub fn finish(runtime: &mut VoiceRuntime) -> u32 {
    if runtime.phase != STATE_RECORDING {
        return runtime.phase;
    }
    if let Some(signals) = &runtime.signals {
        signals.stop_recording();
    }
    // The live answer belongs to the recording preview; while the final
    // round runs the panel shows "整理中…" until the final polish round
    // streams its first delta (a late live delta must not replace it —
    // poll ignores `Answer` events outside `Recording`).
    runtime.answer_buf = empty_cstring();
    runtime.phase = STATE_FINALIZING;
    runtime.phase
}

/// `(keysym, mods)` of the polish hotkey, `(0, 0)` when it cannot be
/// used: voice disabled, no LLM client (`llm.enabled = false`) or a
/// dead hotkey spec.
pub fn polish_hotkey(runtime: &VoiceRuntime) -> (u32, u32) {
    let settings = &runtime.settings;
    if settings.enabled && settings.llm.is_some() && settings.polish_hotkey.keysym != 0 {
        (settings.polish_hotkey.keysym, settings.polish_hotkey.mods)
    } else {
        (0, 0)
    }
}

/// Polish hotkey press (`ctrl+1` by default): toggles LLM polish for the
/// running recording — every live ASR round and the final round then run
/// one stateless polish request, unarmed the model is never called.
/// Returns the new armed flag (0/1). Outside `Recording`, or without an
/// LLM client, it is a no-op returning the *current* armed value (always
/// 0 while idle; the running session's flag while finalizing). Disarming
/// drops the live answer at once so the panel falls back to the raw
/// transcript.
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

/// 1 while polish is armed for the current recording, else 0 (also
/// outside a recording).
pub fn polish_armed(runtime: &VoiceRuntime) -> u32 {
    runtime
        .signals
        .as_ref()
        .map_or(0, |signals| u32::from(signals.polish()))
}

/// Escape / focus loss: abort the session and drop any pending result.
/// In the error state it just dismisses the message.
pub fn cancel(runtime: &mut VoiceRuntime) -> u32 {
    if runtime.phase == STATE_ERROR {
        return dismiss_error(runtime);
    }
    if let Some(signals) = &runtime.signals {
        signals.cancel();
    }
    // Dropping the receiver makes the worker's send fail fast; the
    // worker observes the flag after its in-flight step. The handle is
    // kept and reaped by `poll`/`Drop` (a detached worker could outlive
    // the library and abort the process during teardown).
    runtime.rx = None;
    runtime.signals = None;
    runtime.has_text = false;
    runtime.answer_buf = empty_cstring();
    runtime.transcript_buf = empty_cstring();
    runtime.phase = STATE_IDLE;
    STATE_IDLE
}

/// Drains the worker. Live `Answer` events refresh [`answer_text`] /
/// [`transcript_text`] while recording, the final round's `FinalAnswer`
/// deltas refresh them while finalizing (replacing the「整理中…」
/// preedit); the one `Final` event returns 1 exactly once and leaves the
/// committed text in [`take_text`]. Errors are logged to the journal and
/// enter `STATE_ERROR`.
pub fn poll(runtime: &mut VoiceRuntime) -> u32 {
    reap_finished(runtime);
    while let Some(rx) = runtime.rx.as_ref() {
        match rx.try_recv() {
            Ok(VoiceEvent::Answer { transcript, answer }) => {
                // Live answers belong to the recording preview only.
                // While finalizing the panel shows "整理中…", so a late
                // delta from the stopped live round is dropped here.
                if runtime.phase == STATE_RECORDING {
                    runtime.transcript_buf = to_cstring(&transcript);
                    // A live answer only counts while polish is armed: a
                    // stream that started before the user disarmed must
                    // not bring the model's text back.
                    let armed = runtime.signals.as_ref().is_some_and(|s| s.polish());
                    runtime.answer_buf = if armed {
                        to_cstring(&answer)
                    } else {
                        empty_cstring()
                    };
                }
            }
            Ok(VoiceEvent::Finalizing) => {
                // Capture ended on its own (max_duration_ms or recorder
                // EOF) before the user pressed finish: move to Finalizing
                // so the panel switches to "整理中…", late live `Answer`s
                // are dropped and ctrl+1 becomes a no-op.
                if runtime.phase == STATE_RECORDING {
                    runtime.answer_buf = empty_cstring();
                    runtime.phase = STATE_FINALIZING;
                }
            }
            Ok(VoiceEvent::FinalAnswer { transcript, answer }) => {
                // The final polish round streams while the panel shows
                // "整理中…": every delta replaces it. The round only runs
                // armed and disarm is impossible outside recording, so an
                // unarmed runtime never shows this text.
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
                // The worker only exits without a `Final` when it panicked
                // (a cancelled runtime has already dropped `rx` and never
                // reaches this branch). Say so instead of silently going
                // idle.
                let context = "voice worker exited unexpectedly";
                eprintln!("ior: voice: {context}");
                cleanup(runtime);
                note_error(runtime, context);
            }
        }
    }
    u32::from(runtime.has_text)
}

/// Current best answer (the panel preedit). Empty until the first live
/// answer and whenever polish is not armed; display-only — only
/// [`take_text`] is ever committed.
pub fn answer_text(runtime: &VoiceRuntime) -> &str {
    runtime.answer_buf.to_str().unwrap_or("")
}

/// Current raw transcript (the panel aux line). Display-only.
pub fn transcript_text(runtime: &VoiceRuntime) -> &str {
    runtime.transcript_buf.to_str().unwrap_or("")
}

/// Last failure summary ("" when none).
pub fn last_error(runtime: &VoiceRuntime) -> &str {
    runtime.last_error_buf.to_str().unwrap_or("")
}

/// The finished text; call only after `poll` returned 1. One-shot: the
/// ready flag is cleared and the text moves to a hand-out buffer, so a
/// second call returns "" until the next `Final`. The pointer returned
/// through the C ABI stays valid until the next `ior_*` call, in the
/// not-ready case too: it is the engine-owned empty buffer, never a
/// literal or a dangling pointer.
pub fn take_text(runtime: &mut VoiceRuntime) -> &str {
    if !runtime.has_text {
        // Same ownership and lifetime as a real result: the engine-owned
        // empty CString (the shell copies before the next `ior_*` call).
        runtime.text_buf = empty_cstring();
        return runtime.text_buf.to_str().unwrap_or("");
    }
    runtime.has_text = false;
    std::mem::swap(&mut runtime.text_buf, &mut runtime.taken_buf);
    runtime.text_buf = empty_cstring();
    runtime.taken_buf.to_str().unwrap_or("")
}

/// The polish system prompt: the configured override or the built-in
/// one. No cursor context: the user turn is the transcript alone.
fn build_system_prompt(settings: &VoiceSettings) -> String {
    llm::prompt::build_system_prompt(&settings.system_prompt).to_string()
}

/// Reaps a worker whose channel is gone (cancelled). Non-blocking: a
/// live worker is checked again on the next poll.
fn reap_finished(runtime: &mut VoiceRuntime) {
    // Cancelled workers that exited since the last look are released
    // here, so a cancel/restart loop does not pile handles up to `Drop`.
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

/// Reaps the worker thread; phase returns to `Idle`.
fn cleanup(runtime: &mut VoiceRuntime) {
    if let Some(handle) = runtime.handle.take() {
        let _ = handle.join();
    }
    runtime.answer_buf = empty_cstring();
    runtime.transcript_buf = empty_cstring();
    runtime.rx = None;
    runtime.signals = None;
    runtime.phase = STATE_IDLE;
}

/// Records `context` in the error channel and enters `STATE_ERROR`.
fn note_error(runtime: &mut VoiceRuntime, context: &str) {
    runtime.last_error_buf = to_cstring(context);
    runtime.phase = STATE_ERROR;
}

/// Leaves `STATE_ERROR` (panel timeout or a new hotkey press).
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
        // Engine teardown mid-session: signal, drop the channel, then
        // JOIN the worker. A detached worker would keep running while
        // fcitx5 unloads this library and `exit()`s — live threads in a
        // torn-down process abort it. The join is bounded: stop/cancel
        // group-kill the recorder and the engine chain skips once
        // cancelled; worst case one in-flight HTTP request times out.
        cancel(self);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        for handle in self.zombies.drain(..) {
            let _ = handle.join();
        }
    }
}
