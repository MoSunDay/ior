//! Continuous OpenCoder CLI full-duplex voice-control runtime (`ctrl+k`).
//!
//! Pressing `ctrl+k` opens a hands-free full-duplex voice session bound to one
//! persistent OpenCoder CLI session (`-s <session_id>`):
//! - Continuous mic capture + dual-layer AEC (PipeWire WebRTC + software NLMS)
//!   + VAD segmentation + live ASR preview (`ior-oc-capture`);
//! - Concurrent final ASR + personal lexicon correction + echo-text guard
//!   (`ior-oc-asr`);
//! - Streaming `opencoder run` execution + preemptive `steer` (`ior-oc-exec`);
//! - Incremental sentence-chunked TTS synthesis + 20 ms interruptible playback
//!   with soft ducking and sub-20 ms human barge-in (`ior-oc-tts`).

pub mod asr_stage;
pub mod capture_loop;
pub mod desktop_ctx;
pub mod echo_guard;
pub mod exec_loop;
pub mod live_preview;
pub mod notify;
pub mod oc_env;
pub mod parse;
pub mod runner;
pub mod settings;
pub mod signals;
pub mod state;
pub mod tts_stage;

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use voice::echo_ref::{self, EchoRefBuffer};
use voice::pcm_stream::{self, PcmFeed, PcmReader};

use crate::voice::VoiceSettings;

pub use settings::OpencoderSettings;
pub use signals::{OcEvent, OcSignals};

/// OpenCoder phase codes shared with platform shells (mirrored in `ior_engine.h`).
pub const STATE_IDLE: u32 = 0;
pub const STATE_LISTENING: u32 = 1;
pub const STATE_TRANSCRIBING: u32 = 2;
pub const STATE_RUNNING: u32 = 3;
pub const STATE_ERROR: u32 = 4;
pub const STATE_SPEAKING: u32 = 5;

/// Live OpenCoder voice-control runtime owned by [`crate::engine_state::IorEngine`].
pub struct OpencoderRuntime {
    pub(crate) settings: OpencoderSettings,
    pub(crate) view: state::OcView,
    signals: Option<Arc<OcSignals>>,
    rx: Option<Receiver<OcEvent>>,
    capture_handle: Option<JoinHandle<()>>,
    exec_handle: Option<JoinHandle<()>>,
    zombies: Vec<JoinHandle<()>>,
    host_capture_enabled: bool,
    pcm_feed: Mutex<Option<PcmFeed>>,
    echo_ref: Option<Arc<EchoRefBuffer>>,
}

/// Initializes an idle [`OpencoderRuntime`] with frozen settings.
pub fn new_runtime(settings: OpencoderSettings) -> OpencoderRuntime {
    OpencoderRuntime {
        settings,
        view: state::new_view(),
        signals: None,
        rx: None,
        capture_handle: None,
        exec_handle: None,
        zombies: Vec::new(),
        host_capture_enabled: false,
        pcm_feed: Mutex::new(None),
        echo_ref: None,
    }
}

/// Hot-reloads `[opencoder]` settings, stopping any active session first.
pub fn reload_settings(runtime: &mut OpencoderRuntime, settings: OpencoderSettings) {
    if runtime.view.phase != STATE_IDLE {
        stop(runtime);
    }
    reap_finished(runtime);
    runtime.settings = settings;
}

/// `(keysym, mods)` of the configured OpenCoder hotkey, `(0, 0)` when disabled.
pub fn hotkey(runtime: &OpencoderRuntime) -> (u32, u32) {
    if runtime.settings.enabled && runtime.settings.hotkey.keysym != 0 {
        (runtime.settings.hotkey.keysym, runtime.settings.hotkey.mods)
    } else {
        (0, 0)
    }
}

pub fn phase(runtime: &OpencoderRuntime) -> u32 {
    runtime.view.phase
}

pub fn is_session_open(runtime: &OpencoderRuntime) -> bool {
    runtime.view.session_open
}

pub fn is_speaking(runtime: &OpencoderRuntime) -> bool {
    runtime.view.speaking
}

pub fn is_duplex_enabled(runtime: &OpencoderRuntime) -> bool {
    if runtime.view.session_open {
        runtime.view.duplex_enabled
    } else {
        settings::duplex_active(&runtime.settings)
    }
}

pub fn is_tts_playing(runtime: &OpencoderRuntime) -> bool {
    runtime.view.tts_playing
}

/// Lock-free packed audio energy telemetry for the active OpenCoder session:
/// returns live TTS playback envelope while speaking aloud without barge-in,
/// otherwise live microphone energy (`0` when idle).
pub fn audio_level_packed(runtime: &OpencoderRuntime) -> u64 {
    if runtime.view.phase == STATE_IDLE {
        return 0;
    }
    if runtime.view.tts_playing && !runtime.view.speaking {
        if let Some(ref echo) = runtime.echo_ref {
            let tts = echo_ref::echo_ref_level_packed(echo);
            if tts != 0 {
                return tts;
            }
        }
    }
    runtime
        .signals
        .as_ref()
        .map_or(0, |s| signals::audio_level(s))
}

pub fn turn_count(runtime: &OpencoderRuntime) -> u32 {
    runtime.view.turn_count
}

pub fn queued_count(runtime: &OpencoderRuntime) -> u32 {
    runtime.view.queued_count
}

pub fn barge_in_count(runtime: &OpencoderRuntime) -> u32 {
    runtime.view.barge_in_count
}

pub fn hotkey_label(runtime: &OpencoderRuntime) -> &str {
    runtime.settings.hotkey_label.to_str().unwrap_or("")
}

pub fn session_id(runtime: &OpencoderRuntime) -> &str {
    state::session_id(&runtime.view)
}

pub fn live_transcript(runtime: &OpencoderRuntime) -> &str {
    state::live_transcript(&runtime.view)
}

pub fn command_text(runtime: &OpencoderRuntime) -> &str {
    state::command_text(&runtime.view)
}

pub fn output_text(runtime: &OpencoderRuntime) -> &str {
    state::output_text(&runtime.view)
}

pub fn tts_text(runtime: &OpencoderRuntime) -> &str {
    state::tts_text(&runtime.view)
}

pub fn aec_mode(runtime: &OpencoderRuntime) -> &str {
    state::aec_mode(&runtime.view)
}

pub fn last_error(runtime: &OpencoderRuntime) -> &str {
    state::last_error(&runtime.view)
}

/// Exposes the active far-end echo reference buffer (for deterministic duplex tests).
#[cfg(test)]
pub(crate) fn echo_ref(runtime: &OpencoderRuntime) -> Option<Arc<EchoRefBuffer>> {
    runtime.echo_ref.as_ref().map(Arc::clone)
}

/// Enables/disables native host PCM capture (macOS `AVAudioEngine`).
pub fn set_host_capture(runtime: &mut OpencoderRuntime, enabled: bool) {
    runtime.host_capture_enabled = enabled;
}

pub fn uses_host_capture(runtime: &OpencoderRuntime, capture_command: &str) -> bool {
    runtime.host_capture_enabled && capture_command.trim() == "auto"
}

pub fn push_pcm(runtime: &OpencoderRuntime, bytes: &[u8]) -> bool {
    let guard = runtime.pcm_feed.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(feed) => pcm_stream::push(feed, bytes),
        None => false,
    }
}

pub fn host_capture_eof(runtime: &OpencoderRuntime, error: Option<&str>) {
    let mut guard = runtime.pcm_feed.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(feed) = guard.take() {
        match error {
            Some(msg) if !msg.is_empty() => pcm_stream::fail(&feed, msg.to_string()),
            _ => pcm_stream::close(&feed),
        }
    }
}

/// First `ctrl+k` press: activates a fresh continuous OpenCoder voice session.
pub fn start(runtime: &mut OpencoderRuntime, voice_settings: &VoiceSettings) -> u32 {
    if runtime.view.session_open {
        return runtime.view.phase;
    }
    if runtime.view.phase == STATE_ERROR {
        state::clear_view(&mut runtime.view);
        runtime.view.phase = STATE_IDLE;
    }
    if let Err(msg) = settings::preflight_check(&runtime.settings, voice_settings) {
        note_fatal_error(runtime, &msg);
        return runtime.view.phase;
    }

    reap_finished(runtime);
    stash_old_handles(runtime);
    close_pcm_feed(runtime);
    state::clear_view(&mut runtime.view);

    let signals = Arc::new(signals::new_signals());
    let shared_echo_ref = Arc::new(echo_ref::new_echo_ref(voice_settings.sample_rate));
    let (event_tx, event_rx) = mpsc::channel();
    let (utt_tx, utt_rx) = mpsc::channel();
    let host_reader = uses_host_capture(runtime, &voice_settings.capture_command)
        .then(|| open_pcm_reader(&runtime.pcm_feed));

    let cap_oc = runtime.settings.clone();
    let cap_voice = voice_settings.clone();
    let cap_sig = Arc::clone(&signals);
    let cap_ev = event_tx.clone();
    let cap_ref = Arc::clone(&shared_echo_ref);
    let cap_handle = match std::thread::Builder::new()
        .name("ior-oc-capture".to_string())
        .spawn(move || {
            capture_loop::run(
                &cap_oc,
                &cap_voice,
                &cap_sig,
                &cap_ev,
                utt_tx,
                host_reader,
                cap_ref,
            )
        }) {
        Ok(h) => h,
        Err(err) => {
            close_pcm_feed(runtime);
            note_fatal_error(runtime, &format!("opencoder capture spawn: {err}"));
            return runtime.view.phase;
        }
    };

    let exec_oc = runtime.settings.clone();
    let exec_voice = voice_settings.clone();
    let exec_sig = Arc::clone(&signals);
    let exec_ref = Arc::clone(&shared_echo_ref);
    let exec_handle = match std::thread::Builder::new()
        .name("ior-oc-exec".to_string())
        .spawn(move || {
            exec_loop::run(
                &exec_oc,
                &exec_voice,
                &exec_sig,
                &event_tx,
                utt_rx,
                exec_ref,
            )
        }) {
        Ok(h) => h,
        Err(err) => {
            signals::request_exit(&signals);
            close_pcm_feed(runtime);
            runtime.zombies.push(cap_handle);
            note_fatal_error(runtime, &format!("opencoder executor spawn: {err}"));
            return runtime.view.phase;
        }
    };

    let duplex_on = settings::duplex_active(&runtime.settings);
    runtime.signals = Some(signals);
    runtime.rx = Some(event_rx);
    runtime.capture_handle = Some(cap_handle);
    runtime.exec_handle = Some(exec_handle);
    runtime.echo_ref = Some(shared_echo_ref);
    runtime.view.session_open = true;
    runtime.view.duplex_enabled = duplex_on;
    runtime.view.phase = STATE_LISTENING;

    let hk = hotkey_label(runtime).to_string();
    let (title, body) = if duplex_on {
        (
            "OpenCoder 语音全双工已开启",
            format!("直接说话即可对话，播报时开口随时打断，再按 {hk} 退出"),
        )
    } else {
        (
            "OpenCoder 语音控制已开启",
            format!("直接说话即可执行，停顿自动提交，再按 {hk} 退出"),
        )
    };
    notify::send(runtime.settings.notify, title, &body, 3_500, false);
    runtime.view.phase
}

/// Second `ctrl+k` press: stops capture, kills any running `opencoder` / TTS
/// task, clears the OpenCoder session context, and returns cleanly to `STATE_IDLE`.
pub fn stop(runtime: &mut OpencoderRuntime) -> u32 {
    let was_open = runtime.view.session_open;
    if let Some(sig) = &runtime.signals {
        signals::request_exit(sig);
    }
    close_pcm_feed(runtime);
    stash_old_handles(runtime);
    runtime.rx = None;
    runtime.signals = None;
    runtime.echo_ref = None;
    runtime.view.session_open = false;
    state::clear_view(&mut runtime.view);
    runtime.view.phase = STATE_IDLE;
    if was_open {
        notify::send(
            runtime.settings.notify,
            "OpenCoder 语音控制已退出",
            "会话上下文已清理",
            2_500,
            false,
        );
    }
    STATE_IDLE
}

/// `Esc` inside OpenCoder mode: cancels only the active utterance, TTS playback,
/// or running `opencoder` turn while preserving the `Ctrl+K` session & `session_id`.
/// In fatal error state (session already closed), dismisses the error to idle.
pub fn cancel_turn(runtime: &mut OpencoderRuntime) -> bool {
    if runtime.view.phase == STATE_IDLE {
        return false;
    }
    if !runtime.view.session_open {
        state::clear_view(&mut runtime.view);
        runtime.view.phase = STATE_IDLE;
        return true;
    }
    if let Some(sig) = &runtime.signals {
        signals::cancel_current_turn(sig);
    }
    state::reset_turn_view(&mut runtime.view);
    true
}

/// `Enter` inside OpenCoder mode: immediately flushes active speech to ASR +
/// OpenCoder. Returns `true` only when speech was active (caller consumes key).
pub fn flush_utterance(runtime: &mut OpencoderRuntime) -> bool {
    if !runtime.view.session_open || !runtime.view.speaking {
        return false;
    }
    if let Some(sig) = &runtime.signals {
        signals::request_flush(sig);
        return true;
    }
    false
}

/// Drains worker events into the runtime's C-string display buffers.
/// Returns `true` when any visible state/text changed.
pub fn poll(runtime: &mut OpencoderRuntime) -> bool {
    reap_finished(runtime);
    let mut changed = false;
    while let Some(rx) = runtime.rx.as_ref() {
        match rx.try_recv() {
            Ok(OcEvent::FatalError(err)) => {
                stop_as_fatal(runtime, &err);
                changed = true;
                break;
            }
            Ok(ev) => {
                changed |= state::apply_event(&mut runtime.view, ev);
            }
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                if runtime.view.session_open {
                    stop_as_fatal(runtime, "opencoder worker exited unexpectedly");
                    changed = true;
                }
                break;
            }
        }
    }
    changed
}

fn stop_as_fatal(runtime: &mut OpencoderRuntime, msg: &str) {
    if let Some(sig) = &runtime.signals {
        signals::request_exit(sig);
    }
    close_pcm_feed(runtime);
    stash_old_handles(runtime);
    runtime.rx = None;
    runtime.signals = None;
    runtime.echo_ref = None;
    note_fatal_error(runtime, msg);
}

fn note_fatal_error(runtime: &mut OpencoderRuntime, msg: &str) {
    eprintln!("ior: opencoder: {msg}");
    notify::send(
        runtime.settings.notify,
        "OpenCoder 启动失败",
        msg,
        5_000,
        true,
    );
    state::mark_fatal_error(&mut runtime.view, msg);
}

fn stash_old_handles(runtime: &mut OpencoderRuntime) {
    if let Some(h) = runtime.capture_handle.take() {
        runtime.zombies.push(h);
    }
    if let Some(h) = runtime.exec_handle.take() {
        runtime.zombies.push(h);
    }
}

fn reap_finished(runtime: &mut OpencoderRuntime) {
    runtime.zombies.retain(|h| !h.is_finished());
}

fn open_pcm_reader(slot: &Mutex<Option<PcmFeed>>) -> PcmReader {
    let (feed, reader) = pcm_stream::channel();
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(prev) = guard.replace(feed) {
        pcm_stream::close(&prev);
    }
    reader
}

fn close_pcm_feed(runtime: &OpencoderRuntime) {
    let mut guard = runtime.pcm_feed.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(feed) = guard.take() {
        pcm_stream::close(&feed);
    }
}

impl Drop for OpencoderRuntime {
    fn drop(&mut self) {
        if let Some(sig) = &self.signals {
            signals::request_exit(sig);
        }
        close_pcm_feed(self);
        stash_old_handles(self);
        for h in self.zombies.drain(..) {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
#[path = "duplex_tests.rs"]
mod duplex_tests;
#[cfg(test)]
#[path = "e2e_tests.rs"]
mod e2e_tests;
#[cfg(test)]
#[path = "steer_tests.rs"]
mod steer_tests;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
