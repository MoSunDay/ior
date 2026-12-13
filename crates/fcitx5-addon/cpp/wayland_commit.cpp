// Reliable Wayland (`zwp_input_method_v2`) commit delivery for fcitx5-ior.
#include "wayland_commit.h"

#include <fcitx/addoninstance.h>
#include <fcitx/addonmanager.h>
#include <fcitx/focusgroup.h>
#include <fcitx/instance.h>
#include <wayland-client.h>

#include <cstdlib>
#include <cstring>
#include <fstream>
#include <functional>
#include <poll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

namespace ior {
namespace {

using WaylandCreatedFn =
    std::function<void(const std::string&, wl_display*, fcitx::FocusGroup*)>;
using WaylandClosedFn =
    std::function<void(const std::string&, wl_display*)>;
using WaylandCreatedSig =
    std::unique_ptr<fcitx::HandlerTableEntry<WaylandCreatedFn>>(
        WaylandCreatedFn);
using WaylandClosedSig =
    std::unique_ptr<fcitx::HandlerTableEntry<WaylandClosedFn>>(WaylandClosedFn);

bool fileContainsBytes(const std::string& path, std::string_view needle) {
    if (needle.empty()) {
        return false;
    }
    std::ifstream in(path, std::ios::binary);
    if (!in) {
        return false;
    }
    constexpr size_t kChunk = 64 * 1024;
    const size_t overlap = needle.size() > 1 ? needle.size() - 1 : 0;
    std::string buf(kChunk + overlap, '\0');
    size_t carry = 0;
    while (in) {
        in.read(buf.data() + carry, static_cast<std::streamsize>(kChunk));
        const auto got = static_cast<size_t>(in.gcount());
        if (got == 0) {
            break;
        }
        const size_t total = carry + got;
        if (std::string_view(buf.data(), total).find(needle) !=
            std::string_view::npos) {
            return true;
        }
        if (overlap > 0 && total > overlap) {
            std::memmove(buf.data(), buf.data() + (total - overlap), overlap);
            carry = overlap;
        } else {
            carry = total;
        }
    }
    return false;
}

bool peerSocketHasWayfireFocusCommitBug(int fd) {
    if (fd < 0) {
        return false;
    }
    struct ucred cred {};
    socklen_t len = sizeof(cred);
    if (::getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &cred, &len) != 0 ||
        cred.pid <= 0) {
        return false;
    }
    const std::string procDir =
        "/proc/" + std::to_string(static_cast<long long>(cred.pid));
    std::ifstream commFile(procDir + "/comm");
    std::string comm;
    if (!std::getline(commFile, comm) || comm != "wayfire") {
        return false;
    }
    return fileContainsBytes(procDir + "/exe",
                             "focus_just_changed, ignore input method commit");
}

// Detect Wayfire 0.8/0.9's `input-method-relay.cpp` `focus_just_changed` bug
// via the Wayland socket peer PID. Wayfire 0.8/0.9 unconditionally sets
// `focus_just_changed = true` on every `keyboard_focus_changed` (even when
// focus stays on the same surface so `activate()`/`reset()` never run) and
// drops the next `zwp_input_method_v2.commit`. Wayfire 0.11+ replaced this
// with serial comparison and changed the log message.
bool detectWayfireFocusCommitBug(wl_display* dpy, fcitx::InputContext* ic) {
    if (dpy != nullptr) {
        if (const int fd = wl_display_get_fd(dpy); fd >= 0) {
            return peerSocketHasWayfireFocusCommitBug(fd);
        }
    }

    std::string display;
    if (ic != nullptr) {
        if (auto* fg = ic->focusGroup(); fg != nullptr) {
            display = fg->display();
            constexpr std::string_view kPrefix = "wayland:";
            if (display.rfind(kPrefix, 0) == 0) {
                display.erase(0, kPrefix.size());
            } else {
                display.clear();
            }
        }
    }
    if (display.empty()) {
        if (const char* envDisp = std::getenv("WAYLAND_DISPLAY");
            envDisp != nullptr && envDisp[0] != '\0') {
            display = envDisp;
        }
    }
    if (display.empty()) {
        return false;
    }

    std::string sockPath;
    if (display[0] == '/') {
        sockPath = display;
    } else {
        const char* runtimeDir = std::getenv("XDG_RUNTIME_DIR");
        if (runtimeDir == nullptr || runtimeDir[0] == '\0') {
            return false;
        }
        sockPath = std::string(runtimeDir) + "/" + display;
    }

    struct sockaddr_un addr {};
    if (sockPath.size() >= sizeof(addr.sun_path)) {
        return false;
    }
    const int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) {
        return false;
    }
    addr.sun_family = AF_UNIX;
    std::memcpy(addr.sun_path, sockPath.c_str(), sockPath.size() + 1);
    bool hasBug = false;
    if (::connect(fd, reinterpret_cast<const struct sockaddr*>(&addr),
                  sizeof(addr)) == 0) {
        hasBug = peerSocketHasWayfireFocusCommitBug(fd);
    }
    ::close(fd);
    return hasBug;
}

bool needsWayfireFocusCommitGuard(WaylandCommitState& state, wl_display* dpy,
                                  fcitx::InputContext* ic) {
    if (!state.wayfireFocusCommitGuard.has_value()) {
        state.wayfireFocusCommitGuard = detectWayfireFocusCommitBug(dpy, ic);
    }
    return *state.wayfireFocusCommitGuard;
}

uint64_t lookupStateEpoch(const WaylandCommitState& state,
                          fcitx::FocusGroup* fg) {
    if (const auto it = state.stateEpochs.find(fg);
        it != state.stateEpochs.end()) {
        return it->second;
    }
    return 0u;
}

void recordWaylandStateEvent(WaylandCommitState& state,
                             fcitx::InputContext* evIc) {
    if (evIc == nullptr) {
        return;
    }
    auto* fg = evIc->focusGroup();
    const auto* focusedIc =
        fg != nullptr ? fg->focusedInputContext() : nullptr;
    const bool isFocused = (focusedIc != nullptr && evIc == focusedIc);
    bool hasDistinctRealIc = false;
    if (const auto it = state.realInputContexts.find(fg);
        it != state.realInputContexts.end()) {
        const auto* knownReal = it->second.get();
        hasDistinctRealIc = (knownReal != nullptr && knownReal != evIc);
    }
    if (!isRealWaylandImStateEvent(evIc->frontendName(), evIc->program(),
                                   isFocused, hasDistinctRealIc)) {
        return;
    }
    if (!isFocused && fg != nullptr && evIc->program().empty()) {
        state.realInputContexts[fg] = evIc->watch();
    }
    ++state.stateEpochs[fg];
}

wl_display* lookupWaylandDisplay(const WaylandCommitState& state,
                                 fcitx::InputContext& ic) {
    if (auto* fg = ic.focusGroup(); fg != nullptr) {
        if (auto it = state.displays.find(fg); it != state.displays.end()) {
            return it->second;
        }
    }
    if (state.displays.size() == 1) {
        return state.displays.begin()->second;
    }
    return nullptr;
}

void clearInFlight(WaylandCommitState& state) {
    if (state.inFlight.syncCb != nullptr) {
        wl_callback_destroy(state.inFlight.syncCb);
    }
    state.inFlight = WaylandInFlightCommit{};
}

void sendChunkWithSync(WaylandCommitState& state, fcitx::InputContext& ic,
                       wl_display* dpy, std::string chunk, uint32_t retries);
void dispatchNext(WaylandCommitState& state);

void onSyncDone(void* data, wl_callback* cb, uint32_t /*callbackData*/) {
    auto* state = static_cast<WaylandCommitState*>(data);
    wl_callback_destroy(cb);
    if (state == nullptr || state->inFlight.syncCb != cb) {
        return;
    }

    WaylandInFlightCommit done = std::move(state->inFlight);
    state->inFlight = WaylandInFlightCommit{};

    auto* ic = done.ic.get();
    const uint64_t currentEpoch =
        ic != nullptr ? lookupStateEpoch(*state, done.focusGroup)
                      : done.epochAtSend;
    if (ic != nullptr &&
        shouldRetryWaylandCommit(done.retryEligible, done.epochAtSend,
                                 currentEpoch, done.retries)) {
        // A real `zwp_input_method_v2` state update arrived strictly before our
        // atomically-flushed `sync` callback, proving wlroots saw
        // `serial != current_serial` and dropped this commit while `waylandim`
        // has already advanced `serial_`.
        if (wl_display* dpy = lookupWaylandDisplay(*state, *ic);
            dpy != nullptr) {
            sendChunkWithSync(*state, *ic, dpy, std::move(done.chunk),
                              done.retries + 1);
            return;
        }
    }

    dispatchNext(*state);
}

const struct wl_callback_listener kSyncListener = {
    onSyncDone,
};

void sendChunkWithSync(WaylandCommitState& state, fcitx::InputContext& ic,
                       wl_display* dpy, std::string chunk, uint32_t retries) {
    // Drain any prior buffered Wayland requests so `[""(wf08), chunk, sync]`
    // starts in an empty 4096-byte output buffer and hits the compositor in
    // one atomic `sendmsg()`. If either flush fails (e.g. `EAGAIN` under load),
    // disable retry so a split `[commit(S)]` / `[sync(cb)]` can never cause a
    // false-positive duplicate commit.
    const bool preFlushOk = (wl_display_flush(dpy) >= 0);

    fcitx::FocusGroup* fg = ic.focusGroup();
    const uint64_t epoch = lookupStateEpoch(state, fg);
    if (needsWayfireFocusCommitGuard(state, dpy, &ic)) {
        ic.commitString("");
    }
    ic.commitString(chunk);

    wl_callback* cb = wl_display_sync(dpy);
    if (cb != nullptr) {
        state.inFlight.ic = ic.watch();
        state.inFlight.focusGroup = fg;
        state.inFlight.display = dpy;
        state.inFlight.syncCb = cb;
        state.inFlight.chunk = std::move(chunk);
        state.inFlight.epochAtSend = epoch;
        state.inFlight.retries = retries;
        state.inFlight.retryEligible = false;
        wl_callback_add_listener(cb, &kSyncListener, &state);
    }
    const bool postFlushOk = (wl_display_flush(dpy) >= 0);
    if (cb != nullptr && state.inFlight.syncCb == cb) {
        state.inFlight.retryEligible = preFlushOk && postFlushOk;
    }

    if (cb == nullptr) {
        dispatchNext(state);
    }
}

void dispatchNext(WaylandCommitState& state) {
    while (state.inFlight.syncCb == nullptr && !state.queue.empty()) {
        auto item = std::move(state.queue.front());
        state.queue.pop_front();
        auto* ic = item.first.get();
        if (ic == nullptr || item.second.empty()) {
            continue;
        }
        if (wl_display* dpy = lookupWaylandDisplay(state, *ic);
            dpy != nullptr) {
            sendChunkWithSync(state, *ic, dpy, std::move(item.second), 0u);
            return;
        }
        if (needsWayfireFocusCommitGuard(state, nullptr, ic)) {
            ic->commitString("");
        }
        ic->commitString(item.second);
    }
}

} // namespace

std::pair<std::string_view, std::string_view>
splitUtf8CommitChunk(std::string_view text, size_t maxBytes) {
    if (text.size() <= maxBytes || maxBytes == 0) {
        return {text, std::string_view{}};
    }
    size_t cut = maxBytes;
    while (cut > 0 && (static_cast<unsigned char>(text[cut]) & 0xC0u) == 0x80u) {
        --cut;
    }
    if (cut == 0) {
        // Advance past the single codepoint if `maxBytes` fell inside it.
        cut = 1;
        while (cut < text.size() &&
               (static_cast<unsigned char>(text[cut]) & 0xC0u) == 0x80u) {
            ++cut;
        }
    }
    return {text.substr(0, cut), text.substr(cut)};
}

bool isRealWaylandImStateEvent(std::string_view frontendName,
                               std::string_view program,
                               bool isFocusedInGroup,
                               bool hasDistinctRealIc) {
    if (frontendName != "wayland_v2" || !program.empty()) {
        return false;
    }
    if (isFocusedInGroup && hasDistinctRealIc) {
        return false;
    }
    return true;
}

bool shouldRetryWaylandCommit(bool retryEligible, uint64_t epochAtSend,
                              uint64_t currentEpoch, uint32_t retries) {
    return retryEligible && currentEpoch != epochAtSend &&
           retries < kMaxWaylandCommitRetries;
}

bool waylandHasPendingSocketInput(const WaylandCommitState& state,
                                  fcitx::InputContext& ic) {
    wl_display* dpy = lookupWaylandDisplay(state, ic);
    if (dpy == nullptr) {
        return false;
    }
    const int fd = wl_display_get_fd(dpy);
    if (fd < 0) {
        return false;
    }
    struct pollfd pfd {};
    pfd.fd = fd;
    pfd.events = POLLIN;
    return ::poll(&pfd, 1, 0) > 0 && (pfd.revents & POLLIN) != 0;
}

void initWaylandCommit(WaylandCommitState& state, fcitx::Instance* instance) {
    if (instance == nullptr) {
        return;
    }
    state.surroundingWatcher = instance->watchEvent(
        fcitx::EventType::InputContextSurroundingTextUpdated,
        fcitx::EventWatcherPhase::Default, [&state](fcitx::Event& ev) {
            auto& icEv = static_cast<fcitx::InputContextEvent&>(ev);
            recordWaylandStateEvent(state, icEv.inputContext());
        });
    state.capabilityWatcher = instance->watchEvent(
        fcitx::EventType::InputContextCapabilityChanged,
        fcitx::EventWatcherPhase::Default, [&state](fcitx::Event& ev) {
            auto& icEv = static_cast<fcitx::InputContextEvent&>(ev);
            recordWaylandStateEvent(state, icEv.inputContext());
        });

    auto* wayland = instance->addonManager().addon("wayland", false);
    if (wayland == nullptr) {
        return;
    }
    state.createdEntry = wayland->callWithSignature<WaylandCreatedSig>(
        "WaylandModule::addConnectionCreatedCallback",
        WaylandCreatedFn([&state](const std::string& /*name*/, wl_display* dpy,
                                  fcitx::FocusGroup* group) {
            if (dpy != nullptr && group != nullptr) {
                state.displays[group] = dpy;
                // Pre-probe Wayfire 0.8/0.9 off the keypress hot path so the
                // first commit never stalls on scanning `/proc/<pid>/exe`.
                if (!state.wayfireFocusCommitGuard.has_value()) {
                    state.wayfireFocusCommitGuard =
                        detectWayfireFocusCommitBug(dpy, nullptr);
                }
            }
        }));
    state.closedEntry = wayland->callWithSignature<WaylandClosedSig>(
        "WaylandModule::addConnectionClosedCallback",
        WaylandClosedFn([&state](const std::string& /*name*/, wl_display* dpy) {
            if (state.inFlight.display == dpy) {
                clearInFlight(state);
            }
            for (auto it = state.displays.begin();
                 it != state.displays.end();) {
                if (it->second == dpy) {
                    state.stateEpochs.erase(it->first);
                    state.realInputContexts.erase(it->first);
                    it = state.displays.erase(it);
                } else {
                    ++it;
                }
            }
        }));
}

void destroyWaylandCommit(WaylandCommitState& state) {
    clearInFlight(state);
    state.queue.clear();
    state.surroundingWatcher.reset();
    state.capabilityWatcher.reset();
    state.createdEntry.reset();
    state.closedEntry.reset();
    state.displays.clear();
    state.stateEpochs.clear();
    state.realInputContexts.clear();
}

void submitWaylandCommit(WaylandCommitState& state, fcitx::InputContext& ic,
                         std::string_view text) {
    while (!text.empty()) {
        auto [chunk, rest] =
            splitUtf8CommitChunk(text, kMaxWaylandCommitChunkBytes);
        state.queue.emplace_back(ic.watch(), std::string(chunk));
        text = rest;
    }
    dispatchNext(state);
}

void cancelWaylandCommit(WaylandCommitState& state, fcitx::InputContext* ic) {
    if (state.inFlight.syncCb != nullptr &&
        (ic == nullptr || state.inFlight.ic.get() == ic ||
         state.inFlight.ic.get() == nullptr)) {
        clearInFlight(state);
    }
    for (auto it = state.queue.begin(); it != state.queue.end();) {
        auto* target = it->first.get();
        if (ic == nullptr || target == nullptr || target == ic) {
            it = state.queue.erase(it);
        } else {
            ++it;
        }
    }
    dispatchNext(state);
}

} // namespace ior
