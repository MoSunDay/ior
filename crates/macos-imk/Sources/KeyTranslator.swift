// Translates macOS NSEvent (keyDown / keyUp / flagsChanged) into the
// canonical (keysym, mods, isRelease, isRepeat) tuple consumed by
// `ior_host_key_event`. Mirrors Linux X11 keysyms and fcitx5 modifier bits.

import Carbon.HIToolbox
import Cocoa

struct TranslatedKey {
    let keysym: UInt32
    let mods: UInt32
    let isRelease: Bool
    let isRepeat: Bool
}

enum KeyTranslator {
    static let xkBackSpace: UInt32 = 0xFF08
    static let xkReturn: UInt32 = 0xFF0D
    static let xkEscape: UInt32 = 0xFF1B
    static let xkLeft: UInt32 = 0xFF51
    static let xkUp: UInt32 = 0xFF52
    static let xkRight: UInt32 = 0xFF53
    static let xkDown: UInt32 = 0xFF54
    static let xkPageUp: UInt32 = 0xFF55
    static let xkPageDown: UInt32 = 0xFF56
    static let xkKpEnter: UInt32 = 0xFF8D
    static let xkKp0: UInt32 = 0xFFB0
    static let xkF1: UInt32 = 0xFFBE
    static let xkShiftL: UInt32 = 0xFFE1
    static let xkShiftR: UInt32 = 0xFFE2
    static let xkControlL: UInt32 = 0xFFE3
    static let xkAltL: UInt32 = 0xFFE9
    static let xkSuperL: UInt32 = 0xFFEB
    static let xkGrave: UInt32 = 0x0060

    static func translate(_ event: NSEvent) -> TranslatedKey? {
        let mods = translateModifiers(event.modifierFlags)
        switch event.type {
        case .flagsChanged:
            return translateFlagsChanged(event, mods: mods)
        case .keyDown:
            guard let sym = translateKeyCode(event, mods: mods) else { return nil }
            return TranslatedKey(
                keysym: sym,
                mods: mods,
                isRelease: false,
                isRepeat: event.isARepeat
            )
        case .keyUp:
            guard let sym = translateKeyCode(event, mods: mods) else { return nil }
            return TranslatedKey(
                keysym: sym,
                mods: mods,
                isRelease: true,
                isRepeat: false
            )
        default:
            return nil
        }
    }

    static func translateModifiers(_ flags: NSEvent.ModifierFlags) -> UInt32 {
        var bits: UInt32 = 0
        if flags.contains(.shift) { bits |= UInt32(IOR_MOD_SHIFT) }
        if flags.contains(.control) { bits |= UInt32(IOR_MOD_CTRL) }
        if flags.contains(.option) { bits |= UInt32(IOR_MOD_ALT) }
        if flags.contains(.command) { bits |= UInt32(IOR_MOD_SUPER) }
        return bits
    }

    private static func translateFlagsChanged(_ event: NSEvent, mods: UInt32) -> TranslatedKey? {
        let code = Int(event.keyCode)
        switch code {
        case kVK_Shift:
            let down = event.modifierFlags.contains(.shift)
            return TranslatedKey(keysym: xkShiftL, mods: mods, isRelease: !down, isRepeat: false)
        case kVK_RightShift:
            let down = event.modifierFlags.contains(.shift)
            return TranslatedKey(keysym: xkShiftR, mods: mods, isRelease: !down, isRepeat: false)
        case kVK_Control, kVK_RightControl:
            let down = event.modifierFlags.contains(.control)
            return TranslatedKey(keysym: xkControlL, mods: mods, isRelease: !down, isRepeat: false)
        case kVK_Option, kVK_RightOption:
            let down = event.modifierFlags.contains(.option)
            return TranslatedKey(keysym: xkAltL, mods: mods, isRelease: !down, isRepeat: false)
        case kVK_Command, kVK_RightCommand:
            let down = event.modifierFlags.contains(.command)
            return TranslatedKey(keysym: xkSuperL, mods: mods, isRelease: !down, isRepeat: false)
        default:
            return nil
        }
    }

    private static func translateKeyCode(_ event: NSEvent, mods: UInt32) -> UInt32? {
        let code = Int(event.keyCode)
        if let special = specialKeysym(code) {
            return special
        }
        // Physical grave and digits stay layout-stable under Ctrl/Option/Cmd
        // (e.g. `ctrl+grave` and `ctrl+1` voice/polish hotkeys).
        let nonShiftMods = mods & (UInt32(IOR_MOD_CTRL) | UInt32(IOR_MOD_ALT) | UInt32(IOR_MOD_SUPER))
        if nonShiftMods != 0 {
            if let physical = physicalAsciiForHotkey(code) {
                return physical
            }
            return firstAsciiScalar(event.charactersIgnoringModifiers?.lowercased())
        }
        // Normal typing (including Shift+punct -> < > ! ? " etc.):
        // `characters` delivers the shifted ASCII symbol the engine expects.
        if let ch = firstAsciiScalar(event.characters) {
            return ch
        }
        return firstAsciiScalar(event.charactersIgnoringModifiers)
    }

    private static func specialKeysym(_ code: Int) -> UInt32? {
        switch code {
        case kVK_Delete: return xkBackSpace
        case kVK_Return: return xkReturn
        case kVK_ANSI_KeypadEnter: return xkKpEnter
        case kVK_Escape: return xkEscape
        case kVK_Space: return 0x0020
        case kVK_LeftArrow: return xkLeft
        case kVK_UpArrow: return xkUp
        case kVK_RightArrow: return xkRight
        case kVK_DownArrow: return xkDown
        case kVK_PageUp: return xkPageUp
        case kVK_PageDown: return xkPageDown
        case kVK_ANSI_Keypad0: return xkKp0
        case kVK_ANSI_Keypad1: return xkKp0 + 1
        case kVK_ANSI_Keypad2: return xkKp0 + 2
        case kVK_ANSI_Keypad3: return xkKp0 + 3
        case kVK_ANSI_Keypad4: return xkKp0 + 4
        case kVK_ANSI_Keypad5: return xkKp0 + 5
        case kVK_ANSI_Keypad6: return xkKp0 + 6
        case kVK_ANSI_Keypad7: return xkKp0 + 7
        case kVK_ANSI_Keypad8: return xkKp0 + 8
        case kVK_ANSI_Keypad9: return xkKp0 + 9
        case kVK_F1: return xkF1
        case kVK_F2: return xkF1 + 1
        case kVK_F3: return xkF1 + 2
        case kVK_F4: return xkF1 + 3
        case kVK_F5: return xkF1 + 4
        case kVK_F6: return xkF1 + 5
        case kVK_F7: return xkF1 + 6
        case kVK_F8: return xkF1 + 7
        case kVK_F9: return xkF1 + 8
        case kVK_F10: return xkF1 + 9
        case kVK_F11: return xkF1 + 10
        case kVK_F12: return xkF1 + 11
        case kVK_F13: return xkF1 + 12
        case kVK_F14: return xkF1 + 13
        case kVK_F15: return xkF1 + 14
        case kVK_F16: return xkF1 + 15
        case kVK_F17: return xkF1 + 16
        case kVK_F18: return xkF1 + 17
        case kVK_F19: return xkF1 + 18
        case kVK_F20: return xkF1 + 19
        default: return nil
        }
    }

    private static func physicalAsciiForHotkey(_ code: Int) -> UInt32? {
        switch code {
        case kVK_ANSI_Grave: return xkGrave
        case kVK_ANSI_0: return 0x30
        case kVK_ANSI_1: return 0x31
        case kVK_ANSI_2: return 0x32
        case kVK_ANSI_3: return 0x33
        case kVK_ANSI_4: return 0x34
        case kVK_ANSI_5: return 0x35
        case kVK_ANSI_6: return 0x36
        case kVK_ANSI_7: return 0x37
        case kVK_ANSI_8: return 0x38
        case kVK_ANSI_9: return 0x39
        default: return nil
        }
    }

    private static func firstAsciiScalar(_ text: String?) -> UInt32? {
        guard let scalar = text?.unicodeScalars.first else { return nil }
        let val = scalar.value
        return (0x20...0x7E).contains(val) ? val : nil
    }
}
