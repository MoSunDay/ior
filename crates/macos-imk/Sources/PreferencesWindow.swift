// Native macOS Preferences window with dual NSTabView tabs:
//   1. 「模型与润色」: [asr] / [llm] URL, model name, API key, and editable
//      built-in polish system prompt (`ior_engine_set_model_config`).
//   2. 「个人词库与词包」: searchable/filterable personal lexicon CRUD (incl.
//      rename & offline auto-annotation), voice misheard feedback, import/export,
//      self-learned recommendations, and installed `.ior` dictionary packs
//      (`ior_engine_lexicon_*` & `ior_engine_*_dict_*`).

import Cocoa

final class PreferencesWindowController: NSWindowController {
    private let tabView = NSTabView()

    // Model & polish tab fields
    private let asrEndpointField = NSTextField()
    private let asrModelField = NSTextField()
    private let asrApiKeyField = NSSecureTextField()
    private let llmEndpointField = NSTextField()
    private let llmModelField = NSTextField()
    private let llmApiKeyField = NSSecureTextField()
    private let promptView = NSTextView()
    private let statusLabel = NSTextField(labelWithString: "")

    // Personal lexicon & packs tab state
    private var lexHandles: LexiconTabHandles?
    private var lexEntries: [LexiconEntryRow] = []
    private var lexTags: [String] = []
    private var lexPacks: [DictPackRow] = []
    private var selectedTerm: String?
    private var selectedTag: String = ""

    var onSave: ((ModelConfigValues) -> Int32)?
    var onLoad: (() -> ModelConfigValues)?
    var onDefaultPrompt: (() -> String)?
    var lexiconActions: LexiconActions?

    init() {
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 720, height: 560),
            styleMask: [.titled, .closable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        win.title = "ior 设置"
        win.isReleasedWhenClosed = false
        super.init(window: win)
        buildUI(in: win)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    func showAndPopulate(initialTab: Int = 0) {
        if let values = onLoad?() {
            asrEndpointField.stringValue = values.asrEndpoint
            asrModelField.stringValue = values.asrModel
            asrApiKeyField.stringValue = values.asrApiKey
            llmEndpointField.stringValue = values.llmEndpoint
            llmModelField.stringValue = values.llmModel
            llmApiKeyField.stringValue = values.llmApiKey
            promptView.string = values.llmSystemPrompt
        }
        statusLabel.stringValue = ""
        refreshLexiconTab(reloadDisk: false)
        if initialTab >= 0 && initialTab < tabView.numberOfTabViewItems {
            tabView.selectTabViewItem(at: initialTab)
        }
        window?.center()
        showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func openQuickAddInLexiconTab() {
        showAndPopulate(initialTab: 1)
        onLexAdd()
    }

    private func buildUI(in win: NSWindow) {
        tabView.tabViewType = .topTabsBezelBorder
        tabView.translatesAutoresizingMaskIntoConstraints = false

        let modelItem = NSTabViewItem(identifier: "models")
        modelItem.label = "模型与润色"
        modelItem.view = buildModelTabView()
        tabView.addTabViewItem(modelItem)

        let (lexView, handles) = LexiconPreferencesBuilder.buildTabView(targets: makeLexTargets())
        lexHandles = handles
        let lexItem = NSTabViewItem(identifier: "lexicon")
        lexItem.label = "个人词库与词包"
        lexItem.view = lexView
        tabView.addTabViewItem(lexItem)

        win.contentView = tabView
    }

    private func makeLexTargets() -> LexiconTabTargets {
        LexiconTabTargets(
            target: self,
            onSearchChanged: #selector(onLexSearchChanged),
            onTagChanged: #selector(onLexTagChanged),
            onAdd: #selector(onLexAdd),
            onEdit: #selector(onLexEdit),
            onDelete: #selector(onLexDelete),
            onFixVoice: #selector(onLexFixVoice),
            onRecommend: #selector(onLexRecommend),
            onImport: #selector(onLexImport),
            onExport: #selector(onLexExport),
            onReload: #selector(onLexReload),
            onRowSelected: #selector(onLexRowSelected(_:)),
            onRowToggleEnabled: #selector(onLexRowToggleEnabled(_:)),
            onRowTogglePinned: #selector(onLexRowTogglePinned(_:)),
            onPackToggled: #selector(onLexPackToggled(_:))
        )
    }

    private func buildModelTabView() -> NSView {
        let root = NSStackView()
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 10
        root.edgeInsets = NSEdgeInsets(top: 16, left: 20, bottom: 16, right: 20)

        root.addArrangedSubview(sectionHeader("语音识别模型 [asr]"))
        root.addArrangedSubview(formRow("模型 URL：", field: asrEndpointField,
            placeholder: "http://node02:8000/v1/audio/transcriptions 或 https://..."))
        root.addArrangedSubview(formRow("模型名称：", field: asrModelField, placeholder: "auto"))
        root.addArrangedSubview(formRow("验证密钥：", field: asrApiKeyField,
            placeholder: "留空时回退环境变量 IOR_ASR_API_KEY"))

        root.addArrangedSubview(sectionHeader("润色模型 [llm]"))
        root.addArrangedSubview(formRow("模型 URL：", field: llmEndpointField,
            placeholder: "http://node04:8081/v1/chat/completions 或 https://..."))
        root.addArrangedSubview(formRow("模型名称：", field: llmModelField, placeholder: "Qwen3.8-27B"))
        root.addArrangedSubview(formRow("验证密钥：", field: llmApiKeyField,
            placeholder: "留空时回退环境变量 IOR_LLM_API_KEY"))

        let promptLabel = NSTextField(labelWithString: "润色提示词（留空或重置恢复内置提示词）：")
        promptLabel.font = .systemFont(ofSize: 12, weight: .medium)
        root.addArrangedSubview(promptLabel)

        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.translatesAutoresizingMaskIntoConstraints = false
        promptView.isEditable = true
        promptView.isRichText = false
        promptView.font = .systemFont(ofSize: 12)
        promptView.isVerticallyResizable = true
        promptView.autoresizingMask = [.width]
        scroll.documentView = promptView
        NSLayoutConstraint.activate([
            scroll.widthAnchor.constraint(equalToConstant: 660),
            scroll.heightAnchor.constraint(equalToConstant: 140),
        ])
        root.addArrangedSubview(scroll)

        statusLabel.font = .systemFont(ofSize: 12)
        statusLabel.textColor = .secondaryLabelColor
        root.addArrangedSubview(statusLabel)

        let resetBtn = NSButton(title: "恢复内置提示词", target: self, action: #selector(onResetPrompt))
        let cancelBtn = NSButton(title: "关闭", target: self, action: #selector(onCancel))
        let saveBtn = NSButton(title: "保存并热生效", target: self, action: #selector(onSaveClicked))
        saveBtn.keyEquivalent = "\r"

        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let buttons = NSStackView(views: [resetBtn, spacer, cancelBtn, saveBtn])
        buttons.orientation = .horizontal
        buttons.spacing = 8
        buttons.translatesAutoresizingMaskIntoConstraints = false
        buttons.widthAnchor.constraint(equalToConstant: 660).isActive = true
        root.addArrangedSubview(buttons)
        return root
    }

    private func sectionHeader(_ title: String) -> NSTextField {
        let label = NSTextField(labelWithString: title)
        label.font = .systemFont(ofSize: 13, weight: .semibold)
        return label
    }

    private func formRow(_ title: String, field: NSTextField, placeholder: String) -> NSStackView {
        let label = NSTextField(labelWithString: title)
        label.alignment = .right
        label.font = .systemFont(ofSize: 12)
        label.translatesAutoresizingMaskIntoConstraints = false
        label.widthAnchor.constraint(equalToConstant: 80).isActive = true

        field.placeholderString = placeholder
        field.font = .systemFont(ofSize: 12)
        field.translatesAutoresizingMaskIntoConstraints = false
        field.widthAnchor.constraint(equalToConstant: 572).isActive = true

        let row = NSStackView(views: [label, field])
        row.orientation = .horizontal
        row.spacing = 8
        return row
    }

    private func setLexStatus(_ text: String, isError: Bool = false) {
        guard let handles = lexHandles else { return }
        handles.statusLabel.textColor = isError ? .systemRed : .systemGreen
        handles.statusLabel.stringValue = text
    }

    private func refreshLexiconTab(reloadDisk: Bool) {
        guard let actions = lexiconActions, let handles = lexHandles else { return }
        if reloadDisk {
            _ = actions.reload()
        }
        let query = handles.searchField.stringValue.trimmingCharacters(in: .whitespaces)
        lexTags = actions.tags()
        if !selectedTag.isEmpty && !lexTags.contains(selectedTag) {
            selectedTag = ""
        }
        LexiconPreferencesBuilder.renderTags(handles: handles, tags: lexTags, selectedTag: selectedTag)
        lexEntries = actions.list(query, selectedTag)
        if let sel = selectedTerm, !lexEntries.contains(where: { $0.term == sel }) {
            selectedTerm = nil
        }
        let targets = makeLexTargets()
        LexiconPreferencesBuilder.renderEntries(
            handles: handles, entries: lexEntries, selectedTerm: selectedTerm, targets: targets
        )
        let st = actions.stats()
        handles.statsLabel.stringValue =
            "共 \(st.total) 条 · 启用 \(st.enabled) · 置顶 \(st.pinned) · 拼 \(st.pinyin) · 语 \(st.voiceAsr) · 润 \(st.voiceLlm)"
        handles.pathLabel.stringValue = "词库文件：\(actions.path())"
        let recs = actions.recommendations(3)
        handles.recommendButton.title = recs.isEmpty ? "高频词推荐" : "高频词推荐 (\(recs.count))"
        handles.editButton.isEnabled = (selectedTerm != nil)
        handles.deleteButton.isEnabled = (selectedTerm != nil)

        lexPacks = actions.dictPacks()
        LexiconPreferencesBuilder.renderPacks(handles: handles, packs: lexPacks, targets: targets)
    }

    @objc private func onResetPrompt() {
        promptView.string = onDefaultPrompt?() ?? ""
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.stringValue = "已填充内置润色提示词（点击保存生效）"
    }

    @objc private func onCancel() {
        window?.close()
    }

    @objc private func onSaveClicked() {
        let values = ModelConfigValues(
            asrEndpoint: asrEndpointField.stringValue,
            asrModel: asrModelField.stringValue,
            asrApiKey: asrApiKeyField.stringValue,
            llmEndpoint: llmEndpointField.stringValue,
            llmModel: llmModelField.stringValue,
            llmApiKey: llmApiKeyField.stringValue,
            llmSystemPrompt: promptView.string
        )
        let rc = onSave?(values) ?? -1
        if rc == 0 {
            statusLabel.textColor = .systemGreen
            statusLabel.stringValue = "已写入 config.toml（权限 0600）并立即生效"
        } else if rc == 1 {
            statusLabel.textColor = .systemRed
            statusLabel.stringValue = "配置校验失败：请检查 URL（需 http:// 或 https://）与非空模型名"
        } else {
            statusLabel.textColor = .systemRed
            statusLabel.stringValue = "保存失败（错误码 \(rc)），请检查配置文件权限与 TOML 语法"
        }
    }

    @objc private func onLexSearchChanged() {
        refreshLexiconTab(reloadDisk: false)
    }

    @objc private func onLexTagChanged() {
        guard let handles = lexHandles else { return }
        let idx = handles.tagPopup.indexOfSelectedItem
        selectedTag = (idx > 0 && idx - 1 < lexTags.count) ? lexTags[idx - 1] : ""
        refreshLexiconTab(reloadDisk: false)
    }

    @objc private func onLexRowSelected(_ sender: NSButton) {
        let idx = sender.tag
        guard idx >= 0 && idx < lexEntries.count else { return }
        selectedTerm = lexEntries[idx].term
        refreshLexiconTab(reloadDisk: false)
    }

    @objc private func onLexRowToggleEnabled(_ sender: NSButton) {
        let idx = sender.tag
        guard let actions = lexiconActions, idx >= 0 && idx < lexEntries.count else { return }
        let row = lexEntries[idx]
        let next = sender.state == .on
        let rc = actions.setEnabled(row.term, next)
        refreshLexiconTab(reloadDisk: false)
        setLexStatus(
            rc == 0 ? "\(next ? "已启用" : "已停用")「\(row.term)」并立即生效" : "操作失败：\(actions.lastError())",
            isError: rc != 0
        )
    }

    @objc private func onLexRowTogglePinned(_ sender: NSButton) {
        let idx = sender.tag
        guard let actions = lexiconActions, idx >= 0 && idx < lexEntries.count else { return }
        let row = lexEntries[idx]
        let f = LexiconBridge.parseFlagsSet(row.flags)
        let nextPin = sender.state == .on
        let draft = LexiconEntryDraft(
            term: row.term,
            pinyins: row.pinyins,
            aliases: row.aliases,
            tags: row.tags,
            description: row.description,
            priority: row.priority,
            flags: LexiconBridge.buildFlags(
                enabled: f.contains("enabled"),
                pinned: nextPin,
                alwaysLlm: f.contains("always_llm"),
                pinyin: f.contains("pinyin"),
                voiceAsr: f.contains("voice_asr"),
                voiceLlm: f.contains("voice_llm")
            )
        )
        let rc = actions.update(row.term, draft)
        refreshLexiconTab(reloadDisk: false)
        setLexStatus(
            rc == 0 ? "\(nextPin ? "已置顶" : "已取消置顶")「\(row.term)」并立即生效" : "操作失败：\(actions.lastError())",
            isError: rc != 0
        )
    }

    @objc private func onLexAdd() {
        guard let actions = lexiconActions else { return }
        guard let draft = LexiconSheets.promptEntrySheet(existing: nil, annotate: actions.annotate) else {
            return
        }
        let rc = actions.upsert(draft)
        if rc == 0 {
            selectedTerm = draft.term
            refreshLexiconTab(reloadDisk: false)
            setLexStatus("已添加词条「\(draft.term)」（0600 落盘并立即生效）")
        } else {
            setLexStatus("添加失败：\(actions.lastError())", isError: true)
        }
    }

    @objc private func onLexEdit() {
        guard let actions = lexiconActions,
              let term = selectedTerm,
              let existing = lexEntries.first(where: { $0.term == term })
        else { return }
        guard let draft = LexiconSheets.promptEntrySheet(existing: existing, annotate: actions.annotate) else {
            return
        }
        let rc = actions.update(existing.term, draft)
        if rc == 0 {
            selectedTerm = draft.term
            refreshLexiconTab(reloadDisk: false)
            setLexStatus("已更新词条「\(draft.term)」并立即生效")
        } else {
            setLexStatus("更新失败：\(actions.lastError())", isError: true)
        }
    }

    @objc private func onLexDelete() {
        guard let actions = lexiconActions, let term = selectedTerm else { return }
        let rc = actions.remove(term)
        if rc == 0 {
            selectedTerm = nil
            refreshLexiconTab(reloadDisk: false)
            setLexStatus("已删除词条「\(term)」并立即生效")
        } else {
            setLexStatus("删除失败：\(actions.lastError())", isError: true)
        }
    }

    @objc private func onLexFixVoice() {
        guard let actions = lexiconActions,
              let input = LexiconSheets.promptFixVoiceSheet()
        else { return }
        let rc = actions.registerMisheard(input.term, input.misheard, input.desc)
        if rc == 0 {
            selectedTerm = input.term
            refreshLexiconTab(reloadDisk: false)
            setLexStatus("已登记语音映射「\(input.misheard) → \(input.term)」并立即生效")
        } else {
            setLexStatus("登记失败：\(actions.lastError())", isError: true)
        }
    }

    @objc private func onLexRecommend() {
        guard let actions = lexiconActions else { return }
        let chosen = LexiconSheets.promptRecommendationsSheet(recs: actions.recommendations(3))
        guard !chosen.isEmpty else { return }
        var added = 0
        for rec in chosen {
            let draft = LexiconEntryDraft(
                term: rec.term,
                pinyins: rec.pinyin,
                aliases: "",
                tags: "auto-promoted",
                description: "",
                priority: 100,
                flags: "enabled,pinyin,voice_asr,voice_llm"
            )
            if actions.upsert(draft) == 0 { added += 1 }
        }
        refreshLexiconTab(reloadDisk: false)
        setLexStatus("已从自学习词库导入 \(added) 条至个人词库（拼音 + 语音）")
    }

    @objc private func onLexImport() {
        guard let actions = lexiconActions,
              let req = LexiconSheets.promptImportSheet()
        else { return }
        let report = actions.importText(req.text, req.strategy, req.tag, false)
        refreshLexiconTab(reloadDisk: false)
        if report.isEmpty {
            setLexStatus("导入失败：\(actions.lastError())", isError: true)
        } else {
            let summary = report.split(whereSeparator: \.isNewline).first.map(String.init) ?? report
            setLexStatus("批量导入完成：\(summary.replacingOccurrences(of: "\t", with: " "))")
        }
    }

    @objc private func onLexExport() {
        guard let actions = lexiconActions else { return }
        if let dest = LexiconSheets.promptExportFile(tsv: actions.exportTsv()) {
            setLexStatus("已导出个人词库到 \(dest)")
        }
    }

    @objc private func onLexReload() {
        refreshLexiconTab(reloadDisk: true)
        setLexStatus("已从磁盘重新加载个人词库与词包")
    }

    @objc private func onLexPackToggled(_ sender: NSButton) {
        let idx = sender.tag
        guard let actions = lexiconActions, idx >= 0 && idx < lexPacks.count else { return }
        let pack = lexPacks[idx]
        let updated = LexiconBridge.togglePackLayer(actions.dictLayers(), name: pack.name, enabled: sender.state == .on)
        guard !updated.isEmpty else {
            refreshLexiconTab(reloadDisk: false)
            setLexStatus("至少需要保留一个启用的基础词包（如 core.ior）", isError: true)
            return
        }
        let rc = actions.saveDictLayers(updated)
        refreshLexiconTab(reloadDisk: false)
        setLexStatus(
            rc == 0 ? "已热重载词包层：\(updated.joined(separator: ", "))" : "词包保存失败（错误码 \(rc)）",
            isError: rc != 0
        )
    }
}

struct ModelConfigValues {
    let asrEndpoint: String
    let asrModel: String
    let asrApiKey: String
    let llmEndpoint: String
    let llmModel: String
    let llmApiKey: String
    let llmSystemPrompt: String
}
