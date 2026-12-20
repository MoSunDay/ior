//! Pure-Rust high-load stale/catch-up key-repeat guard for Wayland IME grabs.
//!
//! Direct port of the battle-tested `crates/fcitx5-addon/cpp/wayland_repeat.cpp`
//! heuristics: drops synthetic software repeats emitted during main-loop stalls,
//! pending Wayland socket I/O (where a real key-release may already be queued),
//! or sub-12ms catch-up storms.

use std::sync::OnceLock;
use std::time::Instant;

/// Active-key heartbeat cadence while a non-modifier key is held (50 ms).
pub const REPEAT_HEARTBEAT_INTERVAL_USEC: u64 = 50_000;
/// Main-loop stall threshold between consecutive heartbeats (150 ms).
pub const REPEAT_STALL_GAP_USEC: u64 = 150_000;
/// Grace window after a main-loop stall wakeup before resuming repeats (80 ms).
pub const REPEAT_POST_STALL_GRACE_USEC: u64 = 80_000;
/// Grace window after seeing unread Wayland socket bytes (30 ms).
pub const REPEAT_PENDING_IO_GRACE_USEC: u64 = 30_000;
/// Minimum delay after initial key press finishes before trusting first repeat (100 ms).
pub const REPEAT_MIN_FIRST_AFTER_PRESS_USEC: u64 = 100_000;
/// Minimum spacing between two accepted repeats (12 ms, ~80 Hz ceiling).
pub const REPEAT_MIN_INTERVAL_USEC: u64 = 12_000;

/// Verdict for an incoming synthetic repeat event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatDecision {
    Allow,
    DropStale,
}

/// Per-connection repeat guard state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WaylandRepeatGuard {
    pub active: bool,
    pub active_key_id: u32,
    pub press_start_usec: u64,
    pub press_end_usec: u64,
    pub last_beat_usec: u64,
    pub last_stall_wake_usec: u64,
    pub last_pending_io_usec: u64,
    pub last_repeat_usec: u64,
}

/// Process-local monotonic clock in microseconds (never jumps backward).
pub fn monotonic_now_usec() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let base = ORIGIN.get_or_init(Instant::now);
    base.elapsed().as_micros() as u64
}

/// Records the start of a real (non-repeat) key press.
pub fn record_key_press_start(guard: &mut WaylandRepeatGuard, key_id: u32, now_usec: u64) {
    *guard = WaylandRepeatGuard {
        active: true,
        active_key_id: key_id,
        press_start_usec: now_usec,
        press_end_usec: now_usec,
        last_beat_usec: now_usec,
        ..WaylandRepeatGuard::default()
    };
}

/// Records completion of a real key press; marks a stall if press took >= 150 ms.
pub fn record_key_press_end(guard: &mut WaylandRepeatGuard, key_id: u32, now_usec: u64) {
    if !guard.active || guard.active_key_id != key_id {
        return;
    }
    guard.press_end_usec = now_usec;
    guard.last_beat_usec = now_usec;
    if elapsed_at_least(now_usec, guard.press_start_usec, REPEAT_STALL_GAP_USEC) {
        guard.last_stall_wake_usec = now_usec;
    }
}

/// Updates the active-key heartbeat and flags a main-loop stall if gap >= 150 ms.
pub fn record_repeat_heartbeat(guard: &mut WaylandRepeatGuard, now_usec: u64) {
    if !guard.active {
        return;
    }
    if guard.last_beat_usec != 0
        && elapsed_at_least(now_usec, guard.last_beat_usec, REPEAT_STALL_GAP_USEC)
    {
        guard.last_stall_wake_usec = now_usec;
    }
    guard.last_beat_usec = now_usec;
}

/// Evaluates whether a synthetic repeat should be allowed or dropped as stale.
pub fn evaluate_wayland_repeat(
    guard: &mut WaylandRepeatGuard,
    key_id: u32,
    now_usec: u64,
    has_pending_socket_input: bool,
) -> RepeatDecision {
    if guard.active
        && guard.last_beat_usec != 0
        && elapsed_at_least(now_usec, guard.last_beat_usec, REPEAT_STALL_GAP_USEC)
    {
        guard.last_stall_wake_usec = now_usec;
        guard.last_beat_usec = now_usec;
    }

    if has_pending_socket_input {
        guard.last_pending_io_usec = now_usec;
        return RepeatDecision::DropStale;
    }

    if guard.last_pending_io_usec != 0
        && elapsed_less_than(
            now_usec,
            guard.last_pending_io_usec,
            REPEAT_PENDING_IO_GRACE_USEC,
        )
    {
        return RepeatDecision::DropStale;
    }

    if guard.active
        && guard.active_key_id == key_id
        && elapsed_less_than(
            now_usec,
            guard.press_end_usec,
            REPEAT_MIN_FIRST_AFTER_PRESS_USEC,
        )
    {
        return RepeatDecision::DropStale;
    }

    if guard.last_stall_wake_usec != 0
        && elapsed_less_than(
            now_usec,
            guard.last_stall_wake_usec,
            REPEAT_POST_STALL_GRACE_USEC,
        )
    {
        return RepeatDecision::DropStale;
    }

    if guard.last_repeat_usec != 0
        && elapsed_less_than(now_usec, guard.last_repeat_usec, REPEAT_MIN_INTERVAL_USEC)
    {
        return RepeatDecision::DropStale;
    }

    guard.last_beat_usec = now_usec;
    guard.last_repeat_usec = now_usec;
    RepeatDecision::Allow
}

/// Records key release; returns `true` when no tracked key remains active.
pub fn record_key_release(guard: &mut WaylandRepeatGuard, key_id: u32) -> bool {
    if guard.active && guard.active_key_id == key_id {
        *guard = WaylandRepeatGuard::default();
        return true;
    }
    !guard.active
}

/// Resets all repeat guard tracking (focus loss / IC reset).
pub fn reset_repeat_guard(guard: &mut WaylandRepeatGuard) {
    *guard = WaylandRepeatGuard::default();
}

fn elapsed_at_least(now: u64, then: u64, threshold: u64) -> bool {
    now >= then && (now - then) >= threshold
}

fn elapsed_less_than(now: u64, then: u64, threshold: u64) -> bool {
    now >= then && (now - then) < threshold
}
