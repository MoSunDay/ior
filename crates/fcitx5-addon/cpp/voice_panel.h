// Pure formatting and line-wrapping logic for the fcitx5 voice input panel.
//
// Kept free of fcitx5 headers so the layout rules (separating the top
// status/hotkey bar from the live transcript/answer preview, CJK display-width
// wrapping, tail/head line budgets, and whitespace normalization) can be unit
// tested standalone.
#ifndef FCITX5_IOR_VOICE_PANEL_H_
#define FCITX5_IOR_VOICE_PANEL_H_

#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace ior {

// Voice phase codes matching crates/ior-ffi/src/voice/mod.rs.
constexpr uint32_t kVoiceStateRecording = 1;
constexpr uint32_t kVoiceStateFinalizing = 2;
constexpr uint32_t kVoiceStateError = 3;

// OpenCoder continuous voice-control phase codes (`ior_engine_opencoder_state`).
constexpr uint32_t kOpencoderStateListening = 1;
constexpr uint32_t kOpencoderStateTranscribing = 2;
constexpr uint32_t kOpencoderStateRunning = 3;
constexpr uint32_t kOpencoderStateError = 4;
constexpr uint32_t kOpencoderStateSpeaking = 5;

// Panel column and line budgets (56 half-width columns == 28 CJK glyphs,
// closely matching the width of the top hotkey hint bar so the popup does not
// stretch horizontally while the user speaks).
constexpr size_t kVoiceWrapCols = 56;
constexpr size_t kVoicePrimaryMaxLines = 4;
constexpr size_t kVoiceSecondaryMaxLines = 2;
constexpr size_t kVoiceErrorMaxLines = 3;

struct VoiceTextSpan {
    std::string text;
    bool bold = false;

    bool operator==(const VoiceTextSpan& other) const {
        return bold == other.bold && text == other.text;
    }
    bool operator!=(const VoiceTextSpan& other) const {
        return !(*this == other);
    }
};

struct VoicePanelInput {
    uint32_t state = 0; // 1 recording, 2 finalizing, 3 error
    bool polishArmed = false;
    std::string hotkeyName;       // e.g. "ctrl+`"
    std::string polishHotkeyName; // e.g. "ctrl+1" or ""
    std::string answer;
    std::string transcript;
    std::string error;
};

struct VoicePanelLayout {
    // Top single-line status + hotkey bar (rendered in InputPanel::auxUp,
    // with preedit kept empty so auxUp and live text never collide on one row).
    std::vector<VoiceTextSpan> header;
    // Vertically stacked preview blocks below the top bar (rendered in a
    // vertical DisplayOnlyCandidateList with cursorIndex = -1). Each entry's
    // spans may include '\n' line breaks produced by column-width wrapping.
    std::vector<std::vector<VoiceTextSpan>> rows;

    bool operator==(const VoicePanelLayout& other) const {
        return header == other.header && rows == other.rows;
    }
    bool operator!=(const VoicePanelLayout& other) const {
        return !(*this == other);
    }
};

// Collapses ASCII control characters and runs of spaces into single spaces,
// trimming leading and trailing whitespace.
std::string normalizeVoiceInlineText(std::string_view input);

// Wraps UTF-8 text to fit within `maxCols` half-width columns (accounting for
// `firstLinePrefixCols` already occupied on line 0) and caps the output to
// `maxLines`. When `keepTail` is true, overflowing lines drop the older
// prefix and prepend "…" so live dictation always shows the latest words;
// when false, overflowing lines drop the suffix and append "…" (for errors).
std::string wrapVoiceBlock(std::string_view text, size_t maxCols,
                           size_t firstLinePrefixCols, size_t maxLines,
                           bool keepTail);

struct OpencoderPanelInput {
    uint32_t state = 0; // 1 listening, 2 transcribing, 3 running, 4 error, 5 speaking
    bool sessionOpen = false;
    bool speaking = false;
    bool duplexEnabled = false;
    bool ttsPlaying = false;
    uint32_t turnCount = 0;
    uint32_t queuedCount = 0;
    uint32_t bargeInCount = 0;
    std::string hotkeyName; // e.g. "ctrl+k"
    std::string liveTranscript;
    std::string command;
    std::string output;
    std::string ttsText;
    std::string aecMode;
    std::string error;
};

// Builds the header and body rows for an active voice phase (1/2/3).
VoicePanelLayout buildVoicePanelLayout(const VoicePanelInput& input);

// Builds the header and body rows for an active OpenCoder phase (1/2/3/4).
VoicePanelLayout buildOpencoderPanelLayout(const OpencoderPanelInput& input);

} // namespace ior

#endif // FCITX5_IOR_VOICE_PANEL_H_
