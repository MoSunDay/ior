// ior Linux fcitx5 addon: thin C++ glue around the shared Rust host
// controller (crates/ior-ffi/include/ior_engine.h).
// Written against fcitx5 5.1.7 headers; see cpp/README.md.
#ifndef FCITX5_IOR_IORADDON_H_
#define FCITX5_IOR_IORADDON_H_

#include "ior_engine.h"
#include "config_ui.h"
#include "cui_fcitx_glue.h"
#include "voice_panel.h"
#include "wayland_commit.h"
#include "wayland_repeat.h"

#include <fcitx/action.h>
#include <fcitx/addonfactory.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/instance.h>
#include <fcitx/text.h>

#include <cstdint>
#include <memory>
#include <unordered_set>

namespace fcitx {
class EventLoop;
class EventSource;
class EventSourceTime;
class InputContext;
class Instance;
class KeyEvent;
} // namespace fcitx

// Thin fcitx5 adapter: forwards key/reset/click/menu/timer events into the
// shared Rust `ior_host_*` controller and paints the resulting panel state.
class IorEngine final : public fcitx::InputMethodEngine {
public:
    explicit IorEngine(fcitx::Instance* instance = nullptr,
                       fcitx::EventLoop* eventLoop = nullptr);
    ~IorEngine() override;

    void keyEvent(const fcitx::InputMethodEntry& entry,
                  fcitx::KeyEvent& keyEvent) override;
    void reset(const fcitx::InputMethodEntry& entry,
               fcitx::InputContextEvent& event) override;
    void activate(const fcitx::InputMethodEntry& entry,
                  fcitx::InputContextEvent& event) override;
    void deactivate(const fcitx::InputMethodEntry& entry,
                    fcitx::InputContextEvent& event) override;

    // fcitx5 Configuration UI (config_ui.cpp): exposes [asr] and [llm] model
    // URL / model name / API key / editable built-in polish prompt, persists to
    // config.toml under $HOME and hot-reloads.
    const fcitx::Configuration* getConfig() const override;
    void setConfig(const fcitx::RawConfig& rawConfig) override;
    void reloadConfig() override;

    // Executes the IOR_HOST_ACT_* bitmask returned by any `ior_host_*` call.
    void applyActions(fcitx::InputContext* ic, uint32_t actions);

private:
    void syncConfigFromEngine();
    void refreshVoicePollTimer();
    void clearPanelOn(fcitx::InputContext* ic);
    void clearAllOwnedPanels();
    void updateUI(fcitx::InputContext& ic);
    void armHintTimer(fcitx::InputContext& ic, uint64_t usec);
    void armVoiceErrorTimer(fcitx::InputContext& ic);
    void armRepeatHeartbeat();
    void disarmRepeatHeartbeat();
    void scheduleUserdbSave();
    void pollVoice();

    IorEngineC* raw_;
    IorConfig config_;
    fcitx::TrackableObjectReference<fcitx::InputContext> lastIc_;
    // Single active popup owner IC across X11/Wayland classicui backends:
    // switching focus or hiding must clear any previous IC's InputPanel so
    // stale X11 popups never stay frozen when focus moves to Wayland.
    fcitx::TrackableObjectReference<fcitx::InputContext> panelOwnerIc_;
    // Last formatted voice panel layout painted and its target IC: skip
    // classicui X11 clear+paint cycles when the rendered layout is unchanged.
    ior::VoicePanelLayout voiceLayout_;
    fcitx::TrackableObjectReference<fcitx::InputContext> voiceLayoutIc_;
    bool hasVoiceLayout_ = false;
    ior::WaylandCommitState waylandCommit_;
    ior::WaylandRepeatGuard repeatGuard_;
    ior::CuiFcitxHost cuiHost_;
    bool userdbDirty_ = false;
    std::unordered_set<uint32_t> consumedKeycodes_;
    fcitx::EventLoop* eventLoop_ = nullptr;
    fcitx::Instance* instance_ = nullptr;
    std::unique_ptr<fcitx::EventSourceTime> saveUserdbEvent_;
    std::unique_ptr<fcitx::EventSourceTime> voicePollEvent_;
    std::unique_ptr<fcitx::EventSourceTime> repeatHeartbeatEvent_;
    std::unique_ptr<fcitx::EventSourceTime> modeHintEvent_;
    std::unique_ptr<fcitx::EventSourceTime> voiceErrorEvent_;
    std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>> focusOutHandler_;
    std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>> focusInHandler_;
    std::unique_ptr<fcitx::SimpleAction> widthAction_;
    std::unique_ptr<fcitx::SimpleAction> deleteAction_;
    std::unique_ptr<fcitx::SimpleAction> pinAction_;
    std::unique_ptr<fcitx::SimpleAction> settingsAction_;
};

// Selectable candidate word delegating clicks to `ior_host_select_candidate`
// (handles both normal commits and one-shot delete-learned-word mode in Rust).
class IorCandidateWord final : public fcitx::CandidateWord {
public:
    IorCandidateWord(fcitx::Text text, IorEngineC* engine, IorEngine* owner,
                     uint32_t index);
    void select(fcitx::InputContext* inputContext) const override;

private:
    IorEngineC* engine_;
    IorEngine* owner_;
    uint32_t index_;
};

class IorEngineFactory final : public fcitx::AddonFactory {
public:
    fcitx::AddonInstance* create(fcitx::AddonManager* manager) override;
};

#endif // FCITX5_IOR_IORADDON_H_
