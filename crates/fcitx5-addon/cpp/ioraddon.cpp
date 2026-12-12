// ior Linux fcitx5 addon: pure platform adapter over crates/ior-ffi.
// All Shift, voice/polish hotkey, repeat-guard, delete-mode, panel-text,
// and 30-day userdb decay logic lives in Rust so Linux and macOS stay aligned.
#include "ioraddon.h"
#include "voice_panel.h"

#include <fcitx-utils/event.h>
#include <fcitx-utils/key.h>
#include <fcitx/addonmanager.h>
#include <fcitx/event.h>
#include <fcitx/focusgroup.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputpanel.h>
#include <fcitx/instance.h>
#include <fcitx/statusarea.h>

#include <algorithm>
#include <cerrno>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <memory>
#include <string>
#include <string_view>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#include <vector>

namespace {
constexpr uint64_t kVoicePollUsec = 50'000;
constexpr uint64_t kVoiceErrorUsec = 8'000'000;
constexpr uint64_t kUserdbSaveDelayUsec = 2'000'000;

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

// Detect Wayfire 0.8/0.9's `input-method-relay.cpp` `focus_just_changed` bug
// via the Wayland compositor socket's peer PID. Wayfire 0.8/0.9 sets a boolean
// `focus_just_changed = true` on every `keyboard_focus_changed` (even when
// focus stays on the same surface so `activate()`/`reset()` never run) and
// unconditionally drops the next `zwp_input_method_v2.commit`. Wayfire 0.11+
// replaced this with serial comparison and changed the log message.
bool detectWayfireFocusCommitBug(fcitx::InputContext& ic) {
    std::string display;
    if (auto* fg = ic.focusGroup(); fg != nullptr) {
        display = fg->display();
        constexpr std::string_view kPrefix = "wayland:";
        if (display.rfind(kPrefix, 0) == 0) {
            display.erase(0, kPrefix.size());
        } else {
            display.clear();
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
        struct ucred cred {};
        socklen_t len = sizeof(cred);
        if (::getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &cred, &len) == 0 &&
            cred.pid > 0) {
            const std::string procDir =
                "/proc/" + std::to_string(static_cast<long long>(cred.pid));
            std::ifstream commFile(procDir + "/comm");
            std::string comm;
            if (std::getline(commFile, comm) && comm == "wayfire") {
                hasBug = fileContainsBytes(
                    procDir + "/exe",
                    "focus_just_changed, ignore input method commit");
            }
        }
    }
    ::close(fd);
    return hasBug;
}

uint32_t eventKeyId(const fcitx::KeyEvent& keyEvent, uint32_t sym) {
    if (const int origCode = keyEvent.origKey().code(); origCode > 0) {
        return static_cast<uint32_t>(origCode);
    }
    if (const int rawCode = keyEvent.rawKey().code(); rawCode > 0) {
        return static_cast<uint32_t>(rawCode);
    }
    return 0x80000000u | (sym & 0x7fffffffu);
}

bool isShiftKeysym(uint32_t sym) {
    return sym == FcitxKey_Shift_L || sym == FcitxKey_Shift_R;
}

// Detach-launch the standalone `ior-settings` GUI (optionally with a mode flag
// such as "--quick-add") without blocking fcitx5's event loop or leaving zombies.
void launchSettingsApp(const char* modeArg = nullptr) {
    const pid_t pid = ::fork();
    if (pid < 0) {
        return;
    }
    if (pid == 0) {
        ::setsid();
        const pid_t grand = ::fork();
        if (grand == 0) {
            if (modeArg != nullptr) {
                ::execlp("ior-settings", "ior-settings", modeArg,
                         static_cast<char*>(nullptr));
                ::execl("/usr/bin/ior-settings", "ior-settings", modeArg,
                        static_cast<char*>(nullptr));
                ::execl("/usr/local/bin/ior-settings", "ior-settings", modeArg,
                        static_cast<char*>(nullptr));
            } else {
                ::execlp("ior-settings", "ior-settings",
                         static_cast<char*>(nullptr));
                ::execl("/usr/bin/ior-settings", "ior-settings",
                        static_cast<char*>(nullptr));
                ::execl("/usr/local/bin/ior-settings", "ior-settings",
                        static_cast<char*>(nullptr));
            }
            ::_exit(127);
        }
        ::_exit(0);
    }
    while (::waitpid(pid, nullptr, 0) < 0 && errno == EINTR) {
    }
}

fcitx::Text spansToFcitxText(const std::vector<ior::VoiceTextSpan>& spans) {
    fcitx::Text out;
    for (const auto& span : spans) {
        if (!span.text.empty()) {
            out.append(span.text, span.bold ? fcitx::TextFormatFlag::Bold
                                            : fcitx::TextFormatFlag::NoFlag);
        }
    }
    return out;
}
} // namespace

IorEngine::IorEngine(fcitx::Instance* instance, fcitx::EventLoop* eventLoop)
    : raw_(ior_engine_new()), eventLoop_(eventLoop), instance_(instance) {
    if (raw_ == nullptr) {
        return;
    }
    ior_host_load_default_userdb(raw_);

    if (instance_ != nullptr) {
        widthAction_ = std::make_unique<fcitx::SimpleAction>();
        widthAction_->setShortText("Full-width");
        widthAction_->setLongText("Toggle full-width input");
        widthAction_->setCheckable(true);
        widthAction_->setChecked(ior_engine_full_width(raw_) != 0);
        widthAction_->connect<fcitx::SimpleAction::Activated>(
            [this](fcitx::InputContext* ic) {
                applyActions(ic, ior_host_toggle_full_width(raw_));
            });
        widthAction_->registerAction("ior-fullwidth",
                                     &instance_->userInterfaceManager());

        deleteAction_ = std::make_unique<fcitx::SimpleAction>();
        deleteAction_->setShortText("Del word");
        deleteAction_->setLongText(
            "Delete a learned word (click it in the candidate list)");
        deleteAction_->connect<fcitx::SimpleAction::Activated>(
            [this](fcitx::InputContext* ic) {
                applyActions(ic, ior_host_toggle_delete_mode(raw_));
            });
        deleteAction_->registerAction("ior-delword",
                                      &instance_->userInterfaceManager());

        pinAction_ = std::make_unique<fcitx::SimpleAction>();
        pinAction_->setShortText("Pin word");
        pinAction_->setLongText(
            "Pin a candidate to personal lexicon (exempt from decay, shared with voice)");
        pinAction_->connect<fcitx::SimpleAction::Activated>(
            [this](fcitx::InputContext* ic) {
                applyActions(ic, ior_host_toggle_pin_mode(raw_));
            });
        pinAction_->registerAction("ior-pinword",
                                   &instance_->userInterfaceManager());

        settingsAction_ = std::make_unique<fcitx::SimpleAction>();
        settingsAction_->setIcon("preferences-system");
        settingsAction_->setShortText("设置…");
        settingsAction_->setLongText("打开 ior 独立设置界面（模型与润色提示词）");
        settingsAction_->connect<fcitx::SimpleAction::Activated>(
            [](fcitx::InputContext*) { launchSettingsApp(); });
        settingsAction_->registerAction("ior-settings",
                                        &instance_->userInterfaceManager());
    }

    syncConfigFromEngine();
    refreshVoicePollTimer();
}

IorEngine::~IorEngine() {
    if (raw_ != nullptr) {
        ior_host_save_default_userdb(raw_);
        ior_engine_free(raw_);
    }
}

void IorEngine::refreshVoicePollTimer() {
    if (eventLoop_ == nullptr || raw_ == nullptr) {
        return;
    }
    if (ior_engine_voice_hotkey_keysym(raw_) == 0u) {
        voicePollEvent_.reset();
        return;
    }
    if (voicePollEvent_ != nullptr) {
        return;
    }
    voicePollEvent_ = eventLoop_->addTimeEvent(
        CLOCK_MONOTONIC, kVoicePollUsec, kVoicePollUsec / 5,
        [this](fcitx::EventSourceTime* source, uint64_t /*usec*/) {
            pollVoice();
            source->setNextInterval(kVoicePollUsec);
            source->setEnabled(true);
            return true;
        });
}

void IorEngine::keyEvent(const fcitx::InputMethodEntry& /*entry*/,
                         fcitx::KeyEvent& keyEvent) {
    if (raw_ == nullptr) {
        return;
    }
    auto* ic = keyEvent.inputContext();
    if (ic == nullptr) {
        return;
    }
    lastIc_ = ic->watch();

    // Preserve strict FIFO order if a new key press arrives before the
    // zero-delay deferred Wayland commit fires (e.g. rapid Space + Enter in
    // one read batch), while allowing key releases to pass without flushing
    // prematurely ahead of a queued `zwp_input_method_v2.done`.
    if (!pendingWaylandCommit_.empty() &&
        (!keyEvent.isRelease() || pendingCommitIc_.get() != ic)) {
        flushPendingWaylandCommit();
    }

    const uint32_t sym = static_cast<uint32_t>(keyEvent.key().sym());
    const uint32_t mods =
        static_cast<uint32_t>(keyEvent.key().states().toInteger());
    const uint32_t isRelease = keyEvent.isRelease() ? 1u : 0u;
    const uint32_t keyId = eventKeyId(keyEvent, sym);

    const uint32_t actions =
        ior_host_key_event(raw_, sym, mods, isRelease, 0u);
    if ((actions & IOR_HOST_ACT_CONSUMED) != 0u) {
        keyEvent.filterAndAccept();
        if (!keyEvent.isRelease() && !isShiftKeysym(sym)) {
            consumedKeycodes_.insert(keyId);
        }
    } else if ((actions & IOR_HOST_ACT_FILTER_ONLY) != 0u) {
        keyEvent.filter();
    } else if (keyEvent.isRelease() && consumedKeycodes_.erase(keyId) > 0u) {
        // Consume the matching release for any key press that ior consumed.
        // Without this, fcitx5 waylandim forwards orphaned key-up events over
        // `zwp_virtual_keyboard_v1`, waking clients (e.g. winit/egui-winit) to
        // issue `zwp_text_input_v3.commit()` mid-composition and bump the
        // wlroots `input_method` serial right before candidate selection.
        keyEvent.filterAndAccept();
    }

    applyActions(ic, actions);
}

void IorEngine::activate(const fcitx::InputMethodEntry& /*entry*/,
                         fcitx::InputContextEvent& event) {
    auto* ic = event.inputContext();
    if (ic == nullptr) {
        return;
    }
    lastIc_ = ic->watch();
    if (widthAction_ != nullptr) {
        ic->statusArea().addAction(fcitx::StatusGroup::InputMethod,
                                   widthAction_.get());
    }
    if (deleteAction_ != nullptr) {
        ic->statusArea().addAction(fcitx::StatusGroup::InputMethod,
                                   deleteAction_.get());
    }
    if (pinAction_ != nullptr) {
        ic->statusArea().addAction(fcitx::StatusGroup::InputMethod,
                                   pinAction_.get());
    }
    if (settingsAction_ != nullptr) {
        ic->statusArea().addAction(fcitx::StatusGroup::InputMethod,
                                   settingsAction_.get());
    }
}

void IorEngine::reset(const fcitx::InputMethodEntry& /*entry*/,
                      fcitx::InputContextEvent& event) {
    if (raw_ == nullptr) {
        return;
    }
    auto* ic = event.inputContext();
    clearPendingWaylandCommit();
    consumedKeycodes_.clear();
    applyActions(ic, ior_host_reset(raw_));
}

bool IorEngine::needsWayfireFocusCommitGuard(fcitx::InputContext& ic) {
    if (!wayfireFocusCommitGuard_.has_value()) {
        wayfireFocusCommitGuard_ = detectWayfireFocusCommitBug(ic);
    }
    return *wayfireFocusCommitGuard_;
}

void IorEngine::clearPendingWaylandCommit() {
    if (commitDeferEvent_ != nullptr) {
        commitDeferEvent_->setEnabled(false);
    }
    pendingWaylandCommit_.clear();
    pendingCommitIc_.unwatch();
    pendingWaylandUiUpdate_ = false;
}

void IorEngine::flushPendingWaylandCommit() {
    if (commitDeferEvent_ != nullptr) {
        commitDeferEvent_->setEnabled(false);
    }
    std::string text = std::move(pendingWaylandCommit_);
    pendingWaylandCommit_.clear();
    const bool doUi = pendingWaylandUiUpdate_;
    pendingWaylandUiUpdate_ = false;
    auto* ic = pendingCommitIc_.get();
    pendingCommitIc_.unwatch();
    if (ic == nullptr) {
        return;
    }
    if (!text.empty()) {
        // On Wayfire 0.8/0.9, sending an empty commit immediately before the
        // real commit in the same socket flush clears any stale
        // `focus_just_changed` flag (including same-surface focus changes
        // where `activate()`/`reset()` never ran) without provoking a client
        // `text_input.commit` serial bump beforehand.
        if (needsWayfireFocusCommitGuard(*ic)) {
            ic->commitString("");
        }
        ic->commitString(text);
    }
    if (doUi) {
        updateUI(*ic);
    }
}

void IorEngine::scheduleUserdbSave() {
    if (raw_ == nullptr) {
        return;
    }
    if (eventLoop_ == nullptr) {
        ior_host_save_default_userdb(raw_);
        return;
    }
    userdbDirty_ = true;
    const uint64_t when = fcitx::now(CLOCK_MONOTONIC) + kUserdbSaveDelayUsec;
    if (saveUserdbEvent_ == nullptr) {
        saveUserdbEvent_ = eventLoop_->addTimeEvent(
            CLOCK_MONOTONIC, when, kUserdbSaveDelayUsec / 10,
            [this](fcitx::EventSourceTime* source, uint64_t) {
                source->setEnabled(false);
                if (userdbDirty_ && raw_ != nullptr) {
                    userdbDirty_ = false;
                    ior_host_save_default_userdb(raw_);
                }
                return true;
            });
    } else {
        saveUserdbEvent_->setTime(when);
        saveUserdbEvent_->setOneShot();
    }
}

void IorEngine::pollVoice() {
    if (raw_ == nullptr) {
        return;
    }
    applyActions(lastIc_.get(), ior_host_poll_voice(raw_));
}

void IorEngine::applyActions(fcitx::InputContext* ic, uint32_t actions) {
    if (raw_ == nullptr || actions == 0u) {
        return;
    }
    if ((actions & IOR_HOST_ACT_WIDTH_CHANGED) != 0u &&
        widthAction_ != nullptr) {
        widthAction_->setChecked(ior_engine_full_width(raw_) != 0u);
        if (ic != nullptr) {
            widthAction_->update(ic);
        }
    }
    if ((actions & IOR_HOST_ACT_DELETE_CHANGED) != 0u &&
        deleteAction_ != nullptr && ic != nullptr) {
        deleteAction_->update(ic);
    }
    if ((actions & IOR_HOST_ACT_PIN_CHANGED) != 0u &&
        pinAction_ != nullptr && ic != nullptr) {
        pinAction_->update(ic);
    }
    if ((actions & IOR_HOST_ACT_QUICK_ADD) != 0u) {
        launchSettingsApp("--quick-add");
    }
    // On `wayland_v2`, defer the commit (and trailing popup teardown) to a
    // zero-delay defer event so libwayland finishes dispatching any already
    // buffered `zwp_input_method_v2.done` (updating waylandim's `serial_`)
    // BEFORE `ic->commitString` is marshaled. Non-Wayland frontends commit
    // immediately before hiding the candidate popup.
    bool deferUiUpdate = false;
    if ((actions & IOR_HOST_ACT_COMMIT) != 0u) {
        const std::string text = ior_host_take_commit(raw_);
        if (!text.empty() && ic != nullptr) {
            if (ic->frontendName() == "wayland_v2" && eventLoop_ != nullptr) {
                if (!pendingWaylandCommit_.empty() &&
                    pendingCommitIc_.get() != ic) {
                    flushPendingWaylandCommit();
                }
                pendingWaylandCommit_ += text;
                pendingCommitIc_ = ic->watch();
                if ((actions & IOR_HOST_ACT_UPDATE_UI) != 0u) {
                    pendingWaylandUiUpdate_ = true;
                    deferUiUpdate = true;
                }
                if (commitDeferEvent_ == nullptr) {
                    commitDeferEvent_ = eventLoop_->addDeferEvent(
                        [this](fcitx::EventSource* source) {
                            source->setEnabled(false);
                            flushPendingWaylandCommit();
                            return true;
                        });
                }
                commitDeferEvent_->setOneShot();
            } else {
                ic->commitString(text);
            }
        }
    }
    if ((actions & IOR_HOST_ACT_UPDATE_UI) != 0u && ic != nullptr &&
        !deferUiUpdate) {
        updateUI(*ic);
    }
    if ((actions & IOR_HOST_ACT_HINT_TIMER) != 0u && ic != nullptr) {
        const uint64_t ms = ior_host_hint_duration_ms(raw_);
        if (ms > 0) {
            armHintTimer(*ic, ms * 1000u);
        }
    }
    if ((actions & IOR_HOST_ACT_ERROR_TIMER) != 0u && ic != nullptr) {
        armVoiceErrorTimer(*ic);
    }
    // Debounce userdb.tsv disk writes off the commit hot path so synchronous
    // file I/O never stalls `wl_display_flush()` while a commit is pending.
    if ((actions & IOR_HOST_ACT_SAVE_USERDB) != 0u) {
        scheduleUserdbSave();
    }
}

void IorEngine::updateUI(fcitx::InputContext& ic) {
    auto& panel = ic.inputPanel();
    if (ior_host_panel_visible(raw_) == 0u) {
        hasVoiceLayout_ = false;
        panel.reset();
        ic.updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
        return;
    }

    const uint32_t voiceState = ior_engine_voice_state(raw_);
    if (voiceState != IOR_VOICE_STATE_IDLE) {
        // Structured voice panel (voice_panel.cpp): keep preedit empty so
        // classicui's auxUp status/hotkey bar never collides with live text;
        // stack wrapped preview / error blocks in a vertical read-only list.
        ior::VoicePanelInput in;
        in.state = voiceState;
        in.polishArmed = ior_engine_voice_polish_armed(raw_) != 0u;
        in.hotkeyName = ior_engine_voice_hotkey_name(raw_);
        in.polishHotkeyName = ior_engine_voice_polish_hotkey_name(raw_);
        in.answer = ior_engine_voice_partial_text(raw_);
        in.transcript = ior_engine_voice_transcript_text(raw_);
        in.error = ior_engine_voice_last_error(raw_);

        const auto layout = ior::buildVoicePanelLayout(in);
        if (hasVoiceLayout_ && voiceLayoutIc_.get() == &ic &&
            layout == voiceLayout_) {
            return; // identical rendered panel: skip X11 clear+paint cycle
        }
        panel.setPreedit(fcitx::Text());
        panel.setAuxUp(spansToFcitxText(layout.header));
        panel.setAuxDown(fcitx::Text());
        if (layout.rows.empty()) {
            panel.setCandidateList(nullptr);
        } else {
            auto list = std::make_unique<fcitx::DisplayOnlyCandidateList>();
            std::vector<fcitx::Text> items;
            items.reserve(layout.rows.size());
            for (const auto& row : layout.rows) {
                items.push_back(spansToFcitxText(row));
            }
            list->setContent(std::move(items));
            list->setLayoutHint(fcitx::CandidateLayoutHint::Vertical);
            list->setCursorIndex(-1);
            panel.setCandidateList(std::move(list));
        }
        voiceLayout_ = layout;
        voiceLayoutIc_ = ic.watch();
        hasVoiceLayout_ = true;
        ic.updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
        return;
    }

    hasVoiceLayout_ = false;

    // Copy all FFI strings before calling any other `ior_*` symbol.
    const std::string preedit = ior_host_panel_preedit(raw_);
    const std::string aux = ior_host_panel_aux(raw_);
    const bool showCandidates = ior_host_panel_candidates_visible(raw_) != 0u;

    panel.setPreedit(fcitx::Text(preedit, fcitx::TextFormatFlag::Underline));
    panel.setAuxUp(aux.empty() ? fcitx::Text() : fcitx::Text(aux));
    panel.setAuxDown(fcitx::Text());

    if (!showCandidates) {
        panel.setCandidateList(nullptr);
    } else {
        std::vector<std::string> words;
        const auto count = ior_engine_candidate_count(raw_);
        words.reserve(count);
        for (uint32_t i = 0; i < count; ++i) {
            if (const char* w = ior_engine_candidate(raw_, i)) {
                words.emplace_back(w);
            }
        }
        auto list = std::make_unique<fcitx::CommonCandidateList>();
        for (uint32_t i = 0; i < words.size(); ++i) {
            list->append(std::make_unique<IorCandidateWord>(
                fcitx::Text(words[i]), raw_, this, i));
        }
        static const std::vector<fcitx::Key> selectionKeys = {
            fcitx::Key(FcitxKey_1), fcitx::Key(FcitxKey_2),
            fcitx::Key(FcitxKey_3), fcitx::Key(FcitxKey_4),
            fcitx::Key(FcitxKey_5), fcitx::Key(FcitxKey_6),
            fcitx::Key(FcitxKey_7), fcitx::Key(FcitxKey_8),
            fcitx::Key(FcitxKey_9), fcitx::Key(FcitxKey_0),
        };
        list->setSelectionKey(selectionKeys);
        list->setPageSize(std::max<size_t>(1, words.size()));
        if (!words.empty()) {
            list->setGlobalCursorIndex(0);
        }
        panel.setCandidateList(std::move(list));
    }
    ic.updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
}

void IorEngine::armHintTimer(fcitx::InputContext& ic, uint64_t usec) {
    if (eventLoop_ == nullptr) {
        return;
    }
    const auto watcher = ic.watch();
    modeHintEvent_ = eventLoop_->addTimeEvent(
        CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + usec, usec / 10,
        [this, watcher](fcitx::EventSourceTime* /*source*/, uint64_t) {
            if (auto* live = watcher.get(); live != nullptr && raw_ != nullptr) {
                applyActions(live, ior_host_clear_hint(raw_));
            }
            return false;
        });
}

void IorEngine::armVoiceErrorTimer(fcitx::InputContext& ic) {
    if (eventLoop_ == nullptr) {
        return;
    }
    const auto watcher = ic.watch();
    voiceErrorEvent_ = eventLoop_->addTimeEvent(
        CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + kVoiceErrorUsec,
        kVoiceErrorUsec / 10,
        [this, watcher](fcitx::EventSourceTime* /*source*/, uint64_t) {
            if (auto* live = watcher.get(); live != nullptr && raw_ != nullptr) {
                applyActions(live, ior_host_dismiss_voice_error(raw_));
            }
            return false;
        });
}

IorCandidateWord::IorCandidateWord(fcitx::Text text, IorEngineC* engine,
                                   IorEngine* owner, uint32_t index)
    : fcitx::CandidateWord(std::move(text)), engine_(engine), owner_(owner),
      index_(index) {}

void IorCandidateWord::select(fcitx::InputContext* ic) const {
    if (engine_ == nullptr || owner_ == nullptr || ic == nullptr) {
        return;
    }
    owner_->applyActions(ic, ior_host_select_candidate(engine_, index_));
}

fcitx::AddonInstance* IorEngineFactory::create(fcitx::AddonManager* m) {
    return new IorEngine(m != nullptr ? m->instance() : nullptr,
                         m != nullptr ? m->eventLoop() : nullptr);
}

FCITX_ADDON_FACTORY(IorEngineFactory);
