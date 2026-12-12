// Pure-function AppKit modal sheet helpers for the macOS personal lexicon tab
// (06-2). Split from `LexiconPreferencesView.swift` to stay compact (<= 400
// lines) and class-free (structs, enums, and pure functions only).

import Cocoa

enum LexiconSheets {
    static func promptEntrySheet(
        existing: LexiconEntryRow?,
        annotate: (String) -> [String]
    ) -> LexiconEntryDraft? {
        let isEdit = existing != nil
        let alert = NSAlert()
        alert.messageText = isEdit ? "编辑个人词条（支持原地改名）" : "新增个人词条"
        alert.informativeText = "留空拼音将自动离线注音；保存后立即对拼音与语音生效。"
        alert.addButton(withTitle: "保存并生效")
        alert.addButton(withTitle: "取消")

        let termF = NSTextField(string: existing?.term ?? "")
        let pyF = NSTextField(string: existing?.pinyins ?? "")
        let alF = NSTextField(string: existing?.aliases ?? "")
        let tgF = NSTextField(string: existing?.tags ?? "")
        let descF = NSTextField(string: existing?.description ?? "")
        let prioF = NSTextField(string: String(existing?.priority ?? 100))

        let flags = LexiconBridge.parseFlagsSet(existing?.flags ?? "enabled,pinyin,voice_asr,voice_llm")
        let chkEn = makeCheck("启用", flags.contains("enabled"))
        let chkPin = makeCheck("置顶优先", flags.contains("pinned"))
        let chkLlmCtx = makeCheck("常驻润色", flags.contains("always_llm"))
        let chkPy = makeCheck("拼音", flags.contains("pinyin"))
        let chkAsr = makeCheck("语音识别", flags.contains("voice_asr"))
        let chkLlm = makeCheck("语音润色", flags.contains("voice_llm"))

        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.frame = NSRect(x: 0, y: 0, width: 420, height: 245)
        for (lbl, fld, ph) in [
            ("词条：", termF, "如：仙盟问道 / Opencoder"),
            ("拼音：", pyF, "留空自动注音；多读音用 | 分隔"),
            ("别名：", alF, "语音误听词，逗号或 | 分隔"),
            ("标签：", tgF, "如 AI,项目"),
            ("说明：", descF, "一句话词义（供 LLM 理解）"),
            ("权重：", prioF, "默认 100"),
        ] {
            fld.placeholderString = ph
            stack.addArrangedSubview(labeledRow(lbl, field: fld))
        }
        stack.addArrangedSubview(NSStackView(views: [chkEn, chkPin, chkLlmCtx]))
        stack.addArrangedSubview(NSStackView(views: [chkPy, chkAsr, chkLlm]))
        alert.accessoryView = stack

        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        let cleanTerm = termF.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        var py = LexiconBridge.normalizePipe(pyF.stringValue)
        if py.isEmpty && !cleanTerm.isEmpty {
            py = annotate(cleanTerm).first ?? ""
        }
        return LexiconEntryDraft(
            term: cleanTerm,
            pinyins: py,
            aliases: LexiconBridge.normalizePipe(alF.stringValue),
            tags: LexiconBridge.normalizePipe(tgF.stringValue),
            description: descF.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
            priority: UInt32(prioF.stringValue.trimmingCharacters(in: .whitespaces)) ?? 100,
            flags: LexiconBridge.buildFlags(
                enabled: chkEn.state == .on,
                pinned: chkPin.state == .on,
                alwaysLlm: chkLlmCtx.state == .on,
                pinyin: chkPy.state == .on,
                voiceAsr: chkAsr.state == .on,
                voiceLlm: chkLlm.state == .on
            )
        )
    }

    static func promptFixVoiceSheet() -> (misheard: String, term: String, desc: String)? {
        let alert = NSAlert()
        alert.messageText = "快速修正语音易错词"
        alert.informativeText = "仅保存词条映射，绝不保存录音或对话历史。"
        alert.addButton(withTitle: "登记并生效")
        alert.addButton(withTitle: "取消")
        let misF = NSTextField(string: "")
        misF.placeholderString = "刚才听错的字，如：欧鹏扣德"
        let termF = NSTextField(string: "")
        termF.placeholderString = "实际想说的标准词，如：Opencoder"
        let descF = NSTextField(string: "")
        descF.placeholderString = "可选：一句话词义说明"
        let stack = NSStackView(views: [
            labeledRow("听错：", field: misF),
            labeledRow("标准：", field: termF),
            labeledRow("说明：", field: descF),
        ])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.frame = NSRect(x: 0, y: 0, width: 400, height: 96)
        alert.accessoryView = stack
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        return (
            misF.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
            termF.stringValue.trimmingCharacters(in: .whitespacesAndNewlines),
            descF.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        )
    }

    static func promptImportSheet() -> (text: String, strategy: String, tag: String)? {
        let panel = NSOpenPanel()
        panel.title = "选择要导入的词表（TSV / Rime dict.yaml / 纯文本词单）"
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url,
              let content = try? String(contentsOf: url, encoding: .utf8)
        else { return nil }
        return (content, "skip", "")
    }

    static func promptExportFile(tsv: String) -> String? {
        let panel = NSSavePanel()
        panel.title = "导出个人词库（# ior lexicon v1 TSV）"
        panel.nameFieldStringValue = "ior-lexicon.tsv"
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        do {
            try tsv.write(to: url, atomically: true, encoding: .utf8)
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
            return url.path
        } catch {
            return nil
        }
    }

    static func promptRecommendationsSheet(recs: [RecommendationRow]) -> [RecommendationRow] {
        let alert = NSAlert()
        alert.messageText = "高频自学习词推荐（导入至个人词库）"
        if recs.isEmpty {
            alert.informativeText = "暂无频次 ≥ 3 的未收录自学习词。"
            alert.addButton(withTitle: "关闭")
            alert.runModal()
            return []
        }
        alert.informativeText = "勾选要永久固定并同步到语音识别/润色的词条："
        alert.addButton(withTitle: "导入所选")
        alert.addButton(withTitle: "取消")
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 4
        var checks: [(NSButton, RecommendationRow)] = []
        for rec in recs.prefix(15) {
            let chk = makeCheck("\(rec.term)  [\(rec.pinyin)]  频次 \(rec.freq)", true)
            checks.append((chk, rec))
            stack.addArrangedSubview(chk)
        }
        stack.frame = NSRect(x: 0, y: 0, width: 380, height: CGFloat(max(40, checks.count * 22)))
        alert.accessoryView = stack
        guard alert.runModal() == .alertFirstButtonReturn else { return [] }
        return checks.compactMap { $0.0.state == .on ? $0.1 : nil }
    }

    private static func makeCheck(_ title: String, _ checked: Bool) -> NSButton {
        let btn = NSButton(checkboxWithTitle: title, target: nil, action: nil)
        btn.state = checked ? .on : .off
        return btn
    }

    private static func labeledRow(_ title: String, field: NSTextField) -> NSStackView {
        let lbl = NSTextField(labelWithString: title)
        lbl.alignment = .right
        lbl.font = .systemFont(ofSize: 12)
        lbl.translatesAutoresizingMaskIntoConstraints = false
        lbl.widthAnchor.constraint(equalToConstant: 48).isActive = true
        field.font = .systemFont(ofSize: 12)
        field.translatesAutoresizingMaskIntoConstraints = false
        field.widthAnchor.constraint(equalToConstant: 345).isActive = true
        let row = NSStackView(views: [lbl, field])
        row.orientation = .horizontal
        row.spacing = 6
        return row
    }
}
