// Standalone unit tests for voice_panel.{h,cpp} (no fcitx5 headers needed).
#include "voice_panel.h"

#include <cstdlib>
#include <iostream>
#include <string>
#include <vector>

namespace {

int gFailures = 0;

void expect(bool cond, const std::string& label, const std::string& detail) {
    if (!cond) {
        std::cerr << "[FAIL] " << label << ": " << detail << "\n";
        ++gFailures;
    }
}

std::string flatten(const std::vector<ior::VoiceTextSpan>& spans) {
    std::string out;
    for (const auto& s : spans) {
        out += s.text;
    }
    return out;
}

std::vector<std::string> splitLines(const std::string& s) {
    std::vector<std::string> lines;
    size_t start = 0;
    while (true) {
        const size_t nl = s.find('\n', start);
        if (nl == std::string::npos) {
            lines.push_back(s.substr(start));
            break;
        }
        lines.push_back(s.substr(start, nl - start));
        start = nl + 1;
    }
    return lines;
}

void testRecordingIdleAndLiveTranscript() {
    ior::VoicePanelInput in;
    in.state = ior::kVoiceStateRecording;
    in.hotkeyName = "ctrl+`";
    in.polishHotkeyName = "ctrl+1";

    const auto empty = ior::buildVoicePanelLayout(in);
    expect(flatten(empty.header) ==
               "录音中 · 再按 ctrl+` 上屏 · ctrl+1 润色 · Esc 取消",
           "recording_idle_header", flatten(empty.header));
    expect(!empty.header.empty() && empty.header[0].bold,
           "recording_status_bold", "first span should be bold");
    expect(empty.rows.empty(), "recording_idle_no_rows",
           std::to_string(empty.rows.size()));

    // Live transcript lives in its own row below the header — never glued onto
    // "Esc 取消".
    in.transcript = "今天天气很好，我们一起去公园散步吧";
    const auto live = ior::buildVoicePanelLayout(in);
    expect(flatten(live.header) ==
               "录音中 · 再按 ctrl+` 上屏 · ctrl+1 润色 · Esc 取消",
           "recording_live_header_unchanged", flatten(live.header));
    expect(live.rows.size() == 1, "recording_live_one_row",
           std::to_string(live.rows.size()));
    if (!live.rows.empty()) {
        expect(flatten(live.rows[0]) == in.transcript, "recording_live_body",
               flatten(live.rows[0]));
    }
}

void testRecordingWithoutPolishHotkey() {
    ior::VoicePanelInput in;
    in.state = ior::kVoiceStateRecording;
    in.hotkeyName = "ctrl+`";
    in.polishHotkeyName = "";
    const auto layout = ior::buildVoicePanelLayout(in);
    expect(flatten(layout.header) == "录音中 · 再按 ctrl+` 上屏 · Esc 取消",
           "recording_no_polish_key", flatten(layout.header));
}

void testRecordingPolishArmedAndDedup() {
    ior::VoicePanelInput in;
    in.state = ior::kVoiceStateRecording;
    in.polishArmed = true;
    in.hotkeyName = "ctrl+`";
    in.polishHotkeyName = "ctrl+1";
    in.transcript = "今天天气很好我们去公园吧";

    // Armed before first LLM answer: keep raw transcript labeled as 原文.
    const auto waiting = ior::buildVoicePanelLayout(in);
    expect(flatten(waiting.header) ==
               "录音中·润色 · 再按 ctrl+` 上屏 · ctrl+1 取消润色 · Esc 取消",
           "armed_waiting_header", flatten(waiting.header));
    expect(waiting.rows.size() == 1 &&
               flatten(waiting.rows[0]) == "原文：今天天气很好我们去公园吧",
           "armed_waiting_row",
           waiting.rows.empty() ? "<empty>" : flatten(waiting.rows[0]));

    // Armed with both answer and distinct transcript: two stacked rows.
    in.answer = "今天天气很好，我们去公园吧。";
    const auto both = ior::buildVoicePanelLayout(in);
    expect(both.rows.size() == 2, "armed_both_two_rows",
           std::to_string(both.rows.size()));
    if (both.rows.size() == 2) {
        expect(flatten(both.rows[0]) == "润色：今天天气很好，我们去公园吧。",
               "armed_answer_row", flatten(both.rows[0]));
        expect(both.rows[0][0].bold && !both.rows[0][1].bold,
               "armed_answer_label_bold", "only prefix label should be bold");
        expect(flatten(both.rows[1]) == "原文：今天天气很好我们去公园吧",
               "armed_transcript_row", flatten(both.rows[1]));
    }

    // Identical normalized answer and transcript: suppress duplicate 原文 row.
    in.transcript = "  今天天气很好，\n我们去公园吧。 ";
    in.answer = "今天天气很好， 我们去公园吧。";
    const auto dedup = ior::buildVoicePanelLayout(in);
    expect(dedup.rows.size() == 1, "armed_dedup_single_row",
           std::to_string(dedup.rows.size()));
}

void testFinalizingStates() {
    ior::VoicePanelInput in;
    in.state = ior::kVoiceStateFinalizing;

    // Empty preview: no duplicated "整理中…整理中…".
    const auto empty = ior::buildVoicePanelLayout(in);
    expect(flatten(empty.header) == "整理中… · Esc 取消",
           "finalizing_empty_header", flatten(empty.header));
    expect(empty.rows.empty(), "finalizing_empty_no_rows",
           std::to_string(empty.rows.size()));

    // Keeps last live transcript visible until commit or first streaming delta.
    in.transcript = "请帮我把这篇文章整理一下";
    const auto withTranscript = ior::buildVoicePanelLayout(in);
    expect(withTranscript.rows.size() == 1 &&
               flatten(withTranscript.rows[0]) == in.transcript,
           "finalizing_keeps_transcript",
           withTranscript.rows.empty() ? "<empty>"
                                       : flatten(withTranscript.rows[0]));

    // Streaming final polish answer keeps 原文 below 润色 so the panel width
    // stays steady while tokens stream in (matching the recording layout).
    in.answer = "请帮我整理一下这篇文章。";
    const auto streaming = ior::buildVoicePanelLayout(in);
    expect(streaming.rows.size() == 2, "finalizing_streaming_two_rows",
           std::to_string(streaming.rows.size()));
    if (streaming.rows.size() == 2) {
        expect(flatten(streaming.rows[0]) == "润色：请帮我整理一下这篇文章。",
               "finalizing_streaming_answer", flatten(streaming.rows[0]));
        expect(flatten(streaming.rows[1]) == "原文：请帮我把这篇文章整理一下",
               "finalizing_streaming_transcript", flatten(streaming.rows[1]));
    }

    // Identical final answer and transcript suppress the duplicate 原文 row,
    // and layout equality distinguishes distinct renders for repaint dedup.
    in.answer = in.transcript;
    const auto same = ior::buildVoicePanelLayout(in);
    expect(same.rows.size() == 1 &&
               flatten(same.rows[0]) == "润色：请帮我把这篇文章整理一下",
           "finalizing_dedup_single_row",
           same.rows.empty() ? "<empty>" : flatten(same.rows[0]));
    expect(streaming == ior::buildVoicePanelLayout(ior::VoicePanelInput{
                            ior::kVoiceStateFinalizing, false, "", "",
                            "请帮我整理一下这篇文章。",
                            "请帮我把这篇文章整理一下", ""}),
           "layout_equality_same", "identical inputs should compare equal");
    expect(streaming != same, "layout_equality_diff",
           "distinct layouts should compare unequal");
}

void testErrorStateAndHeadTruncation() {
    ior::VoicePanelInput in;
    in.state = ior::kVoiceStateError;
    in.hotkeyName = "ctrl+`";
    in.error = "";

    const auto fallback = ior::buildVoicePanelLayout(in);
    expect(flatten(fallback.header) == "语音失败 · 再按 ctrl+` 重试 · Esc 关闭",
           "error_header", flatten(fallback.header));
    expect(fallback.rows.size() == 1 && flatten(fallback.rows[0]) == "failed",
           "error_empty_fallback",
           fallback.rows.empty() ? "<empty>" : flatten(fallback.rows[0]));

    in.error =
        "all ASR engines failed: http connect 192.168.1.2:8000: connection "
        "refused (os error 111); extra trailing context that keeps going past "
        "three wrapped lines so head truncation appends an ellipsis cleanly";
    const auto longErr = ior::buildVoicePanelLayout(in);
    expect(longErr.rows.size() == 1, "error_long_single_block",
           std::to_string(longErr.rows.size()));
    if (!longErr.rows.empty()) {
        const auto text = flatten(longErr.rows[0]);
        const auto lines = splitLines(text);
        expect(lines.size() == ior::kVoiceErrorMaxLines,
               "error_long_line_cap", std::to_string(lines.size()));
        expect(text.rfind("all ASR engines failed:", 0) == 0,
               "error_keeps_head", text);
        expect(lines.back().size() >= 3 &&
                   lines.back().substr(lines.back().size() - 3) == "…",
               "error_ends_with_ellipsis", lines.back());
    }
}

void testWrappingNormalizationAndTailCap() {
    // Whitespace / newline normalization.
    expect(ior::normalizeVoiceInlineText("  第一行\r\n\t第二行   第三行  ") ==
               "第一行 第二行 第三行",
           "normalize_whitespace",
           ior::normalizeVoiceInlineText("  第一行\r\n\t第二行   第三行  "));

    // Closing punctuation hangs instead of starting line 2.
    const std::string punct = "甲乙丙丁戊。己";
    const auto wrappedPunct = ior::wrapVoiceBlock(punct, 10, 0, 4, true);
    expect(wrappedPunct == "甲乙丙丁戊。\n己", "closing_punct_hang",
           wrappedPunct);

    // ASCII word boundary wrapping avoids chopping short words mid-token.
    const auto wrappedAscii =
        ior::wrapVoiceBlock("hello world again", 10, 0, 4, true);
    expect(wrappedAscii == "hello\nworld\nagain", "ascii_word_wrap",
           wrappedAscii);

    // Long live CJK stream keeps the tail with leading ellipsis and caps lines.
    std::string longCjk;
    for (int i = 0; i < 160; ++i) {
        longCjk += "语";
    }
    longCjk += "末尾";
    const auto capped = ior::wrapVoiceBlock(longCjk, ior::kVoiceWrapCols, 6,
                                            ior::kVoicePrimaryMaxLines, true);
    const auto lines = splitLines(capped);
    expect(lines.size() == ior::kVoicePrimaryMaxLines, "tail_cap_line_count",
           std::to_string(lines.size()));
    expect(capped.rfind("…", 0) == 0, "tail_cap_leading_ellipsis", capped);
    expect(lines.back().find("末尾") != std::string::npos,
           "tail_cap_preserves_latest_words", lines.back());

    // Malformed UTF-8 bytes must not loop or crash.
    const std::string bad("\xFF\xFE中文\x80ok", 11);
    const auto safe = ior::wrapVoiceBlock(bad, 8, 0, 2, true);
    expect(!safe.empty(), "malformed_utf8_safe", "empty output");
}

void testOpencoderPanelLayouts() {
    ior::OpencoderPanelInput in;
    in.state = ior::kOpencoderStateListening;
    in.sessionOpen = true;
    in.hotkeyName = "ctrl+k";

    const auto idle = ior::buildOpencoderPanelLayout(in);
    expect(flatten(idle.header) == "OpenCoder·监听中 · 说话自动执行 · ctrl+k 退出",
           "oc_listening_header", flatten(idle.header));
    expect(idle.rows.empty(), "oc_listening_no_rows",
           std::to_string(idle.rows.size()));

    in.speaking = true;
    in.liveTranscript = "帮我打开浏览器";
    const auto speaking = ior::buildOpencoderPanelLayout(in);
    expect(flatten(speaking.header) ==
               "OpenCoder·说话中 · Enter 立即发送 · Esc 中断 · ctrl+k 退出",
           "oc_speaking_header", flatten(speaking.header));
    expect(speaking.rows.size() == 1 &&
               flatten(speaking.rows[0]) == "听写：帮我打开浏览器",
           "oc_speaking_row",
           speaking.rows.empty() ? "<empty>" : flatten(speaking.rows[0]));

    in.speaking = false;
    in.liveTranscript.clear();
    in.state = ior::kOpencoderStateRunning;
    in.queuedCount = 1;
    in.command = "打开浏览器";
    in.output = "bash google-chrome &";
    const auto running = ior::buildOpencoderPanelLayout(in);
    expect(flatten(running.header) ==
               "OpenCoder·执行中(+1)… · Esc 中断 · ctrl+k 退出",
           "oc_running_header", flatten(running.header));
    expect(running.rows.size() == 2, "oc_running_two_rows",
           std::to_string(running.rows.size()));
    if (running.rows.size() == 2) {
        expect(flatten(running.rows[0]) == "指令：打开浏览器", "oc_running_cmd",
               flatten(running.rows[0]));
        expect(flatten(running.rows[1]) == "执行：bash google-chrome &",
               "oc_running_progress", flatten(running.rows[1]));
    }

    in.state = ior::kOpencoderStateListening;
    in.turnCount = 2;
    in.queuedCount = 0;
    in.output = "已为你打开浏览器";
    const auto done = ior::buildOpencoderPanelLayout(in);
    expect(flatten(done.header) ==
               "OpenCoder #2·监听中 · 说话自动执行 · ctrl+k 退出",
           "oc_done_header", flatten(done.header));
    expect(done.rows.size() == 2 &&
               flatten(done.rows[1]) == "回复：已为你打开浏览器",
           "oc_done_reply",
           done.rows.size() < 2 ? "<missing>" : flatten(done.rows[1]));

    in.state = ior::kOpencoderStateError;
    in.sessionOpen = false;
    in.command.clear();
    in.output.clear();
    in.error = "opencoder CLI not found";
    const auto fatal = ior::buildOpencoderPanelLayout(in);
    expect(flatten(fatal.header) ==
               "OpenCoder 失败 · 再按 ctrl+k 重试 · Esc 关闭",
           "oc_fatal_header", flatten(fatal.header));
    expect(fatal.rows.size() == 1 &&
               flatten(fatal.rows[0]) == "错误：opencoder CLI not found",
           "oc_fatal_row",
           fatal.rows.empty() ? "<empty>" : flatten(fatal.rows[0]));

    // Full-duplex speaking & barge-in panel states.
    ior::OpencoderPanelInput dup;
    dup.state = ior::kOpencoderStateSpeaking;
    dup.sessionOpen = true;
    dup.duplexEnabled = true;
    dup.ttsPlaying = true;
    dup.hotkeyName = "ctrl+k";
    dup.command = "查一下天气";
    dup.ttsText = "今天北京晴朗。";
    dup.output = "今天北京晴朗。微风。";
    const auto ttsPanel = ior::buildOpencoderPanelLayout(dup);
    expect(flatten(ttsPanel.header) ==
               "OpenCoder·播报中(全双工) · 说话即打断 · Esc 静音 · ctrl+k 退出",
           "oc_duplex_speaking_header", flatten(ttsPanel.header));
    expect(ttsPanel.rows.size() == 3 &&
               flatten(ttsPanel.rows[1]) == "播报：今天北京晴朗。",
           "oc_duplex_speaking_tts_row",
           ttsPanel.rows.size() < 2 ? "<missing>" : flatten(ttsPanel.rows[1]));

    dup.speaking = true;
    dup.liveTranscript = "不用了改查上海";
    const auto barge = ior::buildOpencoderPanelLayout(dup);
    expect(flatten(barge.header) ==
               "OpenCoder·打断听写中 · Enter 立即发送 · Esc 中断 · ctrl+k 退出",
           "oc_duplex_barge_header", flatten(barge.header));
}

} // namespace

int main() {
    testRecordingIdleAndLiveTranscript();
    testRecordingWithoutPolishHotkey();
    testRecordingPolishArmedAndDedup();
    testFinalizingStates();
    testErrorStateAndHeadTruncation();
    testWrappingNormalizationAndTailCap();
    testOpencoderPanelLayouts();
    if (gFailures != 0) {
        std::cerr << gFailures << " test(s) failed\n";
        return EXIT_FAILURE;
    }
    std::cout << "voice_panel_test: all checks passed\n";
    return EXIT_SUCCESS;
}
