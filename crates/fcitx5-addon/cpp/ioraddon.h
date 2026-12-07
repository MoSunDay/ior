// ior fcitx5 addon: thin C++ glue around the Rust engine (C ABI).
//
// The engine lives in Rust (crates/fcitx5-addon/src, crate `ior_engine`);
// this header mirrors the C API and declares the fcitx5 integration
// classes. Written against fcitx5 5.1.7 headers; see cpp/README.md.
#ifndef FCITX5_IOR_IORADDON_H_
#define FCITX5_IOR_IORADDON_H_

#include <cstdint>

// ---------------------------------------------------------------------------
// Mirror of the C ABI exported by crates/fcitx5-addon/src/ffi.rs.
// Keep this block in sync with that file (source of truth).
// The C-side opaque type is named IorEngineC because the fcitx5 engine
// class below already uses the name IorEngine.
//
// ABI version: 3 (check ior_engine_abi_version() after loading).
//
// Contract:
//  - ior_engine_new returns nullptr only on allocation failure; all other
//    functions accept nullptr (process_key -> -1, preedit/take_commit/
//    select -> "", candidate_count/page_info/ascii_mode -> 0,
//    page_next/page_prev -> 0, candidate -> nullptr).
//  - process_key returns 0 = forward to app, 1 = consumed (editing),
//    2 = committed (then call ior_engine_take_commit), -1 = null engine.
//  - Candidate symbols expose the CURRENT PAGE only; page_next/page_prev
//    page cyclically, page_info packs (current+1)<<16 | count (0 = none),
//    select commits by page-local index (candidate clicks) and returns the
//    committed text ("" for an invalid index).
//  - ascii_mode/set_ascii_mode report/force Chinese(0)/English(1); a mode
//    change runs the core Shift transition (a pending preedit is committed
//    exactly like Enter). NOTE: process_key ALSO toggles the mode on a Shift
//    press keysym; this shell consumes Shift press AND release itself
//    (release-side toggle) and never forwards Shift to process_key
//    (pick ONE mechanism).
//  - Returned strings are UTF-8, NUL-terminated, never nullptr, and valid
//    only until the next ior_* call on the same engine. Never free them;
//    copy into std::string if the text must survive.
//  - candidate_delete removes the learned entry behind a page-local
//    candidate (delete-on-click); the composition stays intact and the
//    host saves the userdb itself. Dictionary-only hits return 1.
//  - userdb_save/load/decay persist and age the learned dictionary.
//    save = 0 ok / 2 IO / -1 null(engine|path); load = 0 ok / 1 file
//    missing (non-fatal, engine keeps its state) / 2 IO / 3 format /
//    -1 null; decay = 0 ok / -1 null, half_life_secs == 0 is legal and
//    changes nothing. load only merges into the user dictionary — preedit,
//    commit and mode are untouched. Paths are NUL-terminated (raw bytes).
//  - The engine is single-threaded (fcitx5 main loop only).
// ---------------------------------------------------------------------------
extern "C" {
typedef struct IorEngineC IorEngineC;

IorEngineC* ior_engine_new(void);
void ior_engine_free(IorEngineC* engine);
void ior_engine_reset(IorEngineC* engine);
int32_t ior_engine_process_key(IorEngineC* engine, uint32_t keysym);
const char* ior_engine_preedit(const IorEngineC* engine);
uint32_t ior_engine_candidate_count(const IorEngineC* engine);
const char* ior_engine_candidate(const IorEngineC* engine, uint32_t index);
const char* ior_engine_take_commit(IorEngineC* engine);
int32_t ior_engine_page_next(IorEngineC* engine);
int32_t ior_engine_page_prev(IorEngineC* engine);
uint32_t ior_engine_page_info(const IorEngineC* engine);
// -1 prev / 1 next / 0 not a page key (config: [engine] prev/next_page_keys)
int32_t ior_engine_page_key_direction(const IorEngineC* engine, uint32_t keysym);
const char* ior_engine_select(IorEngineC* engine, uint32_t page_local_index);
// Delete-on-click counterpart of select: removes the learned entry
// behind the page-local candidate, composition untouched. 0 deleted /
// 1 not a learned word (dictionary hits are read-only) / 2 out of range
// / -1 null. The host persists via userdb_save right after.
int32_t ior_engine_candidate_delete(IorEngineC* engine, uint32_t page_local_index);
uint32_t ior_engine_ascii_mode(const IorEngineC* engine);
uint32_t ior_engine_set_ascii_mode(IorEngineC* engine, uint32_t enable);
// Full-width (全角) mode: 0 half (default) / 1 full. Setting it never
// touches a pending preedit; in full mode idle ASCII keys commit
// full-width forms (Chinese mode: digits/space/uppercase, English mode:
// everything printable).
uint32_t ior_engine_full_width(const IorEngineC* engine);
uint32_t ior_engine_set_full_width(IorEngineC* engine, uint32_t enable);
int32_t ior_engine_userdb_save(IorEngineC* engine, const char* path);
int32_t ior_engine_userdb_load(IorEngineC* engine, const char* path);
int32_t ior_engine_userdb_decay(IorEngineC* engine, uint32_t elapsed_secs,
                                uint32_t half_life_secs);
// Voice input (ABI v3: toggle sessions). State codes: 0 idle,
// 1 recording, 2 finalizing, 3 error (last session failed;
// last_error carries the one-line reason until the next session starts
// or cancel dismisses it). hotkey_keysym returns 0 while voice input is
// disabled (a keysym of 0 never matches a real key; the shell drops
// NoSymbol events). mods uses the fcitx KeyState bits (Ctrl = 1<<2).
// start: first hotkey press, idle or error -> recording (capture + live
// transcript/answer preview);
// surrounding/cursor are kept for ABI compatibility and ignored (the
// prompt carries no cursor context). finish: second hotkey press,
// recording -> finalizing (final ASR on the full audio, then one polish
// round only while polish is armed). cancel: Esc/focus loss, aborts
// without committing. poll returns 1 exactly once per finished session
// -> take_text. While recording, partial_text is the current best
// answer (panel preedit; empty while polish is unarmed) and
// transcript_text the raw transcript (aux line), both display-only.
// Polish hotkey (voice.polish_hotkey, ctrl+1 by default):
// polish_hotkey_keysym/mods/name report (0, 0) / "" while unusable
// (voice disabled, llm.enabled = false or a dead hotkey spec). polish is
// the key press during a recording: it flips the armed flag and returns
// the new value (1 = every live round and the final round run one
// stateless LLM polish request, 0 = raw transcripts and the model is
// never called); outside recording it is a no-op returning 0 (the shell
// forwards the key there). polish_armed reads the flag.
// Strings follow the shared lifetime rule (until the next ior_* call).
uint32_t ior_engine_voice_hotkey_keysym(const IorEngineC* engine);
uint32_t ior_engine_voice_hotkey_mods(const IorEngineC* engine);
const char* ior_engine_voice_hotkey_name(const IorEngineC* engine);
uint32_t ior_engine_voice_state(const IorEngineC* engine);
uint32_t ior_engine_voice_start(IorEngineC* engine, const char* surrounding,
                                uint32_t cursor);
uint32_t ior_engine_voice_finish(IorEngineC* engine);
uint32_t ior_engine_voice_cancel(IorEngineC* engine);
uint32_t ior_engine_voice_poll(IorEngineC* engine);
const char* ior_engine_voice_partial_text(const IorEngineC* engine);
const char* ior_engine_voice_transcript_text(const IorEngineC* engine);
const char* ior_engine_voice_take_text(IorEngineC* engine);
const char* ior_engine_voice_last_error(const IorEngineC* engine);
// Polish toggle (ABI v3, additive): see the voice block above.
uint32_t ior_engine_voice_polish_hotkey_keysym(const IorEngineC* engine);
uint32_t ior_engine_voice_polish_hotkey_mods(const IorEngineC* engine);
const char* ior_engine_voice_polish_hotkey_name(const IorEngineC* engine);
uint32_t ior_engine_voice_polish(IorEngineC* engine);
uint32_t ior_engine_voice_polish_armed(const IorEngineC* engine);
uint32_t ior_engine_abi_version(void);
} // extern "C"

#include <fcitx/action.h>
namespace fcitx {
class Instance;
} // namespace fcitx
#include <fcitx/addonfactory.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputmethodengine.h>
#include <fcitx/text.h>

#include <memory>

// Panel-hint durations: 1s for mode toggles, 8s for voice errors.
constexpr uint64_t kModeHintUsec = 1'000'000;
constexpr uint64_t kVoiceErrorUsec = 8'000'000;
// Voice state codes of ior_engine_voice_state (shared by ioraddon.cpp
// and voice_keys.cpp).
constexpr uint32_t kVoiceRecordingState = 1;
constexpr uint32_t kVoiceFinalizingState = 2;
constexpr uint32_t kVoiceErrorState = 3;

namespace fcitx {
class InputContext;
class KeyEvent;
class EventLoop;
class EventSourceTime;
} // namespace fcitx

// One shared engine instance across all input contexts is an accepted M0
// simplification; per-IC state lands in M1.
class IorEngine final : public fcitx::InputMethodEngine {
public:
    // instance registers the status-area action (tray / candidate
    // window); eventLoop drives the 50ms voice-poll timer (either may be
    // null in tests: the action is skipped and voice results then arrive
    // only on the next key event).
    explicit IorEngine(fcitx::Instance* instance = nullptr,
                       fcitx::EventLoop* eventLoop = nullptr);
    ~IorEngine() override;

    void keyEvent(const fcitx::InputMethodEntry& entry,
                  fcitx::KeyEvent& keyEvent) override;
    void reset(const fcitx::InputMethodEntry& entry,
               fcitx::InputContextEvent& event) override;
    // Re-adds the width toggle to the input context's status area (the
    // area is cleared before every activate).
    void activate(const fcitx::InputMethodEntry& /*entry*/,
                  fcitx::InputContextEvent& event) override;

    // Refreshes preedit + candidate list from the engine state. Public so
    // candidate words can refresh the panel after a mouse selection.
    void updateUI(fcitx::InputContext& ic);

    // Persists the learned dictionary (snapshot == compaction). Public so
    // candidate words can persist after a mouse selection, exactly like
    // the keyboard commit paths. Failures are silent.
    void saveUserdb();

    // Delete-learned-word mode (public for IorCandidateWord): while on,
    // a candidate click deletes the learned entry instead of committing.
    bool inDeleteMode() const { return deleteMode_; }
    // Leaves delete mode without side effects (panel keeps composing).
    void exitDeleteMode() { deleteMode_ = false; }

    // Drains the voice worker and commits a finished transcript to the
    // last input context (called by the poll timer and after hotkeys).
    void pollVoice();

    // Brief panel hint after a mode toggle ("Chinese"/"English" on
    // Shift, "Full-width"/"Half-width" on the status-area action);
    // a one-shot timer clears it (replacing a pending one). `usec` is
    // the hint duration (default 1s; voice errors stay 8s).
    void showHint(fcitx::InputContext& ic, const std::string& text,
                  uint64_t usec = kModeHintUsec);
    // Arms the one-shot timer that dismisses a shown voice error (the
    // panel paints it, this clears state + panel 8s later). Only the
    // transition into the error state arms it.
    void armVoiceErrorClear(fcitx::InputContext& ic);

private:
    IorEngineC* raw_;
    // Voice hotkey (voice_keys.cpp), toggle semantics: a press in idle/
    // error starts a recording, in recording finishes it, in finalizing
    // cancels; a release only ends the press/release pairing (X11
    // auto-repeat). Compares key sym + exact modifier bits against the
    // configured [voice] hotkey (default ctrl+grave). Returns true when
    // the event was consumed.
    bool handleVoiceHotkey(fcitx::InputContext* ic, fcitx::KeyEvent& keyEvent);
    // Polish toggle (voice_keys.cpp): the configured [voice]
    // polish_hotkey (default ctrl+1), consumed only while recording —
    // it flips ior_engine_voice_polish. Everywhere else the key stays
    // the application's own shortcut. Returns true when consumed.
    bool handleVoicePolishKey(fcitx::InputContext* ic, fcitx::KeyEvent& keyEvent);
    // Recording-state aux hint naming the configured keys: "再按 ctrl+`
    // 上屏 · ctrl+1 润色 · Esc 取消" (the polish part follows the armed
    // flag and is omitted while the polish hotkey is unusable).
    std::string recordingHint() const;
    // Status-area callback: flips the engine's full-width flag and
    // refreshes the action's check state + panel hint.
    void toggleWidth(fcitx::InputContext* ic);
    // Status-area callback: enters the one-shot delete-learned-word
    // mode (a second click while it is on cancels it).
    void toggleDeleteMode(fcitx::InputContext* ic);
    // Where a finished voice transcript is committed. Like the shared
    // engine itself, one IC is an accepted simplification (M0). Watched
    // (never a raw pointer): the poll timer outlives input contexts, and
    // a destroyed IC must not be dereferenced from the timer callback.
    fcitx::TrackableObjectReference<fcitx::InputContext> lastIc_;
    // Last live answer/transcript rendered by pollVoice; only a changed
    // pair repaints the panel (the poll timer runs every 50ms).
    std::string voiceAnswer_;
    std::string voiceTranscript_;
    // Last voice state rendered by updateUI: entering state 3 (error)
    // arms the dismiss timer exactly once per failure.
    uint32_t voiceStateSeen_ = 0;
    // One-shot dismissal of a shown voice error (replaces any pending).
    std::unique_ptr<fcitx::EventSourceTime> voiceErrorEvent_;
    // 50ms timer polling ior_engine_voice_poll so transcripts land even
    // without further key events.
    std::unique_ptr<fcitx::EventSourceTime> voicePollEvent_;
    // X11 auto-repeat emits release+press pairs: a press of the same key
    // within the repeat window after a release we consumed is a repeat
    // and is swallowed (no state transition). Monotonic usec of that
    // release, 0 = no window; one per voice key, so a ctrl+1 release
    // never swallows a ctrl+` press and both keys may repeat at once.
    uint64_t voiceHotkeyReleasedAtUsec_ = 0;
    uint64_t voicePolishReleasedAtUsec_ = 0;
    // Voice-hotkey press/release pairing: a press while the key is
    // physically down is an auto-repeat (input methods repeating
    // press-only, e.g. Wayland) and must be swallowed — with toggle
    // semantics every repeat would otherwise finish the recording at
    // once. Cleared by a release of the hotkey key only; reset() (focus
    // change) cancels the session but keeps the flag, so the repeats of
    // the aborted hold stay swallowed in the new window. Accepted cost:
    // a release lost to the focus change leaves the flag set and the
    // next real press is swallowed once.
    bool voiceHotkeyDown_ = false;
    // Same pairing for the polish key, set only by an accepted press
    // (recording): a held ctrl+1 must not flip polish twice. Cleared by
    // any release of that key and by reset() (outside a recording the
    // key is not ours to hold).
    bool voicePolishKeyDown_ = false;
    // The fcitx5 event loop (null in tests): drives the voice poll and
    // the mode-hint timers.
    fcitx::EventLoop* eventLoop_ = nullptr;
    // The fcitx5 instance (null in tests): owns the action registry the
    // width toggle registers into.
    fcitx::Instance* instance_ = nullptr;
    // One-shot removal of the mode hint (assigning a fresh timer
    // cancels a pending one).
    std::unique_ptr<fcitx::EventSourceTime> modeHintEvent_;
    // Full-width toggle shown in the status area (tray icon menu and the
    // tray icon menu); null when instance_ is null.
    std::unique_ptr<fcitx::SimpleAction> widthAction_;
    // One-shot "delete learned word" mode, entered from the status-area
    // action (tray icon menu): the next candidate click
    // deletes the learned entry instead of committing. Exits on that
    // click, on any key press (Esc is consumed, others fall through) or
    // on reset. Hover highlighting is the UI's own; only clicks reach
    // the engine.
    bool deleteMode_ = false;
    std::unique_ptr<fcitx::SimpleAction> deleteAction_;
    // Shift-as-toggle tracking: a Shift press only flips the mode if no
    // other key was pressed while it was held (i.e. it was not used as a
    // modifier). The toggle itself runs on Shift RELEASE through
    // ior_engine_set_ascii_mode. Both Shift press and release events are
    // consumed by this shell — never forwarded to ior_engine_process_key
    // (which would toggle a second time), and never left for fcitx5's
    // global AltTriggerKeys (Shift_L by default) to steal.
    bool shiftDown_ = false;
    bool shiftUsed_ = false;
};

// Selectable candidate word; select() commits through ior_engine_select
// with the candidate's page-local index, so commit/learn logic stays in
// Rust and clicking works on every page (no synthetic digit keys).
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
