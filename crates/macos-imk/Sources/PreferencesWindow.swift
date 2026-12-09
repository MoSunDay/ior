// Native macOS Preferences window for [asr] and [llm] model URL, model name,
// API key, and editable built-in polish system prompt. Persists to
// ~/Library/Application Support/ior/config.toml (mode 0600) and hot-reloads
// through the exact same Rust `ior_engine_set_model_config` C ABI as Linux.

import Cocoa

final class PreferencesWindowController: NSWindowController {
    private let asrEndpointField = NSTextField()
    private let asrModelField = NSTextField()
    private let asrApiKeyField = NSSecureTextField()
    private let llmEndpointField = NSTextField()
    private let llmModelField = NSTextField()
    private let llmApiKeyField = NSSecureTextField()
    private let promptView = NSTextView()
    private let statusLabel = NSTextField(labelWithString: "")

    var onSave: ((ModelConfigValues) -> Int32)?
    var onLoad: (() -> ModelConfigValues)?
    var onDefaultPrompt: (() -> String)?

    init() {
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 560, height: 500),
            styleMask: [.titled, .closable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        win.title = "ior 模型与润色提示词设置"
        win.isReleasedWhenClosed = false
        super.init(window: win)
        buildUI(in: win)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    func showAndPopulate() {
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
        window?.center()
        showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func buildUI(in win: NSWindow) {
        let root = NSStackView()
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 10
        root.edgeInsets = NSEdgeInsets(top: 16, left: 20, bottom: 16, right: 20)
        root.translatesAutoresizingMaskIntoConstraints = false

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
            scroll.widthAnchor.constraint(equalToConstant: 520),
            scroll.heightAnchor.constraint(equalToConstant: 120),
        ])
        root.addArrangedSubview(scroll)

        statusLabel.font = .systemFont(ofSize: 12)
        statusLabel.textColor = .secondaryLabelColor
        root.addArrangedSubview(statusLabel)

        let resetBtn = NSButton(title: "恢复内置提示词", target: self, action: #selector(onResetPrompt))
        let cancelBtn = NSButton(title: "取消", target: self, action: #selector(onCancel))
        let saveBtn = NSButton(title: "保存并热生效", target: self, action: #selector(onSaveClicked))
        saveBtn.keyEquivalent = "\r"

        let spacer = NSView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let buttons = NSStackView(views: [resetBtn, spacer, cancelBtn, saveBtn])
        buttons.orientation = .horizontal
        buttons.spacing = 8
        buttons.translatesAutoresizingMaskIntoConstraints = false
        buttons.widthAnchor.constraint(equalToConstant: 520).isActive = true
        root.addArrangedSubview(buttons)

        win.contentView = root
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
        field.widthAnchor.constraint(equalToConstant: 432).isActive = true

        let row = NSStackView(views: [label, field])
        row.orientation = .horizontal
        row.spacing = 8
        return row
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
            window?.close()
        } else if rc == 1 {
            statusLabel.textColor = .systemRed
            statusLabel.stringValue = "配置校验失败：请检查 URL（需 http:// 或 https://）与非空模型名"
        } else {
            statusLabel.textColor = .systemRed
            statusLabel.stringValue = "保存失败（错误码 \(rc)），请检查配置文件权限与 TOML 语法"
        }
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
