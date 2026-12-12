// Pure-function AppKit view & modal builders for the macOS「个人词库与词包」tab
// (06-2). Uses structs, enums, and free functions only (no classes); all target-
// action selectors dispatch back into `PreferencesWindowController`.

import Cocoa

struct LexiconTabTargets {
    let target: AnyObject
    let onSearchChanged: Selector
    let onTagChanged: Selector
    let onAdd: Selector
    let onEdit: Selector
    let onDelete: Selector
    let onFixVoice: Selector
    let onRecommend: Selector
    let onImport: Selector
    let onExport: Selector
    let onReload: Selector
    let onRowSelected: Selector
    let onRowToggleEnabled: Selector
    let onRowTogglePinned: Selector
    let onPackToggled: Selector
}

struct LexiconTabHandles {
    let statsLabel: NSTextField
    let pathLabel: NSTextField
    let searchField: NSSearchField
    let tagPopup: NSPopUpButton
    let editButton: NSButton
    let deleteButton: NSButton
    let recommendButton: NSButton
    let listStack: NSStackView
    let packsStack: NSStackView
    let statusLabel: NSTextField
}

enum LexiconPreferencesBuilder {
    static func buildTabView(targets: LexiconTabTargets) -> (NSView, LexiconTabHandles) {
        let root = NSStackView()
        root.orientation = .vertical
        root.alignment = .leading
        root.spacing = 8
        root.edgeInsets = NSEdgeInsets(top: 12, left: 16, bottom: 12, right: 16)

        let titleLbl = NSTextField(labelWithString: "个人词库（拼音输入 + 语音识别 + 润色共享）")
        titleLbl.font = .systemFont(ofSize: 13, weight: .semibold)
        let statsLbl = NSTextField(labelWithString: "")
        statsLbl.font = .systemFont(ofSize: 11)
        statsLbl.textColor = .secondaryLabelColor
        let head = NSStackView(views: [titleLbl, statsLbl])
        head.orientation = .horizontal
        head.spacing = 10
        root.addArrangedSubview(head)

        let pathLbl = NSTextField(labelWithString: "")
        pathLbl.font = .systemFont(ofSize: 11)
        pathLbl.textColor = .secondaryLabelColor
        pathLbl.lineBreakMode = .byTruncatingMiddle
        pathLbl.isSelectable = true
        root.addArrangedSubview(pathLbl)

        let search = NSSearchField()
        search.placeholderString = "搜索词条 / 拼音 / 语音别名 / 标签 / 说明"
        search.target = targets.target
        search.action = targets.onSearchChanged
        search.translatesAutoresizingMaskIntoConstraints = false
        search.widthAnchor.constraint(equalToConstant: 460).isActive = true

        let tagPopup = NSPopUpButton(frame: .zero, pullsDown: false)
        tagPopup.addItem(withTitle: "全部标签")
        tagPopup.target = targets.target
        tagPopup.action = targets.onTagChanged
        let filterBar = NSStackView(views: [search, tagPopup])
        filterBar.orientation = .horizontal
        filterBar.spacing = 8
        root.addArrangedSubview(filterBar)

        let addBtn = makeButton("＋ 新增", targets.target, targets.onAdd)
        let editBtn = makeButton("编辑", targets.target, targets.onEdit)
        let delBtn = makeButton("删除", targets.target, targets.onDelete)
        let fixBtn = makeButton("修正语音易错词", targets.target, targets.onFixVoice)
        let recBtn = makeButton("高频词推荐", targets.target, targets.onRecommend)
        let impBtn = makeButton("导入", targets.target, targets.onImport)
        let expBtn = makeButton("导出", targets.target, targets.onExport)
        let relBtn = makeButton("刷新", targets.target, targets.onReload)
        editBtn.isEnabled = false
        delBtn.isEnabled = false

        let actionBar = NSStackView(views: [addBtn, editBtn, delBtn, fixBtn, recBtn, impBtn, expBtn, relBtn])
        actionBar.orientation = .horizontal
        actionBar.spacing = 6
        root.addArrangedSubview(actionBar)

        let listStack = NSStackView()
        listStack.orientation = .vertical
        listStack.alignment = .leading
        listStack.spacing = 4
        listStack.edgeInsets = NSEdgeInsets(top: 6, left: 6, bottom: 6, right: 6)

        let listScroll = NSScrollView()
        listScroll.hasVerticalScroller = true
        listScroll.borderType = .bezelBorder
        listScroll.translatesAutoresizingMaskIntoConstraints = false
        listScroll.documentView = listStack
        NSLayoutConstraint.activate([
            listScroll.widthAnchor.constraint(equalToConstant: 668),
            listScroll.heightAnchor.constraint(equalToConstant: 245),
        ])
        root.addArrangedSubview(listScroll)

        let packsTitle = NSTextField(labelWithString: "已安装词包（[dict].layers，勾选即刻热重载）")
        packsTitle.font = .systemFont(ofSize: 12, weight: .semibold)
        root.addArrangedSubview(packsTitle)

        let packsStack = NSStackView()
        packsStack.orientation = .vertical
        packsStack.alignment = .leading
        packsStack.spacing = 4
        root.addArrangedSubview(packsStack)

        let statusLbl = NSTextField(labelWithString: "修改自动 0600 原子保存并实时生效，无需重启输入法")
        statusLbl.font = .systemFont(ofSize: 11)
        statusLbl.textColor = .secondaryLabelColor
        root.addArrangedSubview(statusLbl)

        let handles = LexiconTabHandles(
            statsLabel: statsLbl,
            pathLabel: pathLbl,
            searchField: search,
            tagPopup: tagPopup,
            editButton: editBtn,
            deleteButton: delBtn,
            recommendButton: recBtn,
            listStack: listStack,
            packsStack: packsStack,
            statusLabel: statusLbl
        )
        return (root, handles)
    }

    static func renderEntries(
        handles: LexiconTabHandles,
        entries: [LexiconEntryRow],
        selectedTerm: String?,
        targets: LexiconTabTargets
    ) {
        for view in handles.listStack.arrangedSubviews {
            handles.listStack.removeArrangedSubview(view)
            view.removeFromSuperview()
        }
        if entries.isEmpty {
            let empty = NSTextField(labelWithString: "（当前无匹配词条，点击「＋ 新增」或「导入」补充常用词）")
            empty.textColor = .secondaryLabelColor
            empty.font = .systemFont(ofSize: 12)
            handles.listStack.addArrangedSubview(empty)
            return
        }
        for (idx, row) in entries.enumerated() {
            let enChk = NSButton(checkboxWithTitle: "", target: targets.target, action: targets.onRowToggleEnabled)
            enChk.state = row.enabled ? .on : .off
            enChk.tag = idx
            enChk.toolTip = "启用/停用"

            let pinChk = NSButton(checkboxWithTitle: "顶", target: targets.target, action: targets.onRowTogglePinned)
            pinChk.state = row.pinned ? .on : .off
            pinChk.tag = idx
            pinChk.toolTip = "置顶优先（免衰减）"

            let isSelected = (selectedTerm == row.term)
            let aliases = row.aliases.isEmpty ? "" : " · 误听:\(row.aliases)"
            let tags = row.tags.isEmpty ? "" : " #\(row.tags)"
            let desc = row.description.isEmpty ? "" : " — \(row.description)"
            let summary = "\(row.term)  [\(row.pinyins)]  [\(LexiconBridge.scopeBadges(row.flags))]\(aliases)\(tags)\(desc)"

            let selBtn = NSButton(title: isSelected ? "▶ \(summary)" : summary, target: targets.target, action: targets.onRowSelected)
            selBtn.bezelStyle = .inline
            selBtn.alignment = .left
            selBtn.font = .systemFont(ofSize: 12, weight: isSelected ? .semibold : .regular)
            selBtn.tag = idx

            let line = NSStackView(views: [enChk, pinChk, selBtn])
            line.orientation = .horizontal
            line.spacing = 6
            handles.listStack.addArrangedSubview(line)
        }
    }

    static func renderTags(handles: LexiconTabHandles, tags: [String], selectedTag: String) {
        handles.tagPopup.removeAllItems()
        handles.tagPopup.addItem(withTitle: "全部标签")
        for tag in tags {
            handles.tagPopup.addItem(withTitle: "#\(tag)")
        }
        if !selectedTag.isEmpty, let idx = tags.firstIndex(of: selectedTag) {
            handles.tagPopup.selectItem(at: idx + 1)
        } else {
            handles.tagPopup.selectItem(at: 0)
        }
    }

    static func renderPacks(
        handles: LexiconTabHandles,
        packs: [DictPackRow],
        targets: LexiconTabTargets
    ) {
        for view in handles.packsStack.arrangedSubviews {
            handles.packsStack.removeArrangedSubview(view)
            view.removeFromSuperview()
        }
        if packs.isEmpty {
            let hint = NSTextField(labelWithString: "未发现 .ior 词包（可将词包放到 Application Support/ior/）")
            hint.font = .systemFont(ofSize: 11)
            hint.textColor = .secondaryLabelColor
            handles.packsStack.addArrangedSubview(hint)
            return
        }
        for (idx, pack) in packs.enumerated() {
            let title = "\(pack.name)  (\(LexiconBridge.formatSize(pack.sizeBytes)))"
            let chk = NSButton(checkboxWithTitle: title, target: targets.target, action: targets.onPackToggled)
            chk.state = pack.enabled ? .on : .off
            chk.tag = idx
            chk.toolTip = pack.path.isEmpty ? "未在数据目录中找到" : pack.path
            handles.packsStack.addArrangedSubview(chk)
        }
    }

    private static func makeButton(_ title: String, _ target: AnyObject, _ action: Selector) -> NSButton {
        let btn = NSButton(title: title, target: target, action: action)
        btn.bezelStyle = .rounded
        btn.font = .systemFont(ofSize: 12)
        return btn
    }
}
