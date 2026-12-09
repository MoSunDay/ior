// InputMethodKit controller subclass registered in Resources/Info.plist.
// Pure thin event adapter: every key, focus, commit, and menu action
// delegates straight into `IorEngineHost.shared` -> Rust `ior_host_*`.

import Cocoa
import InputMethodKit

@objc(IorInputController)
final class IorInputController: IMKInputController {
    override func recognizedEvents(_ sender: Any!) -> Int {
        let mask: NSEvent.EventTypeMask = [.keyDown, .keyUp, .flagsChanged]
        return Int(mask.rawValue)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event else { return false }
        guard let translated = KeyTranslator.translate(event) else { return false }
        return IorEngineHost.shared.handleKey(translated, controller: self, client: sender)
    }

    override func activateServer(_ sender: Any!) {
        super.activateServer(sender)
        IorEngineHost.shared.setActiveController(self)
    }

    override func deactivateServer(_ sender: Any!) {
        IorEngineHost.shared.reset(controller: self, client: sender)
        super.deactivateServer(sender)
    }

    override func commitComposition(_ sender: Any!) {
        IorEngineHost.shared.reset(controller: self, client: sender)
    }

    override func menu() -> NSMenu! {
        let menu = NSMenu(title: "ior")

        let modeTitle = IorEngineHost.shared.asciiMode() ? "切换到中文 (Shift)" : "切换到英文 (Shift)"
        let modeItem = NSMenuItem(title: modeTitle, action: #selector(onToggleAsciiMode(_:)), keyEquivalent: "")
        modeItem.target = self
        menu.addItem(modeItem)

        let widthItem = NSMenuItem(title: "全角 / Full-width", action: #selector(onToggleFullWidth(_:)), keyEquivalent: "")
        widthItem.target = self
        widthItem.state = IorEngineHost.shared.fullWidth() ? .on : .off
        menu.addItem(widthItem)

        let deleteItem = NSMenuItem(title: "删除自造词 / Del word", action: #selector(onToggleDeleteMode(_:)), keyEquivalent: "")
        deleteItem.target = self
        deleteItem.state = IorEngineHost.shared.deleteMode() ? .on : .off
        menu.addItem(deleteItem)

        menu.addItem(NSMenuItem.separator())

        let prefsItem = NSMenuItem(title: "模型与提示词设置 / Settings…", action: #selector(onOpenPreferences(_:)), keyEquivalent: "")
        prefsItem.target = self
        menu.addItem(prefsItem)

        let reloadItem = NSMenuItem(title: "重载配置 / Reload Config", action: #selector(onReloadConfig(_:)), keyEquivalent: "")
        reloadItem.target = self
        menu.addItem(reloadItem)

        let openItem = NSMenuItem(title: "打开配置目录 / Open Config Folder", action: #selector(onOpenConfigFolder(_:)), keyEquivalent: "")
        openItem.target = self
        menu.addItem(openItem)

        return menu
    }

    @objc private func onToggleAsciiMode(_ sender: Any?) {
        IorEngineHost.shared.toggleAsciiMode()
    }

    @objc private func onToggleFullWidth(_ sender: Any?) {
        IorEngineHost.shared.toggleFullWidth()
    }

    @objc private func onToggleDeleteMode(_ sender: Any?) {
        IorEngineHost.shared.toggleDeleteMode()
    }

    @objc private func onOpenPreferences(_ sender: Any?) {
        IorEngineHost.shared.openPreferences()
    }

    @objc private func onReloadConfig(_ sender: Any?) {
        IorEngineHost.shared.reloadConfig()
    }

    @objc private func onOpenConfigFolder(_ sender: Any?) {
        IorEngineHost.shared.openConfigDirectory()
    }
}
