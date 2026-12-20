// ior Linux fcitx5 addon: pure platform adapter over crates/ior-ffi.
// All Shift, voice/polish hotkey, repeat-guard, delete-mode, panel-text,
// and 30-day userdb decay logic lives in Rust so Linux and macOS stay aligned.
#include "ioraddon.h"
#include "voice_panel.h"

#include <fcitx-utils/event.h>
#include <fcitx-utils/key.h>
#include <fcitx/addonmanager.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/instance.h>
#include <fcitx/statusarea.h>

#include <algorithm>
#include <cerrno>
#include <cstdint>
#include <ctime>
#include <memory>
#include <string>
#include <sys/wait.h>
#include <unistd.h>
#include <vector>

namespace {
constexpr uint64_t kVoicePollUsec = 50'000;
constexpr uint64_t kVoiceErrorUsec = 8'000'000;
constexpr uint64_t kUserdbSaveDelayUsec = 2'000'000;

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

bool isModifierKeysym(uint32_t sym) {
    switch (sym) {
    case FcitxKey_Shift_L:
    case FcitxKey_Shift_R:
    case FcitxKey_Control_L:
    case FcitxKey_Control_R:
    case FcitxKey_Alt_L:
    case FcitxKey_Alt_R:
    case FcitxKey_Meta_L:
    case FcitxKey_Meta_R:
    case FcitxKey_Super_L:
    case FcitxKey_Super_R:
    case FcitxKey_Hyper_L:
    case FcitxKey_Hyper_R:
    case FcitxKey_Caps_Lock:
    case FcitxKey_Num_Lock:
    case FcitxKey_ISO_Level3_Shift:
        return true;
    default:
        return false;
    }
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

        // Clear any popup owned by an IC the instant it loses focus (critical
        // across X11/XWayland <-> Wayland switches where fcitx5 classicui
        // maintains separate popup windows per display backend).
        focusOutHandler_ = instance_->watchEvent(
            fcitx::EventType::InputContextFocusOut,
            fcitx::EventWatcherPhase::Default, [this](fcitx::Event& event) {
                auto& icEvent = static_cast<fcitx::InputContextEvent&>(event);
                auto* ic = icEvent.inputContext();
                if (ic == nullptr) {
                    return;
                }
                if (panelOwnerIc_.get() == ic ||
                    (instance_->inputMethodEngine(ic) == this &&
                     !ic->inputPanel().empty())) {
                    clearPanelOn(ic);
                }
            });

        focusInHandler_ = instance_->watchEvent(
            fcitx::EventType::InputContextFocusIn,
            fcitx::EventWatcherPhase::PostInputMethod,
            [this](fcitx::Event& event) {
                if (raw_ == nullptr || instance_ == nullptr) {
                    return;
                }
                auto& icEvent = static_cast<fcitx::InputContextEvent&>(event);
                auto* ic = icEvent.inputContext();
                if (ic == nullptr || instance_->inputMethodEngine(ic) != this) {
                    return;
                }
                lastIc_ = ic->watch();
                if (ior_engine_opencoder_state(raw_) !=
                    IOR_OPENCODER_STATE_IDLE) {
                    updateUI(*ic);
                }
            });
    }

    ior::initWaylandCommit(waylandCommit_, instance_);
    ior::initCuiFcitxHost(
        cuiHost_, instance_, raw_, eventLoop_,
        [this](fcitx::InputContext* ic, uint32_t actions) {
            applyActions(ic, actions);
        });
    syncConfigFromEngine();
    refreshVoicePollTimer();
}

IorEngine::~IorEngine() {
    ior::destroyCuiFcitxHost(cuiHost_);
    ior::destroyWaylandCommit(waylandCommit_);
    if (raw_ != nullptr) {
        ior_host_save_default_userdb(raw_);
        ior_engine_free(raw_);
    }
}

void IorEngine::refreshVoicePollTimer() {
    if (eventLoop_ == nullptr || raw_ == nullptr) {
        return;
    }
    if (ior_engine_voice_hotkey_keysym(raw_) == 0u &&
        ior_engine_opencoder_hotkey_keysym(raw_) == 0u) {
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

    const uint32_t sym = static_cast<uint32_t>(keyEvent.key().sym());
    const uint32_t mods =
        static_cast<uint32_t>(keyEvent.key().states().toInteger());
    const bool isRelease = keyEvent.isRelease();
    // `keyEvent.key()` strips `KeyState::Repeat` via `Key::normalize()`, so
    // read the repeat bit from the unnormalized key states.
    const bool isRepeat =
        !isRelease &&
        (keyEvent.origKey().states().test(fcitx::KeyState::Repeat) ||
         keyEvent.rawKey().states().test(fcitx::KeyState::Repeat));
    const uint32_t keyId = eventKeyId(keyEvent, sym);
    const bool isWaylandIm =
        (ic->frontendName() == "wayland_v2" || ic->frontendName() == "wayland");
    const uint64_t nowUsec = isWaylandIm ? fcitx::now(CLOCK_MONOTONIC) : 0u;

    if (isWaylandIm && isRepeat) {
        const bool pendingSocket =
            ior::waylandHasPendingSocketInput(waylandCommit_, *ic);
        if (ior::evaluateWaylandRepeat(repeatGuard_, keyId, nowUsec,
                                       pendingSocket) ==
            ior::RepeatDecision::DropStale) {
            // Swallow stale/catch-up synthetic repeats without modifying
            // `consumedKeycodes_`, so a forwarded press still forwards its real
            // release cleanly once `WaylandEventReader` delivers it.
            keyEvent.filterAndAccept();
            return;
        }
    }

    const bool trackWaylandPress =
        isWaylandIm && !isRelease && !isRepeat && !isModifierKeysym(sym);
    if (trackWaylandPress) {
        ior::recordKeyPressStart(repeatGuard_, keyId, nowUsec);
        armRepeatHeartbeat();
    }

    const uint32_t actions = ior_host_key_event(
        raw_, sym, mods, isRelease ? 1u : 0u, isRepeat ? 1u : 0u);
    if ((actions & IOR_HOST_ACT_CONSUMED) != 0u) {
        keyEvent.filterAndAccept();
        if (isRelease) {
            consumedKeycodes_.erase(keyId);
        } else if (!isRepeat && !isShiftKeysym(sym)) {
            consumedKeycodes_.insert(keyId);
        }
    } else if ((actions & IOR_HOST_ACT_FILTER_ONLY) != 0u) {
        keyEvent.filter();
        consumedKeycodes_.erase(keyId);
    } else if (isRelease) {
        if (consumedKeycodes_.erase(keyId) > 0u) {
            // Consume the matching release for any key press that ior consumed.
            // Without this, fcitx5 waylandim forwards orphaned key-up events
            // over `zwp_virtual_keyboard_v1`, waking clients (e.g.
            // winit/egui-winit) to issue `zwp_text_input_v3.commit()`
            // mid-composition and bump the wlroots `input_method` serial right
            // before candidate selection.
            keyEvent.filterAndAccept();
        }
    } else {
        consumedKeycodes_.erase(keyId);
    }

    applyActions(ic, actions);

    if (trackWaylandPress) {
        ior::recordKeyPressEnd(repeatGuard_, keyId,
                               fcitx::now(CLOCK_MONOTONIC));
    } else if (isRelease && ior::recordKeyRelease(repeatGuard_, keyId)) {
        disarmRepeatHeartbeat();
    }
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
    // Carry an active OpenCoder voice-control panel across window switches,
    // clearing any previous IC's popup first so X11 and Wayland popups never
    // coexist or freeze on an unfocused client.
    if (auto* prev = panelOwnerIc_.get(); prev != nullptr && prev != ic) {
        clearPanelOn(prev);
    }
    if (raw_ != nullptr &&
        ior_engine_opencoder_state(raw_) != IOR_OPENCODER_STATE_IDLE) {
        updateUI(*ic);
    }
}

void IorEngine::deactivate(const fcitx::InputMethodEntry& entry,
                           fcitx::InputContextEvent& event) {
    clearPanelOn(event.inputContext());
    reset(entry, event);
}

void IorEngine::reset(const fcitx::InputMethodEntry& /*entry*/,
                      fcitx::InputContextEvent& event) {
    if (raw_ == nullptr) {
        return;
    }
    auto* ic = event.inputContext();
    ior::cancelWaylandCommit(waylandCommit_, ic);
    ior::resetRepeatGuard(repeatGuard_);
    disarmRepeatHeartbeat();
    consumedKeycodes_.clear();
    uint32_t actions = ior_host_reset(raw_);
    // When OpenCoder stays active across a window switch, `ior_host_reset`
    // keeps `panel_visible = true`; never re-paint the OpenCoder popup on the
    // leaving/resetting IC — hide it immediately so the newly focused IC owns
    // the sole popup.
    if (ior_engine_opencoder_state(raw_) != IOR_OPENCODER_STATE_IDLE) {
        actions &= ~IOR_HOST_ACT_UPDATE_UI;
        clearPanelOn(ic);
    }
    applyActions(ic, actions);
}

void IorEngine::armRepeatHeartbeat() {
    if (eventLoop_ == nullptr) {
        return;
    }
    const uint64_t next =
        fcitx::now(CLOCK_MONOTONIC) + ior::kRepeatHeartbeatIntervalUsec;
    if (repeatHeartbeatEvent_ == nullptr) {
        repeatHeartbeatEvent_ = eventLoop_->addTimeEvent(
            CLOCK_MONOTONIC, next, ior::kRepeatHeartbeatIntervalUsec / 5,
            [this](fcitx::EventSourceTime* source, uint64_t /*usec*/) {
                ior::recordRepeatHeartbeat(repeatGuard_,
                                           fcitx::now(CLOCK_MONOTONIC));
                if (!repeatGuard_.active) {
                    source->setEnabled(false);
                    return true;
                }
                source->setNextInterval(ior::kRepeatHeartbeatIntervalUsec);
                source->setOneShot();
                return true;
            });
    } else {
        repeatHeartbeatEvent_->setTime(next);
        repeatHeartbeatEvent_->setOneShot();
    }
}

void IorEngine::disarmRepeatHeartbeat() {
    if (repeatHeartbeatEvent_ != nullptr) {
        repeatHeartbeatEvent_->setEnabled(false);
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

void IorEngine::clearPanelOn(fcitx::InputContext* ic) {
    if (ic == nullptr) {
        return;
    }
    if (cuiHost_.activeIc.get() == ic) {
        ior::hideCuiFcitxHost(cuiHost_);
    }
    if (panelOwnerIc_.get() == ic) {
        panelOwnerIc_.unwatch();
    }
    if (voiceLayoutIc_.get() == ic) {
        voiceLayoutIc_.unwatch();
        hasVoiceLayout_ = false;
    }
    if (!ic->inputPanel().empty()) {
        ic->inputPanel().reset();
        ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
    }
}

void IorEngine::clearAllOwnedPanels() {
    ior::hideCuiFcitxHost(cuiHost_);
    hasVoiceLayout_ = false;
    voiceLayoutIc_.unwatch();
    if (auto* owner = panelOwnerIc_.get(); owner != nullptr) {
        clearPanelOn(owner);
    }
    panelOwnerIc_.unwatch();
    if (instance_ == nullptr) {
        return;
    }
    instance_->inputContextManager().foreach([this](fcitx::InputContext* ic) {
        if (ic != nullptr && !ic->inputPanel().empty() &&
            instance_->inputMethodEngine(ic) == this) {
            clearPanelOn(ic);
        }
        return true;
    });
}

void IorEngine::pollVoice() {
    if (raw_ == nullptr) {
        return;
    }
    fcitx::InputContext* ic = nullptr;
    if (instance_ != nullptr) {
        if (auto* focused =
                instance_->inputContextManager().lastFocusedInputContext();
            focused != nullptr && focused->hasFocus() &&
            instance_->inputMethodEngine(focused) == this) {
            ic = focused;
            lastIc_ = focused->watch();
        }
    }
    if (ic == nullptr) {
        if (auto* prev = lastIc_.get(); prev != nullptr && prev->hasFocus()) {
            ic = prev;
        }
    }
    applyActions(ic, ior_host_poll_voice(raw_));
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
    // Commit BEFORE hiding/destroying the candidate popup (updateUI). On
    // `wayland_v2`, submit atomically with `wl_display_sync` verification so
    // any concurrent client `text_input.commit` serial mismatch is detected
    // and retried with the updated serial without ever duplicating text.
    if ((actions & IOR_HOST_ACT_COMMIT) != 0u) {
        const std::string text = ior_host_take_commit(raw_);
        if (!text.empty() && ic != nullptr) {
            if (ic->frontendName() == "wayland_v2") {
                ior::submitWaylandCommit(waylandCommit_, *ic, text);
            } else {
                ic->commitString(text);
            }
        }
    }
    if ((actions & IOR_HOST_ACT_UPDATE_UI) != 0u) {
        if (ior_host_panel_visible(raw_) == 0u) {
            clearPanelOn(ic);
            clearAllOwnedPanels();
        } else if (ic != nullptr) {
            updateUI(*ic);
        }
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
    if (auto* prev = panelOwnerIc_.get(); prev != nullptr && prev != &ic) {
        clearPanelOn(prev);
    }
    auto& panel = ic.inputPanel();
    if (ior_host_panel_visible(raw_) == 0u) {
        clearPanelOn(&ic);
        clearAllOwnedPanels();
        return;
    }
    if (ior::cuiFcitxActive(cuiHost_) && ior::presentCuiForIc(cuiHost_, ic)) {
        panelOwnerIc_ = ic.watch();
        return;
    }
    if (cuiHost_.overlay.visible) {
        ior::hideCuiFcitxHost(cuiHost_);
    }

    const uint32_t ocState = ior_engine_opencoder_state(raw_);
    if (ocState != IOR_OPENCODER_STATE_IDLE) {
        ior::OpencoderPanelInput in;
        in.state = ocState;
        in.sessionOpen = ior_engine_opencoder_session_open(raw_) != 0u;
        in.speaking = ior_engine_opencoder_speaking(raw_) != 0u;
        in.duplexEnabled = ior_engine_opencoder_duplex_enabled(raw_) != 0u;
        in.ttsPlaying = ior_engine_opencoder_tts_playing(raw_) != 0u;
        in.turnCount = ior_engine_opencoder_turn_count(raw_);
        in.queuedCount = ior_engine_opencoder_queued_count(raw_);
        in.bargeInCount = ior_engine_opencoder_barge_in_count(raw_);
        in.hotkeyName = ior_engine_opencoder_hotkey_name(raw_);
        in.liveTranscript = ior_engine_opencoder_live_transcript(raw_);
        in.command = ior_engine_opencoder_command_text(raw_);
        in.output = ior_engine_opencoder_output_text(raw_);
        in.ttsText = ior_engine_opencoder_tts_text(raw_);
        in.aecMode = ior_engine_opencoder_aec_mode(raw_);
        in.error = ior_engine_opencoder_last_error(raw_);

        const auto layout = ior::buildOpencoderPanelLayout(in);
        if (hasVoiceLayout_ && voiceLayoutIc_.get() == &ic &&
            layout == voiceLayout_) {
            panelOwnerIc_ = ic.watch();
            return;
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
        panelOwnerIc_ = ic.watch();
        hasVoiceLayout_ = true;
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
            panelOwnerIc_ = ic.watch();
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
        panelOwnerIc_ = ic.watch();
        hasVoiceLayout_ = true;
        ic.updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
        return;
    }

    hasVoiceLayout_ = false;
    panelOwnerIc_ = ic.watch();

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
