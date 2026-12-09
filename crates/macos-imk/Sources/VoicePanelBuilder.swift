// Pure snapshot builder for the macOS voice overlay panel, mirroring
// `crates/fcitx5-addon/cpp/voice_panel.cpp` so Linux and macOS show the exact
// same status badges, hotkey hints, and stacked polish/transcript blocks.

import Foundation

enum VoicePanelBuilder {
    static func build(raw: OpaquePointer, voiceState: UInt32) -> PanelSnapshot {
        let hotkey = copyCString(ior_engine_voice_hotkey_name(raw))
        let polishKey = copyCString(ior_engine_voice_polish_hotkey_name(raw))
        let armed = ior_engine_voice_polish_armed(raw) != 0
        let answer = normalizeInline(copyCString(ior_engine_voice_partial_text(raw)))
        let transcript = normalizeInline(copyCString(ior_engine_voice_transcript_text(raw)))
        let errorMsg = normalizeInline(copyCString(ior_engine_voice_last_error(raw)))

        var badge = ""
        var hint = ""
        var rows: [VoiceRow] = []

        if voiceState == UInt32(IOR_VOICE_STATE_RECORDING) {
            badge = armed ? "录音中·润色" : "录音中"
            if !hotkey.isEmpty { hint += " · 再按 \(hotkey) 上屏" }
            if !polishKey.isEmpty {
                hint += armed ? " · \(polishKey) 取消润色" : " · \(polishKey) 润色"
            }
            hint += " · Esc 取消"
            if !answer.isEmpty {
                rows.append(VoiceRow(label: "润色：", body: answer))
                if !transcript.isEmpty && transcript != answer {
                    rows.append(VoiceRow(label: "原文：", body: transcript))
                }
            } else if !transcript.isEmpty {
                rows.append(VoiceRow(label: armed ? "原文：" : "", body: transcript))
            }
        } else if voiceState == UInt32(IOR_VOICE_STATE_FINALIZING) {
            badge = "整理中…"
            hint = " · Esc 取消"
            if !answer.isEmpty {
                rows.append(VoiceRow(label: "润色：", body: answer))
                if !transcript.isEmpty && transcript != answer {
                    rows.append(VoiceRow(label: "原文：", body: transcript))
                }
            } else if !transcript.isEmpty {
                rows.append(VoiceRow(label: "", body: transcript))
            }
        } else {
            badge = "语音失败"
            if !hotkey.isEmpty { hint += " · 再按 \(hotkey) 重试" }
            hint += " · Esc 关闭"
            rows.append(VoiceRow(label: "", body: errorMsg.isEmpty ? "failed" : errorMsg))
        }

        return PanelSnapshot(
            preedit: "",
            aux: "",
            voiceHeaderBadge: badge,
            voiceHeaderHint: hint,
            voiceRows: rows,
            candidates: [],
            candidatesVisible: false,
            pageCurrent: 0,
            pageTotal: 0,
            isError: voiceState == UInt32(IOR_VOICE_STATE_ERROR),
            deleteMode: false
        )
    }

    static func copyCString(_ ptr: UnsafePointer<CChar>?) -> String {
        guard let ptr = ptr else { return "" }
        return String(cString: ptr)
    }

    private static func normalizeInline(_ raw: String) -> String {
        raw.split(whereSeparator: { $0.isWhitespace || $0.isNewline }).joined(separator: " ")
    }
}
