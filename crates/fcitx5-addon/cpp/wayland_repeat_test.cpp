// Unit tests for wayland_repeat.{h,cpp} (high-load stale/catch-up repeat guard).
#include "wayland_repeat.h"

#include <cstdlib>
#include <iostream>
#include <string>

namespace {

int gFailures = 0;

void expect(bool cond, const std::string& label, const std::string& detail) {
    if (!cond) {
        std::cerr << "[FAIL] " << label << ": " << detail << "\n";
        ++gFailures;
    }
}

void testNormalHoldAllowsRepeats() {
    ior::WaylandRepeatGuard g;
    constexpr uint32_t kKey = 22; // Backspace
    uint64_t t = 1'000'000;       // 1.0 s

    ior::recordKeyPressStart(g, kKey, t);
    ior::recordKeyPressEnd(g, kKey, t + 1'500); // 1.5 ms normal press

    // Healthy 50 ms heartbeats during 400 ms Wayfire repeat delay.
    for (int i = 1; i <= 7; ++i) {
        ior::recordRepeatHeartbeat(g, t + static_cast<uint64_t>(i) * 50'000);
    }

    // First repeat at 400 ms, then 40 Hz (25 ms) cadence.
    for (int i = 0; i < 6; ++i) {
        const uint64_t now = t + 400'000 + static_cast<uint64_t>(i) * 25'000;
        const auto d = ior::evaluateWaylandRepeat(g, kKey, now, false);
        expect(d == ior::RepeatDecision::Allow,
               "normal_hold_repeat_" + std::to_string(i),
               "healthy hold repeat must be allowed");
    }
}

void testStalledPressOneMsRescheduleDropped() {
    // Reproduces fcitx5 `waylandim` resetting `timeEvent_` to 1 ms when
    // `keyEvent(PRESS)` itself stalled past `repeatDelay` (400 ms).
    ior::WaylandRepeatGuard g;
    constexpr uint32_t kKey = 38; // 'a'
    constexpr uint64_t t0 = 5'000'000;

    ior::recordKeyPressStart(g, kKey, t0);
    ior::recordKeyPressEnd(g, kKey, t0 + 420'000); // stalled 420 ms in press

    // 1 ms later, waylandim's rescheduled repeat fires before RELEASE arrives.
    const auto d1 =
        ior::evaluateWaylandRepeat(g, kKey, t0 + 421'000, false);
    expect(d1 == ior::RepeatDecision::DropStale, "stalled_press_1ms_drop",
           "1 ms repeat after stalled press must be dropped");

    const auto d2 =
        ior::evaluateWaylandRepeat(g, kKey, t0 + 446'000, false);
    expect(d2 == ior::RepeatDecision::DropStale, "stalled_press_26ms_drop",
           "repeat still within min-first-after-press window must be dropped");
}

void testMainLoopFreezeCatchUpStormDropped() {
    // Reproduces fcitx5 `waylandim` advancing `timeEvent_` by `old_time + 25ms`
    // after a 500 ms main-loop stall under high CPU load, emitting a sub-ms
    // burst of synthetic repeats before `EventDispatcher` dispatches RELEASE.
    ior::WaylandRepeatGuard g;
    constexpr uint32_t kKey = 38;
    constexpr uint64_t t0 = 10'000'000;

    ior::recordKeyPressStart(g, kKey, t0);
    ior::recordKeyPressEnd(g, kKey, t0 + 1'000);
    ior::recordRepeatHeartbeat(g, t0 + 50'000);

    // Main loop stalls until t0 + 550 ms; timeEvent_ fires 6 catch-up repeats
    // 50 us apart before RELEASE is dispatched.
    for (int i = 0; i < 6; ++i) {
        const uint64_t now = t0 + 550'000 + static_cast<uint64_t>(i) * 50;
        const auto d = ior::evaluateWaylandRepeat(g, kKey, now, false);
        expect(d == ior::RepeatDecision::DropStale,
               "freeze_catchup_storm_" + std::to_string(i),
               "catch-up repeat burst after freeze must be dropped");
    }

    // If the user genuinely keeps holding after the 80 ms post-stall grace
    // window expires (and healthy heartbeats resume), repeats resume cleanly.
    ior::recordRepeatHeartbeat(g, t0 + 600'000);
    const auto resumed =
        ior::evaluateWaylandRepeat(g, kKey, t0 + 635'000, false);
    expect(resumed == ior::RepeatDecision::Allow, "resume_after_grace",
           "genuine sustained hold must resume after post-stall grace");
}

void testHeartbeatDetectedFreezeAlsoProtectsImmediateRepeat() {
    // Even if our 50 ms heartbeat ran BEFORE `timeEvent_` on wake from freeze,
    // `lastStallWakeUsec` still shields the immediately following repeat.
    ior::WaylandRepeatGuard g;
    constexpr uint32_t kKey = 57; // Space
    constexpr uint64_t t0 = 20'000'000;

    ior::recordKeyPressStart(g, kKey, t0);
    ior::recordKeyPressEnd(g, kKey, t0 + 1'000);
    ior::recordRepeatHeartbeat(g, t0 + 50'000);
    // Stall of 450 ms detected by heartbeat first.
    ior::recordRepeatHeartbeat(g, t0 + 500'000);

    const auto d = ior::evaluateWaylandRepeat(g, kKey, t0 + 500'100, false);
    expect(d == ior::RepeatDecision::DropStale, "heartbeat_stall_shields_repeat",
           "repeat immediately after heartbeat stall wakeup must be dropped");
}

void testPendingWaylandSocketInputDropsRepeatAndArmsIoGrace() {
    ior::WaylandRepeatGuard g;
    constexpr uint32_t kKey = 38;
    constexpr uint64_t t0 = 30'000'000;

    ior::recordKeyPressStart(g, kKey, t0);
    ior::recordKeyPressEnd(g, kKey, t0 + 1'000);
    for (int i = 1; i <= 7; ++i) {
        ior::recordRepeatHeartbeat(g, t0 + static_cast<uint64_t>(i) * 50'000);
    }

    // Socket has unread bytes (e.g. grab.key(RELEASE) unread by reader thread).
    const auto d1 = ior::evaluateWaylandRepeat(g, kKey, t0 + 400'000, true);
    expect(d1 == ior::RepeatDecision::DropStale, "pollin_drops_repeat",
           "unread Wayland socket input must drop repeat");

    // 200 us later, reader thread drained socket into default_queue (POLLIN=0)
    // but EventDispatcher hasn't dispatched RELEASE yet -> IO grace drops it.
    const auto d2 = ior::evaluateWaylandRepeat(g, kKey, t0 + 400'200, false);
    expect(d2 == ior::RepeatDecision::DropStale, "io_grace_drops_followup",
           "repeat inside pending-IO grace window must be dropped");

    // After the 30 ms IO grace window, a genuine hold resumes cleanly.
    const auto d3 = ior::evaluateWaylandRepeat(g, kKey, t0 + 435'000, false);
    expect(d3 == ior::RepeatDecision::Allow, "resumes_after_io_grace",
           "genuine hold must resume after IO grace expires");
}

void testSubIntervalBurstBlockedWithoutFreeze() {
    ior::WaylandRepeatGuard g;
    constexpr uint32_t kKey = 22;
    constexpr uint64_t t0 = 40'000'000;

    ior::recordKeyPressStart(g, kKey, t0);
    ior::recordKeyPressEnd(g, kKey, t0 + 1'000);
    for (int i = 1; i <= 7; ++i) {
        ior::recordRepeatHeartbeat(g, t0 + static_cast<uint64_t>(i) * 50'000);
    }

    expect(ior::evaluateWaylandRepeat(g, kKey, t0 + 400'000, false) ==
               ior::RepeatDecision::Allow,
           "first_valid_repeat", "first repeat allowed");
    expect(ior::evaluateWaylandRepeat(g, kKey, t0 + 402'000, false) ==
               ior::RepeatDecision::DropStale,
           "burst_2ms_blocked", "2 ms catch-up spacing must be dropped");
    expect(ior::evaluateWaylandRepeat(g, kKey, t0 + 425'000, false) ==
               ior::RepeatDecision::Allow,
           "normal_25ms_allowed", "normal 25 ms spacing allowed");
}

void testReleaseAndResetClearState() {
    ior::WaylandRepeatGuard g;
    ior::recordKeyPressStart(g, 38, 1'000);
    expect(!ior::recordKeyRelease(g, 39), "other_key_release_keeps_active",
           "releasing another key must keep active key tracked");
    expect(g.active && g.activeKeyId == 38, "still_active", "key 38 active");
    expect(ior::recordKeyRelease(g, 38), "active_release_disarms",
           "releasing active key must request heartbeat disarm");
    expect(!g.active, "cleared_on_release", "active cleared");

    ior::recordKeyPressStart(g, 40, 2'000);
    ior::resetRepeatGuard(g);
    expect(!g.active && g.activeKeyId == 0 && g.lastStallWakeUsec == 0,
           "reset_clears_all", "reset must clear all fields");
}

} // namespace

int main() {
    testNormalHoldAllowsRepeats();
    testStalledPressOneMsRescheduleDropped();
    testMainLoopFreezeCatchUpStormDropped();
    testHeartbeatDetectedFreezeAlsoProtectsImmediateRepeat();
    testPendingWaylandSocketInputDropsRepeatAndArmsIoGrace();
    testSubIntervalBurstBlockedWithoutFreeze();
    testReleaseAndResetClearState();
    if (gFailures != 0) {
        std::cerr << gFailures << " test(s) failed\n";
        return EXIT_FAILURE;
    }
    std::cout << "wayland_repeat_test: all checks passed\n";
    return EXIT_SUCCESS;
}
