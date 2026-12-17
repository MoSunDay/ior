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

    static func buildOpencoder(raw: OpaquePointer, ocState: UInt32) -> PanelSnapshot {
        let hkRaw = copyCString(ior_engine_opencoder_hotkey_name(raw))
        let hk = hkRaw.isEmpty ? "ctrl+k" : hkRaw
        let sessionOpen = ior_engine_opencoder_session_open(raw) != 0
        let speaking = ior_engine_opencoder_speaking(raw) != 0
        let duplexEnabled = ior_engine_opencoder_duplex_enabled(raw) != 0
        let ttsPlaying = ior_engine_opencoder_tts_playing(raw) != 0
        let turns = ior_engine_opencoder_turn_count(raw)
        let queued = ior_engine_opencoder_queued_count(raw)
        let _ = ior_engine_opencoder_barge_in_count(raw)
        let _ = copyCString(ior_engine_opencoder_aec_mode(raw))
        let live = normalizeInline(copyCString(ior_engine_opencoder_live_transcript(raw)))
        let cmd = normalizeInline(copyCString(ior_engine_opencoder_command_text(raw)))
        let output = normalizeInline(copyCString(ior_engine_opencoder_output_text(raw)))
        let ttsText = normalizeInline(copyCString(ior_engine_opencoder_tts_text(raw)))
        let err = normalizeInline(copyCString(ior_engine_opencoder_last_error(raw)))

        var badge = ""
        var hint = ""
        if ocState == UInt32(IOR_OPENCODER_STATE_LISTENING) {
            if speaking {
                badge = "OpenCoder·说话中"
                hint = " · Enter 立即发送 · Esc 中断 · \(hk) 退出"
            } else {
                let suffix = duplexEnabled ? "·全双工监听" : "·监听中"
                badge = turns > 0 ? "OpenCoder #\(turns)\(suffix)" : "OpenCoder\(suffix)"
                hint = duplexEnabled ? " · 说话自动对话 · \(hk) 退出" : " · 说话自动执行 · \(hk) 退出"
            }
        } else if ocState == UInt32(IOR_OPENCODER_STATE_SPEAKING) {
            if speaking {
                badge = "OpenCoder·打断听写中"
                hint = " · Enter 立即发送 · Esc 中断 · \(hk) 退出"
            } else {
                badge = "OpenCoder·播报中(全双工)"
                hint = " · 说话即打断 · Esc 静音 · \(hk) 退出"
            }
        } else if ocState == UInt32(IOR_OPENCODER_STATE_TRANSCRIBING) {
            badge = "OpenCoder·识别中…"
            hint = " · Esc 中断 · \(hk) 退出"
        } else if ocState == UInt32(IOR_OPENCODER_STATE_RUNNING) {
            if ttsPlaying {
                badge = "OpenCoder·执行/播报中…"
                hint = " · 说话即打断 · Esc 中断 · \(hk) 退出"
            } else {
                badge = queued > 0 ? "OpenCoder·执行中(+\(queued))…" : "OpenCoder·执行中…"
                hint = " · Esc 中断 · \(hk) 退出"
            }
        } else if sessionOpen {
            badge = "OpenCoder·出错"
            hint = " · 继续说话重试 · Esc 清除 · \(hk) 退出"
        } else {
            badge = "OpenCoder 失败"
            hint = " · 再按 \(hk) 重试 · Esc 关闭"
        }

        var rows: [VoiceRow] = []
        if !live.isEmpty { rows.append(VoiceRow(label: "听写：", body: live)) }
        if !cmd.isEmpty { rows.append(VoiceRow(label: "指令：", body: cmd)) }
        if !ttsText.isEmpty && ocState != UInt32(IOR_OPENCODER_STATE_ERROR) {
            rows.append(VoiceRow(label: "播报：", body: ttsText))
        }
        if ocState == UInt32(IOR_OPENCODER_STATE_ERROR) {
            rows.append(VoiceRow(label: "错误：", body: err.isEmpty ? "failed" : err))
        } else if !output.isEmpty && output != ttsText {
            let label = ocState == UInt32(IOR_OPENCODER_STATE_RUNNING) ? "执行：" : "回复："
            rows.append(VoiceRow(label: label, body: output))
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
            isError: ocState == UInt32(IOR_OPENCODER_STATE_ERROR),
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
