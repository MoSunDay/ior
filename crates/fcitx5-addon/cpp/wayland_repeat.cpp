// High-load stale/catch-up key-repeat guard for fcitx5 Wayland (`wayland_v2`).
#include "wayland_repeat.h"

namespace ior {
namespace {

bool elapsedAtLeast(uint64_t nowUsec, uint64_t thenUsec, uint64_t threshold) {
    return nowUsec >= thenUsec && (nowUsec - thenUsec) >= threshold;
}

bool elapsedLessThan(uint64_t nowUsec, uint64_t thenUsec, uint64_t threshold) {
    return nowUsec >= thenUsec && (nowUsec - thenUsec) < threshold;
}

} // namespace

void recordKeyPressStart(WaylandRepeatGuard& guard, uint32_t keyId,
                         uint64_t nowUsec) {
    guard = WaylandRepeatGuard{};
    guard.active = true;
    guard.activeKeyId = keyId;
    guard.pressStartUsec = nowUsec;
    guard.pressEndUsec = nowUsec;
    guard.lastBeatUsec = nowUsec;
}

void recordKeyPressEnd(WaylandRepeatGuard& guard, uint32_t keyId,
                       uint64_t nowUsec) {
    if (!guard.active || guard.activeKeyId != keyId) {
        return;
    }
    guard.pressEndUsec = nowUsec;
    guard.lastBeatUsec = nowUsec;
    if (elapsedAtLeast(nowUsec, guard.pressStartUsec, kRepeatStallGapUsec)) {
        guard.lastStallWakeUsec = nowUsec;
    }
}

void recordRepeatHeartbeat(WaylandRepeatGuard& guard, uint64_t nowUsec) {
    if (!guard.active) {
        return;
    }
    if (guard.lastBeatUsec != 0 &&
        elapsedAtLeast(nowUsec, guard.lastBeatUsec, kRepeatStallGapUsec)) {
        guard.lastStallWakeUsec = nowUsec;
    }
    guard.lastBeatUsec = nowUsec;
}

RepeatDecision evaluateWaylandRepeat(WaylandRepeatGuard& guard, uint32_t keyId,
                                     uint64_t nowUsec,
                                     bool hasPendingWaylandSocketInput) {
    // Detect a main-loop freeze even if `waylandim`'s repeat timer fired
    // before our 50 ms heartbeat ran in the same epoll wakeup.
    if (guard.active && guard.lastBeatUsec != 0 &&
        elapsedAtLeast(nowUsec, guard.lastBeatUsec, kRepeatStallGapUsec)) {
        guard.lastStallWakeUsec = nowUsec;
        guard.lastBeatUsec = nowUsec;
    }

    if (hasPendingWaylandSocketInput) {
        guard.lastPendingIoUsec = nowUsec;
        return RepeatDecision::DropStale;
    }

    if (guard.lastPendingIoUsec != 0 &&
        elapsedLessThan(nowUsec, guard.lastPendingIoUsec,
                        kRepeatPendingIoGraceUsec)) {
        return RepeatDecision::DropStale;
    }

    if (guard.active && guard.activeKeyId == keyId &&
        elapsedLessThan(nowUsec, guard.pressEndUsec,
                        kRepeatMinFirstAfterPressUsec)) {
        return RepeatDecision::DropStale;
    }

    if (guard.lastStallWakeUsec != 0 &&
        elapsedLessThan(nowUsec, guard.lastStallWakeUsec,
                        kRepeatPostStallGraceUsec)) {
        return RepeatDecision::DropStale;
    }

    if (guard.lastRepeatUsec != 0 &&
        elapsedLessThan(nowUsec, guard.lastRepeatUsec,
                        kRepeatMinIntervalUsec)) {
        return RepeatDecision::DropStale;
    }

    guard.lastBeatUsec = nowUsec;
    guard.lastRepeatUsec = nowUsec;
    return RepeatDecision::Allow;
}

bool recordKeyRelease(WaylandRepeatGuard& guard, uint32_t keyId) {
    if (guard.active && guard.activeKeyId == keyId) {
        guard = WaylandRepeatGuard{};
        return true;
    }
    return !guard.active;
}

void resetRepeatGuard(WaylandRepeatGuard& guard) {
    guard = WaylandRepeatGuard{};
}

} // namespace ior
