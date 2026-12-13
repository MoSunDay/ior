// Unit tests for wayland_commit.{h,cpp} (UTF-8 chunking & null-safe lifecycle).
#include "wayland_commit.h"

#include <cstdlib>
#include <iostream>
#include <string>
#include <string_view>

namespace {

int gFailures = 0;

void expect(bool cond, const std::string& label, const std::string& detail) {
    if (!cond) {
        std::cerr << "[FAIL] " << label << ": " << detail << "\n";
        ++gFailures;
    }
}

bool isUtf8Boundary(std::string_view s, size_t idx) {
    if (idx == 0 || idx >= s.size()) {
        return true;
    }
    return (static_cast<unsigned char>(s[idx]) & 0xC0u) != 0x80u;
}

void testEmptyAndSmallInputs() {
    const auto [e1, e2] = ior::splitUtf8CommitChunk("", 16);
    expect(e1.empty() && e2.empty(), "empty_input", "expected empty pair");

    const auto [s1, s2] = ior::splitUtf8CommitChunk("你好", 16);
    expect(s1 == "你好" && s2.empty(), "short_utf8",
           std::string(s1) + "|" + std::string(s2));

    const auto [z1, z2] = ior::splitUtf8CommitChunk("你好", 0);
    expect(z1 == "你好" && z2.empty(), "zero_limit",
           std::string(z1) + "|" + std::string(z2));
}

void testCjkAndEmojiBoundaries() {
    // Each CJK char is 3 bytes; "你好世界" is 12 bytes.
    const std::string cjk = "你好世界";
    for (size_t limit = 1; limit <= 12; ++limit) {
        const auto [head, tail] = ior::splitUtf8CommitChunk(cjk, limit);
        expect(!head.empty(), "cjk_nonempty_" + std::to_string(limit),
               "head must not be empty");
        expect(std::string(head) + std::string(tail) == cjk,
               "cjk_reassemble_" + std::to_string(limit),
               std::string(head) + "|" + std::string(tail));
        expect(isUtf8Boundary(cjk, head.size()),
               "cjk_boundary_" + std::to_string(limit),
               std::to_string(head.size()));
        if (limit >= 3) {
            expect(head.size() <= limit, "cjk_limit_" + std::to_string(limit),
                   std::to_string(head.size()));
        } else {
            // Single 3-byte codepoint must not be split or loop infinitely.
            expect(head == "你", "cjk_single_cp_" + std::to_string(limit),
                   std::string(head));
        }
    }

    // 4-byte emoji + ASCII + CJK.
    const std::string emoji = "😀a中🚀";
    for (size_t limit = 1; limit <= emoji.size(); ++limit) {
        const auto [head, tail] = ior::splitUtf8CommitChunk(emoji, limit);
        expect(!head.empty(), "emoji_nonempty_" + std::to_string(limit),
               "head must not be empty");
        expect(std::string(head) + std::string(tail) == emoji,
               "emoji_reassemble_" + std::to_string(limit),
               std::string(head) + "|" + std::string(tail));
        expect(isUtf8Boundary(emoji, head.size()),
               "emoji_boundary_" + std::to_string(limit),
               std::to_string(head.size()));
    }
}

void testMultiChunkVoicePayload() {
    std::string payload;
    for (int i = 0; i < 600; ++i) {
        payload += "语音测试a😀"; // 12 + 1 + 4 = 17 bytes -> 10,200 bytes total
    }
    std::string rebuilt;
    std::string_view rest = payload;
    size_t chunks = 0;
    while (!rest.empty()) {
        const auto [chunk, next] = ior::splitUtf8CommitChunk(
            rest, ior::kMaxWaylandCommitChunkBytes);
        expect(!chunk.empty(), "chunk_nonempty", std::to_string(chunks));
        expect(chunk.size() <= ior::kMaxWaylandCommitChunkBytes,
               "chunk_size_cap", std::to_string(chunk.size()));
        expect(isUtf8Boundary(rest, chunk.size()), "chunk_utf8_boundary",
               std::to_string(chunk.size()));
        rebuilt.append(chunk);
        rest = next;
        ++chunks;
    }
    expect(rebuilt == payload, "multi_chunk_exact_reassembly",
           std::to_string(rebuilt.size()) + " vs " +
               std::to_string(payload.size()));
    expect(chunks == 5, "multi_chunk_count", std::to_string(chunks));
}

void testRealWaylandImStateEventFilter() {
    // Non-wayland_v2 frontends are ignored.
    expect(!ior::isRealWaylandImStateEvent("xcb", "", false, false),
           "ignore_xcb", "xcb must not bump wayland epoch");
    expect(!ior::isRealWaylandImStateEvent("ibus", "", true, false),
           "ignore_ibus", "ibus must not bump wayland epoch");

    // VirtualInputContext updates (e.g. foreign-toplevel title/focus refresh
    // in Wayfire) carry non-empty `program` and must NEVER bump stateEpoch.
    expect(!ior::isRealWaylandImStateEvent("wayland_v2", "foot", true, false),
           "ignore_virtual_ic_focused",
           "VirtualInputContext update must not trigger false commit retry");
    expect(!ior::isRealWaylandImStateEvent("wayland_v2", "firefox", false, true),
           "ignore_virtual_ic_unfocused",
           "unfocused VirtualInputContext must not bump stateEpoch");

    // Real WaylandIMInputContextV2 has empty `program` and is not the focused
    // IC when VirtualInputContextManager is active.
    expect(ior::isRealWaylandImStateEvent("wayland_v2", "", false, false),
           "accept_real_ic_with_virtual_active",
           "real WaylandIMInputContextV2 must advance epoch");
    expect(ior::isRealWaylandImStateEvent("wayland_v2", "", false, true),
           "accept_real_ic_unfocused_even_when_known",
           "unfocused real IC must advance epoch");

    // Empty-app_id VirtualInputContext (focused while a distinct real IC is
    // known in the same FocusGroup) must also be ignored.
    expect(!ior::isRealWaylandImStateEvent("wayland_v2", "", true, true),
           "ignore_empty_appid_virtual_ic",
           "empty-app_id VirtualInputContext must not trigger false retry");

    // Compositors without foreign-toplevel have only the real IC (focused,
    // empty program, no distinct real IC).
    expect(ior::isRealWaylandImStateEvent("wayland_v2", "", true, false),
           "accept_single_real_ic_compositor",
           "compositor without VirtualInputContext must advance epoch");
}

void testRetryEligibilityAndBounds() {
    // Flush EAGAIN / split packet: NEVER retry even if epoch advanced.
    expect(!ior::shouldRetryWaylandCommit(false, 10, 11, 0),
           "ineligible_blocks_retry",
           "non-atomic flush must never retry and duplicate text");

    // Epoch unchanged: commit succeeded, NEVER retry.
    expect(!ior::shouldRetryWaylandCommit(true, 10, 10, 0),
           "same_epoch_no_retry",
           "unchanged epoch proves commit was delivered");

    // Atomic flush + epoch advanced + under retry cap: retry allowed.
    expect(ior::shouldRetryWaylandCommit(true, 10, 11, 0),
           "eligible_epoch_changed_retries",
           "proven serial mismatch must retry");
    expect(ior::shouldRetryWaylandCommit(true, 10, 11,
                                         ior::kMaxWaylandCommitRetries - 1),
           "retry_below_cap", "retries below cap allowed");

    // Cap reached: stop retrying.
    expect(!ior::shouldRetryWaylandCommit(true, 10, 11,
                                          ior::kMaxWaylandCommitRetries),
           "retry_at_cap_stops", "retries at cap must stop");
}

void testNullSafeLifecycle() {
    ior::WaylandCommitState state;
    ior::initWaylandCommit(state, nullptr);
    ior::cancelWaylandCommit(state, nullptr);
    ior::destroyWaylandCommit(state);
    expect(state.displays.empty() && state.queue.empty() &&
               state.stateEpochs.empty() && state.realInputContexts.empty() &&
               state.inFlight.syncCb == nullptr,
           "null_lifecycle_clean", "state should remain clean");
}

} // namespace

int main() {
    testEmptyAndSmallInputs();
    testCjkAndEmojiBoundaries();
    testMultiChunkVoicePayload();
    testRealWaylandImStateEventFilter();
    testRetryEligibilityAndBounds();
    testNullSafeLifecycle();
    if (gFailures != 0) {
        std::cerr << gFailures << " test(s) failed\n";
        return EXIT_FAILURE;
    }
    std::cout << "wayland_commit_test: all checks passed\n";
    return EXIT_SUCCESS;
}
