// High-load stale/catch-up key-repeat guard for fcitx5 Wayland (`wayland_v2`).
//
// Under `zwp_input_method_keyboard_grab_v2`, fcitx5's `waylandim` runs a
// software repeat timer (`timeEvent_`) that:
//   1. Resets itself to 1 ms whenever `keyEvent(PRESS)` stalls past
//      `repeatDelay`, firing before `WaylandEventReader` can dispatch the
//      matching `grab.key(RELEASE)` already waiting on the socket.
//   2. Advances by `old_time + 1_000_000 / repeatRate` (rather than `now +`),
//      so after any main-loop stall under high CPU/I/O load it emits a
//      sub-millisecond catch-up storm of synthetic `KeyState::Repeat` events.
//
// Pure structs + free functions (no classes) so every timing rule can be
// verified deterministically without a live compositor.
#ifndef FCITX5_IOR_WAYLAND_REPEAT_H_
#define FCITX5_IOR_WAYLAND_REPEAT_H_

#include <cstdint>

namespace ior {

// Heartbeat cadence while a non-modifier key is physically held (zero wakeups
// while idle).
constexpr uint64_t kRepeatHeartbeatIntervalUsec = 50'000;

// Gap between consecutive heartbeats (or from last beat to a repeat firing)
// that proves the main event loop stalled under load.
constexpr uint64_t kRepeatStallGapUsec = 150'000;

// Grace window after a main-loop stall wakeup so `WaylandEventReader` and
// `EventDispatcher` can deliver any pending `grab.key(RELEASE)` before repeats
// are allowed to resume.
constexpr uint64_t kRepeatPostStallGraceUsec = 80'000;

// Short grace window after observing unread Wayland socket bytes (`POLLIN`) so
// a catch-up repeat cannot slip in between `wl_display_read_events()` draining
// the socket and `EventDispatcher` dispatching the queued `grab.key(RELEASE)`.
constexpr uint64_t kRepeatPendingIoGraceUsec = 30'000;

// Minimum delay after `keyEvent(PRESS)` finishes before the first synthetic
// repeat is trusted (catches `waylandim`'s 1 ms reschedule after a slow press).
constexpr uint64_t kRepeatMinFirstAfterPressUsec = 100'000;

// Minimum monotonic spacing between two accepted repeats (catches `waylandim`'s
// `old_time + period` sub-millisecond catch-up storm while allowing up to
// ~80 Hz legitimate repeat rates).
constexpr uint64_t kRepeatMinIntervalUsec = 12'000;

enum class RepeatDecision : uint8_t {
    Allow = 0,
    DropStale = 1,
};

struct WaylandRepeatGuard {
    bool active = false;
    uint32_t activeKeyId = 0;
    uint64_t pressStartUsec = 0;
    uint64_t pressEndUsec = 0;
    uint64_t lastBeatUsec = 0;
    uint64_t lastStallWakeUsec = 0;
    uint64_t lastPendingIoUsec = 0;
    uint64_t lastRepeatUsec = 0;
};

// Records the start of a real (non-repeat) key press.
void recordKeyPressStart(WaylandRepeatGuard& guard, uint32_t keyId,
                         uint64_t nowUsec);

// Records the completion of a real (non-repeat) key press; marks a stall if
// handling the press itself took `>= kRepeatStallGapUsec`.
void recordKeyPressEnd(WaylandRepeatGuard& guard, uint32_t keyId,
                       uint64_t nowUsec);

// Updates the active-key heartbeat and notes if the event loop stalled.
void recordRepeatHeartbeat(WaylandRepeatGuard& guard, uint64_t nowUsec);

// Evaluates an incoming `KeyState::Repeat` press on `wayland_v2`.
RepeatDecision evaluateWaylandRepeat(WaylandRepeatGuard& guard, uint32_t keyId,
                                     uint64_t nowUsec,
                                     bool hasPendingWaylandSocketInput);

// Records a key release; returns true when no tracked key remains held so the
// host can disarm the heartbeat timer.
bool recordKeyRelease(WaylandRepeatGuard& guard, uint32_t keyId);

// Clears all tracking state (called on focus loss / reset).
void resetRepeatGuard(WaylandRepeatGuard& guard);

} // namespace ior

#endif // FCITX5_IOR_WAYLAND_REPEAT_H_
