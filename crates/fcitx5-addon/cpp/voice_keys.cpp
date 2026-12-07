// ior fcitx5 addon: voice keys. The hotkey ([voice] hotkey, ctrl+` by
// default) is a toggle — press to start recording, press again to finish
// — and the polish key ([voice] polish_hotkey, ctrl+1 by default) flips
// LLM polish while recording. All state lives in the Rust engine; this
// file only pairs fcitx5 key events with the voice C ABI and keeps the
// panel and the journal in step (see README.md, 薄壳实现要点).
#include "ioraddon.h"

#include <fcitx-utils/event.h>
#include <fcitx/event.h>
#include <fcitx/inputcontext.h>

#include <cstdio>
#include <string>

namespace {
// X11 auto-repeat delivers a release immediately followed by a press of
// the same key. A press of that key within this window after a release
// we consumed is a repeat and is swallowed; a real key-up lets the
// window lapse silently (nothing happens at expiry). 50ms is above the
// normal repeat interval and far below any human re-press.
constexpr uint64_t kVoiceRepeatWindowUsec = 50'000;

// Modifier bits that must match the configured hotkey exactly; NumLock,
// CapsLock etc. are ignored.
constexpr uint32_t kModMask = (1u << 0) /*Shift*/ | (1u << 2) /*Ctrl*/ |
                              (1u << 3) /*Alt*/ | (1u << 6) /*Super*/;

uint32_t keySym(const fcitx::KeyEvent& keyEvent) {
    return static_cast<uint32_t>(keyEvent.key().sym());
}

// Opens the repeat window of one voice key at "now".
void openRepeatWindow(uint64_t& releasedAtUsec) {
    releasedAtUsec = fcitx::now(CLOCK_MONOTONIC);
}

// True when the window is open and "now" is still inside it. Either way
// the window is spent: it covers the single press of one repeat pair.
bool takeRepeatWindow(uint64_t& releasedAtUsec) {
    if (releasedAtUsec == 0) {
        return false;
    }
    const bool inside =
        fcitx::now(CLOCK_MONOTONIC) - releasedAtUsec < kVoiceRepeatWindowUsec;
    releasedAtUsec = 0;
    return inside;
}

bool modifiersMatch(const fcitx::KeyEvent& keyEvent, uint32_t mods) {
    return (keyEvent.key().states().toInteger() & kModMask) == mods;
}
} // namespace

bool IorEngine::handleVoiceHotkey(fcitx::InputContext* ic,
                                  fcitx::KeyEvent& keyEvent) {
    const uint32_t sym = keySym(keyEvent);
    if (sym == 0) {
        // NoSymbol (an xkb-unmapped key). 0 is also the keysym the engine
        // reports while a hotkey is disabled, so it must never match one.
        return false;
    }
    if (sym != ior_engine_voice_hotkey_keysym(raw_)) {
        return false; // other key, or voice input disabled (keysym 0)
    }
    if (keyEvent.isRelease()) {
        // A release never ends the recording (toggle semantics): it only
        // closes the press/release pairing and opens the repeat window,
        // modifiers notwithstanding (Ctrl rolling off first must not
        // leave the flag set). Only a release paired with a press we
        // consumed is ours; an orphan release belongs to the app.
        const bool wasDown = voiceHotkeyDown_;
        voiceHotkeyDown_ = false;
        if (!wasDown) {
            return false;
        }
        openRepeatWindow(voiceHotkeyReleasedAtUsec_);
        keyEvent.filterAndAccept();
        return true;
    }
    // A press while the key is physically down is an auto-repeat (X11
    // release+press pairs, Wayland press-only repeats): swallow it before
    // the modifier check, whatever the current modifiers are. Ctrl
    // rolling off first turns the repeats into plain "`" presses, which
    // must neither reach the app nor count as a second press.
    if (voiceHotkeyDown_ || takeRepeatWindow(voiceHotkeyReleasedAtUsec_)) {
        voiceHotkeyDown_ = true;
        keyEvent.filterAndAccept();
        return true;
    }
    if (!modifiersMatch(keyEvent, ior_engine_voice_hotkey_mods(raw_))) {
        return false; // e.g. plain ` or ctrl+shift+`: not the hotkey
    }
    voiceHotkeyDown_ = true;
    const uint32_t before = ior_engine_voice_state(raw_);
    if (before == kVoiceRecordingState) {
        ior_engine_voice_finish(raw_); // second press: final ASR (+ polish if armed)
    } else if (before == kVoiceFinalizingState) {
        ior_engine_voice_cancel(raw_); // press while finalizing cancels
    } else {
        // Idle or error (a new session dismisses the error). No cursor
        // context any more: both arguments are ignored by the engine.
        ior_engine_voice_start(raw_, nullptr, 0);
    }
    keyEvent.filterAndAccept();
    // Sample the state before pollVoice(): a session that already ended
    // (instant error, or a final answered meanwhile) is committed by it,
    // and the documented anchor must still show the transition.
    const uint32_t after = ior_engine_voice_state(raw_);
    pollVoice();
    // Journal anchor for the hotkey hop (X11 -> fcitx5 -> addon): every
    // accepted press leaves one traceable line. Without this, a hotkey
    // that never arrives looks identical to a dead one.
    fprintf(stderr, "ior: voice: hotkey press (state %u -> %u)\n", before, after);
    if (ic != nullptr) {
        updateUI(*ic);
    }
    return true;
}

bool IorEngine::handleVoicePolishKey(fcitx::InputContext* ic,
                                     fcitx::KeyEvent& keyEvent) {
    const uint32_t sym = keySym(keyEvent);
    if (sym == 0) {
        return false; // NoSymbol: same rule as the hotkey handler above
    }
    if (sym != ior_engine_voice_polish_hotkey_keysym(raw_)) {
        return false; // other key, or polish unusable (llm.enabled = false, ...)
    }
    if (keyEvent.isRelease()) {
        const bool wasDown = voicePolishKeyDown_;
        voicePolishKeyDown_ = false;
        if (!wasDown) {
            return false; // its press was the application's, so is this
        }
        openRepeatWindow(voicePolishReleasedAtUsec_);
        keyEvent.filterAndAccept();
        return true;
    }
    if (voicePolishKeyDown_ || takeRepeatWindow(voicePolishReleasedAtUsec_)) {
        // Auto-repeat of the held key: polish must not flip twice.
        voicePolishKeyDown_ = true;
        keyEvent.filterAndAccept();
        return true;
    }
    if (ior_engine_voice_state(raw_) != kVoiceRecordingState ||
        !modifiersMatch(keyEvent, ior_engine_voice_polish_hotkey_mods(raw_))) {
        return false; // the application's own ctrl+1 (tab switch etc.)
    }
    voicePolishKeyDown_ = true;
    // Flips the armed flag; the engine journals "polish (state 1 ->
    // armed=N)" and drops a shown answer on disarm.
    ior_engine_voice_polish(raw_);
    keyEvent.filterAndAccept();
    pollVoice(); // a final that landed meanwhile is committed, not lost
    if (ic != nullptr) {
        updateUI(*ic);
    }
    return true;
}

std::string IorEngine::recordingHint() const {
    // Copy FFI strings before the next ior_* call (lifetime rule).
    const std::string hotkey = ior_engine_voice_hotkey_name(raw_);
    const std::string polish = ior_engine_voice_polish_hotkey_name(raw_);
    const bool armed = ior_engine_voice_polish_armed(raw_) != 0;
    std::string hint = "再按 " + hotkey + " 上屏";
    if (!polish.empty()) {
        hint += armed ? " · " + polish + " 取消润色" : " · " + polish + " 润色";
    }
    return hint + " · Esc 取消";
}
