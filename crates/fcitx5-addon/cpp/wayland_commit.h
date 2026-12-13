// Reliable Wayland (`zwp_input_method_v2`) commit delivery for fcitx5-ior.
//
// wlroots' `wlr_input_method_v2` silently discards `commit(serial)` whenever
// `serial != current_serial` (for example when a focused client sends an
// asynchronous `zwp_text_input_v3.set_cursor_rectangle + commit` right as the
// user selects a candidate). Because a Wayland connection is strictly FIFO,
// flushing `[commit_string, commit(S), wl_display.sync(cb)]` in one atomic
// write lets `cb.done` prove exact delivery: if and only if an `im.done` state
// update arrived before `cb.done`, `commit(S)` was dropped and is retried once
// `waylandim` has advanced `serial_`.
#ifndef FCITX5_IOR_WAYLAND_COMMIT_H_
#define FCITX5_IOR_WAYLAND_COMMIT_H_

#include <fcitx-utils/handlertable.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>

#include <cstddef>
#include <cstdint>
#include <deque>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <utility>

struct wl_callback;
struct wl_display;

namespace fcitx {
class FocusGroup;
class Instance;
} // namespace fcitx

namespace ior {

// Maximum UTF-8 payload per atomic `[commit_string, commit, sync]` packet so
// the entire sequence always fits inside libwayland's 4096-byte output buffer
// and reaches the compositor in a single `sendmsg()`.
constexpr size_t kMaxWaylandCommitChunkBytes = 2048;

// Upper bound on serial-mismatch retries for one chunk.
constexpr uint32_t kMaxWaylandCommitRetries = 12;

struct WaylandInFlightCommit {
    fcitx::TrackableObjectReference<fcitx::InputContext> ic;
    fcitx::FocusGroup* focusGroup = nullptr;
    wl_display* display = nullptr;
    wl_callback* syncCb = nullptr;
    std::string chunk;
    uint64_t epochAtSend = 0;
    uint32_t retries = 0;
    bool retryEligible = false;
};

struct WaylandCommitState {
    std::unordered_map<fcitx::FocusGroup*, wl_display*> displays;
    std::unique_ptr<fcitx::HandlerTableEntryBase> createdEntry;
    std::unique_ptr<fcitx::HandlerTableEntryBase> closedEntry;
    std::unique_ptr<fcitx::HandlerTableEntryBase> surroundingWatcher;
    std::unique_ptr<fcitx::HandlerTableEntryBase> capabilityWatcher;
    std::optional<bool> wayfireFocusCommitGuard;
    std::unordered_map<fcitx::FocusGroup*, uint64_t> stateEpochs;
    std::unordered_map<fcitx::FocusGroup*,
                       fcitx::TrackableObjectReference<fcitx::InputContext>>
        realInputContexts;
    WaylandInFlightCommit inFlight;
    std::deque<
        std::pair<fcitx::TrackableObjectReference<fcitx::InputContext>,
                  std::string>>
        queue;
};

// Pure helper: splits the leading UTF-8-safe prefix of `text` up to `maxBytes`.
std::pair<std::string_view, std::string_view>
splitUtf8CommitChunk(std::string_view text, size_t maxBytes);

// Pure helper: returns true iff a `SurroundingTextUpdated`/`CapabilityChanged`
// event originates from the real `WaylandIMInputContextV2` (and not a
// `VirtualInputContextManager::updateFocus` foreign-toplevel sync).
bool isRealWaylandImStateEvent(std::string_view frontendName,
                               std::string_view program,
                               bool isFocusedInGroup,
                               bool hasDistinctRealIc);

// Pure helper: decides whether an in-flight chunk may safely retry on `sync`.
bool shouldRetryWaylandCommit(bool retryEligible, uint64_t epochAtSend,
                              uint64_t currentEpoch, uint32_t retries);

// Non-blocking read-only check for unread compositor bytes on `ic`'s Wayland
// socket (e.g. a pending `grab.key(RELEASE)` not yet read by the reader thread).
bool waylandHasPendingSocketInput(const WaylandCommitState& state,
                                  fcitx::InputContext& ic);

// Hooks fcitx5's `wayland` addon connection callbacks and surrounding-text
// event watcher (no-op on pure X11 sessions where `wayland` is not loaded).
void initWaylandCommit(WaylandCommitState& state, fcitx::Instance* instance);

// Tears down any live `wl_callback` and callback registrations.
void destroyWaylandCommit(WaylandCommitState& state);

// Submits `text` to a `wayland_v2` input context with exact-delivery sync
// verification and automatic serial-mismatch retry.
void submitWaylandCommit(WaylandCommitState& state, fcitx::InputContext& ic,
                         std::string_view text);

// Cancels any pending/in-flight commit for `ic` (called on focus loss / reset).
void cancelWaylandCommit(WaylandCommitState& state, fcitx::InputContext* ic);

} // namespace ior

#endif // FCITX5_IOR_WAYLAND_COMMIT_H_
