//! Cross-thread signals and worker-to-runtime event types for OpenCoder mode.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// One captured spoken utterance handed from capture thread to executor thread.
#[derive(Debug, Clone)]
pub struct Utterance {
    /// Generation counter when captured; dropped if `Esc` bumped `turn_gen`.
    pub gen: u64,
    /// Raw s16le mono PCM bytes (WAV header stripped).
    pub pcm: Vec<u8>,
}

/// Worker-to-runtime messages drained by [`super::poll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcEvent {
    /// Speech onset/offset detected by VAD while session is active.
    Speaking(bool),
    /// Provisional live ASR transcript while speaking the current utterance.
    LiveTranscript(String),
    /// Queued pending utterance count changed.
    QueuedChanged(u32),
    /// Final ASR started for a segmented utterance.
    Transcribing { queued: u32 },
    /// Dispatched transcribed command to `opencoder run`.
    Running {
        turn: u32,
        command: String,
        queued: u32,
    },
    /// Mid-run supplementary utterance forcefully steering the running turn.
    Steering { command: String },
    /// Tool activity line from `opencoder` stderr while running.
    RunProgress(String),
    /// Streaming stdout reply chunk accumulated so far.
    RunOutput(String),
    /// Turn completed successfully (exit 0).
    TurnDone {
        turn: u32,
        session_id: String,
        command: String,
        reply: String,
    },
    /// Current turn cancelled by `Esc` (session context stays alive).
    TurnCancelled,
    /// Turn failed (ASR or non-zero `opencoder` exit); session stays alive.
    TurnError {
        turn: u32,
        command: String,
        error: String,
    },
    /// Returned to idle listening (e.g. blank ASR transcript discarded).
    IdleListening,
    /// Unrecoverable session error (e.g. audio recorder failed to open).
    FatalError(String),
}

/// Lock-free cross-thread control flags shared by capture, ASR, and exec threads.
pub struct OcSignals {
    exited: AtomicBool,
    turn_gen: AtomicU64,
    steer_seq: AtomicU64,
    running: AtomicBool,
    flush_requested: AtomicBool,
    queued: AtomicU32,
}

/// Initializes a fresh signal bundle for one `Ctrl+K` OpenCoder session.
pub fn new_signals() -> OcSignals {
    OcSignals {
        exited: AtomicBool::new(false),
        turn_gen: AtomicU64::new(0),
        steer_seq: AtomicU64::new(0),
        running: AtomicBool::new(false),
        flush_requested: AtomicBool::new(false),
        queued: AtomicU32::new(0),
    }
}

/// Signals full session exit (`Ctrl+K` or `Drop`).
pub fn request_exit(s: &OcSignals) {
    s.exited.store(true, Ordering::Release);
    s.turn_gen.fetch_add(1, Ordering::AcqRel);
}

pub fn is_exited(s: &OcSignals) -> bool {
    s.exited.load(Ordering::Acquire)
}

/// Increments the turn generation (`Esc`) to cancel active speech/ASR/command.
pub fn cancel_current_turn(s: &OcSignals) -> u64 {
    s.flush_requested.store(false, Ordering::Release);
    s.queued.store(0, Ordering::Release);
    s.turn_gen.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn turn_gen(s: &OcSignals) -> u64 {
    s.turn_gen.load(Ordering::Acquire)
}

/// Marks whether `opencoder run` is actively executing a turn.
pub fn set_running(s: &OcSignals, active: bool) {
    s.running.store(active, Ordering::Release);
}

pub fn is_running(s: &OcSignals) -> bool {
    s.running.load(Ordering::Acquire)
}

/// Signals a preemptive `steer` interrupt to redirect a currently running turn.
pub fn request_steer(s: &OcSignals) -> u64 {
    s.steer_seq.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn steer_seq(s: &OcSignals) -> u64 {
    s.steer_seq.load(Ordering::Acquire)
}

/// Requests immediate VAD flush of currently spoken audio (`Enter`).
pub fn request_flush(s: &OcSignals) {
    s.flush_requested.store(true, Ordering::Release);
}

pub fn take_flush(s: &OcSignals) -> bool {
    s.flush_requested.swap(false, Ordering::AcqRel)
}

pub fn inc_queued(s: &OcSignals) -> u32 {
    s.queued.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn dec_queued(s: &OcSignals) -> u32 {
    let mut cur = s.queued.load(Ordering::Acquire);
    while cur > 0 {
        match s
            .queued
            .compare_exchange_weak(cur, cur - 1, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => return cur - 1,
            Err(next) => cur = next,
        }
    }
    0
}

pub fn queued(s: &OcSignals) -> u32 {
    s.queued.load(Ordering::Acquire)
}
