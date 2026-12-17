// Pure formatting and line-wrapping logic for the fcitx5 voice input panel.
#include "voice_panel.h"

#include <algorithm>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace ior {
namespace {

constexpr const char* kEllipsis = "\xE2\x80\xA6"; // U+2026 "…"
constexpr size_t kEllipsisCols = 2;

struct DecodedChar {
    uint32_t cp = 0;
    size_t len = 1;
};

// Decodes one UTF-8 scalar value at `pos`, falling back to a single raw byte
// on malformed input so callers always make forward progress without splitting
// valid multi-byte characters.
DecodedChar decodeUtf8(std::string_view s, size_t pos) {
    const auto b0 = static_cast<unsigned char>(s[pos]);
    if (b0 < 0x80) {
        return {b0, 1};
    }
    auto isCont = [&](size_t idx) {
        return idx < s.size() &&
               (static_cast<unsigned char>(s[idx]) & 0xC0) == 0x80;
    };
    if ((b0 & 0xE0) == 0xC0 && isCont(pos + 1)) {
        const uint32_t cp =
            ((b0 & 0x1Fu) << 6) |
            (static_cast<unsigned char>(s[pos + 1]) & 0x3Fu);
        if (cp >= 0x80) {
            return {cp, 2};
        }
    } else if ((b0 & 0xF0) == 0xE0 && isCont(pos + 1) && isCont(pos + 2)) {
        const uint32_t cp =
            ((b0 & 0x0Fu) << 12) |
            ((static_cast<unsigned char>(s[pos + 1]) & 0x3Fu) << 6) |
            (static_cast<unsigned char>(s[pos + 2]) & 0x3Fu);
        if (cp >= 0x800 && !(cp >= 0xD800 && cp <= 0xDFFF)) {
            return {cp, 3};
        }
    } else if ((b0 & 0xF8) == 0xF0 && isCont(pos + 1) && isCont(pos + 2) &&
               isCont(pos + 3)) {
        const uint32_t cp =
            ((b0 & 0x07u) << 18) |
            ((static_cast<unsigned char>(s[pos + 1]) & 0x3Fu) << 12) |
            ((static_cast<unsigned char>(s[pos + 2]) & 0x3Fu) << 6) |
            (static_cast<unsigned char>(s[pos + 3]) & 0x3Fu);
        if (cp >= 0x10000 && cp <= 0x10FFFF) {
            return {cp, 4};
        }
    }
    return {0xFFFDu, 1};
}

// Conservative East Asian display width (0 combining, 2 CJK/fullwidth/emoji,
// 1 narrow). Used only for soft line-wrapping inside the floating popup.
size_t codepointCols(uint32_t cp) {
    if ((cp >= 0x0300 && cp <= 0x036F) || (cp >= 0x200B && cp <= 0x200F) ||
        (cp >= 0xFE00 && cp <= 0xFE0F) || cp == 0xFEFF) {
        return 0;
    }
    if ((cp >= 0x1100 && cp <= 0x115F) || cp == 0x2014 || cp == 0x2026 ||
        (cp >= 0x2E80 && cp <= 0x303E) || (cp >= 0x3040 && cp <= 0xA4CF) ||
        (cp >= 0xAC00 && cp <= 0xD7A3) || (cp >= 0xF900 && cp <= 0xFAFF) ||
        (cp >= 0xFE10 && cp <= 0xFE6F) || (cp >= 0xFF00 && cp <= 0xFF60) ||
        (cp >= 0xFFE0 && cp <= 0xFFE6) || (cp >= 0x1F300 && cp <= 0x1FAFF) ||
        (cp >= 0x20000 && cp <= 0x3FFFD)) {
        return 2;
    }
    return 1;
}

size_t textCols(std::string_view s) {
    size_t cols = 0;
    for (size_t pos = 0; pos < s.size();) {
        const auto ch = decodeUtf8(s, pos);
        cols += codepointCols(ch.cp);
        pos += ch.len;
    }
    return cols;
}

bool isAsciiWordChar(uint32_t cp) {
    return (cp >= '0' && cp <= '9') || (cp >= 'A' && cp <= 'Z') ||
           (cp >= 'a' && cp <= 'z') || cp == '_' || cp == '-' || cp == '\'';
}

// Closing punctuation that looks awkward orphaned at the start of a wrapped
// line; allowed a 2-column optical hang at the end of the previous line.
bool isClosingPunct(uint32_t cp) {
    switch (cp) {
    case ',':
    case '.':
    case '!':
    case '?':
    case ';':
    case ':':
    case ')':
    case ']':
    case '}':
    case 0x2019: // ’
    case 0x201D: // ”
    case 0x3001: // 、
    case 0x3002: // 。
    case 0x3009: // 〉
    case 0x300B: // 》
    case 0x300D: // 」
    case 0x300F: // 』
    case 0x3011: // 】
    case 0xFF01: // ！
    case 0xFF09: // ）
    case 0xFF0C: // ，
    case 0xFF1A: // ：
    case 0xFF1B: // ；
    case 0xFF1F: // ？
        return true;
    default:
        return false;
    }
}

std::string trimAsciiSpaces(std::string_view s) {
    size_t begin = 0;
    while (begin < s.size() && s[begin] == ' ') {
        ++begin;
    }
    size_t end = s.size();
    while (end > begin && s[end - 1] == ' ') {
        --end;
    }
    return std::string(s.substr(begin, end - begin));
}

// Drops leading codepoints until the remainder fits within `budgetCols`.
std::string trimFrontToCols(std::string_view s, size_t budgetCols) {
    size_t cols = textCols(s);
    size_t pos = 0;
    while (pos < s.size() && cols > budgetCols) {
        const auto ch = decodeUtf8(s, pos);
        const size_t w = codepointCols(ch.cp);
        cols = cols > w ? cols - w : 0;
        pos += ch.len;
    }
    while (pos < s.size() && s[pos] == ' ') {
        ++pos;
    }
    return std::string(s.substr(pos));
}

// Keeps the longest prefix of `s` fitting within `budgetCols`.
std::string trimBackToCols(std::string_view s, size_t budgetCols) {
    size_t cols = 0;
    size_t end = 0;
    for (size_t pos = 0; pos < s.size();) {
        const auto ch = decodeUtf8(s, pos);
        const size_t w = codepointCols(ch.cp);
        if (cols + w > budgetCols) {
            break;
        }
        cols += w;
        pos += ch.len;
        end = pos;
    }
    while (end > 0 && s[end - 1] == ' ') {
        --end;
    }
    return std::string(s.substr(0, end));
}

std::vector<std::string> splitWrappedLines(std::string_view text,
                                           size_t maxCols,
                                           size_t firstLinePrefixCols) {
    std::vector<std::string> lines;
    if (text.empty()) {
        return lines;
    }
    const size_t safeMax = std::max<size_t>(maxCols, 4);
    size_t pos = 0;
    while (pos < text.size()) {
        while (pos < text.size() && text[pos] == ' ') {
            ++pos;
        }
        if (pos >= text.size()) {
            break;
        }
        const size_t prefix = lines.empty() ? firstLinePrefixCols : 0;
        const size_t limit =
            safeMax > prefix + 4 ? safeMax - prefix : static_cast<size_t>(4);
        const size_t lineStart = pos;
        size_t cols = 0;
        size_t lastSpacePos = std::string_view::npos;
        size_t lastSpaceCols = 0;
        while (pos < text.size()) {
            const auto ch = decodeUtf8(text, pos);
            const size_t w = codepointCols(ch.cp);
            if (cols > 0 && cols + w > limit) {
                // Allow a single closing punctuation mark to hang on this line
                // instead of stranding it at the start of the next line.
                if (isClosingPunct(ch.cp) && cols + w <= limit + 2) {
                    pos += ch.len;
                } else if (isAsciiWordChar(ch.cp) &&
                           lastSpacePos != std::string_view::npos &&
                           lastSpaceCols * 2 >= limit) {
                    pos = lastSpacePos;
                }
                break;
            }
            if (ch.cp == ' ') {
                lastSpacePos = pos;
                lastSpaceCols = cols;
            }
            cols += w;
            pos += ch.len;
        }
        // Always advance at least one character even on narrow budgets.
        if (pos == lineStart) {
            pos += decodeUtf8(text, pos).len;
        }
        lines.push_back(
            trimAsciiSpaces(text.substr(lineStart, pos - lineStart)));
    }
    return lines;
}

std::vector<VoiceTextSpan> makeLabeledRow(std::string_view label,
                                          std::string_view body,
                                          size_t maxLines, bool keepTail) {
    const size_t prefixCols = textCols(label);
    const std::string wrapped =
        wrapVoiceBlock(body, kVoiceWrapCols, prefixCols, maxLines, keepTail);
    std::vector<VoiceTextSpan> spans;
    if (!label.empty()) {
        spans.push_back({std::string(label), true});
    }
    if (!wrapped.empty()) {
        spans.push_back({wrapped, false});
    }
    return spans;
}

std::string buildRecordingHintTail(const VoicePanelInput& input) {
    std::string hint;
    if (!input.hotkeyName.empty()) {
        hint += " · 再按 " + input.hotkeyName + " 上屏";
    }
    if (!input.polishHotkeyName.empty()) {
        hint += input.polishArmed ? " · " + input.polishHotkeyName + " 取消润色"
                                  : " · " + input.polishHotkeyName + " 润色";
    }
    hint += " · Esc 取消";
    return hint;
}

} // namespace

std::string normalizeVoiceInlineText(std::string_view input) {
    std::string out;
    out.reserve(input.size());
    bool pendingSpace = false;
    for (size_t i = 0; i < input.size(); ++i) {
        const auto byte = static_cast<unsigned char>(input[i]);
        if (byte <= 0x20 || byte == 0x7F) {
            if (!out.empty()) {
                pendingSpace = true;
            }
            continue;
        }
        if (pendingSpace) {
            out.push_back(' ');
            pendingSpace = false;
        }
        out.push_back(static_cast<char>(byte));
    }
    return out;
}

std::string wrapVoiceBlock(std::string_view text, size_t maxCols,
                           size_t firstLinePrefixCols, size_t maxLines,
                           bool keepTail) {
    const std::string clean = normalizeVoiceInlineText(text);
    if (clean.empty() || maxLines == 0) {
        return {};
    }
    auto lines = splitWrappedLines(clean, maxCols, firstLinePrefixCols);
    if (lines.size() > maxLines) {
        const size_t safeMax = std::max<size_t>(maxCols, 4);
        if (keepTail) {
            lines.erase(lines.begin(),
                        lines.begin() +
                            static_cast<std::ptrdiff_t>(lines.size() -
                                                        maxLines));
            const size_t budget =
                safeMax > firstLinePrefixCols + kEllipsisCols
                    ? safeMax - firstLinePrefixCols - kEllipsisCols
                    : 0;
            lines.front() =
                std::string(kEllipsis) + trimFrontToCols(lines.front(), budget);
        } else {
            lines.resize(maxLines);
            const size_t lastPrefix =
                maxLines == 1 ? firstLinePrefixCols : 0;
            const size_t budget =
                safeMax > lastPrefix + kEllipsisCols
                    ? safeMax - lastPrefix - kEllipsisCols
                    : 0;
            lines.back() =
                trimBackToCols(lines.back(), budget) + std::string(kEllipsis);
        }
    }
    std::string joined;
    for (size_t i = 0; i < lines.size(); ++i) {
        if (i > 0) {
            joined.push_back('\n');
        }
        joined += lines[i];
    }
    return joined;
}

VoicePanelLayout buildVoicePanelLayout(const VoicePanelInput& input) {
    VoicePanelLayout layout;
    const std::string cleanAnswer = normalizeVoiceInlineText(input.answer);
    const std::string cleanTranscript =
        normalizeVoiceInlineText(input.transcript);

    if (input.state == kVoiceStateRecording) {
        layout.header.push_back(
            {input.polishArmed ? "录音中·润色" : "录音中", true});
        layout.header.push_back({buildRecordingHintTail(input), false});
        if (!cleanAnswer.empty()) {
            layout.rows.push_back(makeLabeledRow(
                "润色：", cleanAnswer, kVoicePrimaryMaxLines, true));
            if (!cleanTranscript.empty() && cleanTranscript != cleanAnswer) {
                layout.rows.push_back(makeLabeledRow(
                    "原文：", cleanTranscript, kVoiceSecondaryMaxLines, true));
            }
        } else if (!cleanTranscript.empty()) {
            layout.rows.push_back(
                makeLabeledRow(input.polishArmed ? "原文：" : "",
                               cleanTranscript, kVoicePrimaryMaxLines, true));
        }
        return layout;
    }

    if (input.state == kVoiceStateFinalizing) {
        layout.header.push_back({"整理中…", true});
        layout.header.push_back({" · Esc 取消", false});
        if (!cleanAnswer.empty()) {
            layout.rows.push_back(makeLabeledRow(
                "润色：", cleanAnswer, kVoicePrimaryMaxLines, true));
            if (!cleanTranscript.empty() && cleanTranscript != cleanAnswer) {
                layout.rows.push_back(makeLabeledRow(
                    "原文：", cleanTranscript, kVoiceSecondaryMaxLines, true));
            }
        } else if (!cleanTranscript.empty()) {
            layout.rows.push_back(makeLabeledRow(
                "", cleanTranscript, kVoicePrimaryMaxLines, true));
        }
        return layout;
    }

    if (input.state == kVoiceStateError) {
        layout.header.push_back({"语音失败", true});
        std::string hint;
        if (!input.hotkeyName.empty()) {
            hint += " · 再按 " + input.hotkeyName + " 重试";
        }
        hint += " · Esc 关闭";
        layout.header.push_back({hint, false});
        const std::string cleanError = normalizeVoiceInlineText(input.error);
        layout.rows.push_back(makeLabeledRow(
            "", cleanError.empty() ? "failed" : cleanError, kVoiceErrorMaxLines,
            false));
    }
    return layout;
}

VoicePanelLayout buildOpencoderPanelLayout(const OpencoderPanelInput& input) {
    VoicePanelLayout layout;
    const std::string hk =
        input.hotkeyName.empty() ? "ctrl+k" : input.hotkeyName;
    const std::string cleanLive = normalizeVoiceInlineText(input.liveTranscript);
    const std::string cleanCmd = normalizeVoiceInlineText(input.command);
    const std::string cleanOut = normalizeVoiceInlineText(input.output);
    const std::string cleanTts = normalizeVoiceInlineText(input.ttsText);
    const std::string cleanErr = normalizeVoiceInlineText(input.error);

    if (input.state == kOpencoderStateListening) {
        std::string badge;
        if (input.speaking) {
            badge = "OpenCoder·说话中";
        } else if (input.turnCount > 0) {
            badge = "OpenCoder #" + std::to_string(input.turnCount) +
                    (input.duplexEnabled ? "·全双工监听" : "·监听中");
        } else {
            badge = input.duplexEnabled ? "OpenCoder·全双工监听"
                                        : "OpenCoder·监听中";
        }
        layout.header.push_back({badge, true});
        std::string hint =
            input.speaking
                ? (" · Enter 立即发送 · Esc 中断 · " + hk + " 退出")
                : (input.duplexEnabled
                       ? (" · 说话自动对话 · " + hk + " 退出")
                       : (" · 说话自动执行 · " + hk + " 退出"));
        layout.header.push_back({hint, false});
    } else if (input.state == kOpencoderStateSpeaking) {
        if (input.speaking) {
            layout.header.push_back({"OpenCoder·打断听写中", true});
            layout.header.push_back(
                {" · Enter 立即发送 · Esc 中断 · " + hk + " 退出", false});
        } else {
            layout.header.push_back({"OpenCoder·播报中(全双工)", true});
            layout.header.push_back(
                {" · 说话即打断 · Esc 静音 · " + hk + " 退出", false});
        }
    } else if (input.state == kOpencoderStateTranscribing) {
        layout.header.push_back({"OpenCoder·识别中…", true});
        layout.header.push_back({" · Esc 中断 · " + hk + " 退出", false});
    } else if (input.state == kOpencoderStateRunning) {
        std::string badge;
        if (input.ttsPlaying) {
            badge = "OpenCoder·执行/播报中…";
        } else if (input.queuedCount > 0) {
            badge = "OpenCoder·执行中(+" + std::to_string(input.queuedCount) +
                    ")…";
        } else {
            badge = "OpenCoder·执行中…";
        }
        layout.header.push_back({badge, true});
        std::string hint =
            input.ttsPlaying
                ? (" · 说话即打断 · Esc 中断 · " + hk + " 退出")
                : (" · Esc 中断 · " + hk + " 退出");
        layout.header.push_back({hint, false});
    } else if (input.state == kOpencoderStateError) {
        if (input.sessionOpen) {
            layout.header.push_back({"OpenCoder·出错", true});
            layout.header.push_back(
                {" · 继续说话重试 · Esc 清除 · " + hk + " 退出", false});
        } else {
            layout.header.push_back({"OpenCoder 失败", true});
            layout.header.push_back(
                {" · 再按 " + hk + " 重试 · Esc 关闭", false});
        }
    }

    if (!cleanLive.empty()) {
        layout.rows.push_back(makeLabeledRow(
            "听写：", cleanLive, kVoiceSecondaryMaxLines, true));
    }
    if (!cleanCmd.empty()) {
        layout.rows.push_back(makeLabeledRow(
            "指令：", cleanCmd, kVoiceSecondaryMaxLines, true));
    }
    if (!cleanTts.empty() && input.state != kOpencoderStateError) {
        layout.rows.push_back(makeLabeledRow(
            "播报：", cleanTts, kVoiceSecondaryMaxLines, true));
    }
    if (input.state == kOpencoderStateError) {
        layout.rows.push_back(makeLabeledRow(
            "错误：", cleanErr.empty() ? "failed" : cleanErr,
            kVoiceErrorMaxLines, false));
    } else if (!cleanOut.empty() && cleanOut != cleanTts) {
        const std::string_view label =
            input.state == kOpencoderStateRunning ? "执行：" : "回复：";
        layout.rows.push_back(
            makeLabeledRow(label, cleanOut, kVoicePrimaryMaxLines, true));
    }
    return layout;
}

} // namespace ior
