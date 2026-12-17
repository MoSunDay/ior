// Pure-functional XKB keymap resolution and Wayland virtual keyboard session
// (`zwp_virtual_keyboard_manager_v1`) helpers.
#include "ior_desktop_input.h"
#include "ior_desktop_wl.h"
#include "wlr_virtual_input_v1.h"

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>

namespace ior {
namespace {

void onRegGlobal(void* data, wl_registry* reg, uint32_t name,
                 const char* iface, uint32_t) {
    auto* s = static_cast<VirtualKeyboardState*>(data);
    if (std::strcmp(iface, wl_seat_interface.name) == 0 && s->seat == nullptr) {
        s->seat = static_cast<wl_seat*>(
            wl_registry_bind(reg, name, &wl_seat_interface, 1));
    } else if (std::strcmp(iface, zwp_virtual_keyboard_manager_v1_interface.name) == 0 &&
               s->vkbdMgr == nullptr) {
        s->vkbdMgr = static_cast<zwp_virtual_keyboard_manager_v1*>(
            wl_registry_bind(reg, name, &zwp_virtual_keyboard_manager_v1_interface, 1));
    }
}

void onRegRemove(void*, wl_registry*, uint32_t) {}

const wl_registry_listener kRegListener = {onRegGlobal, onRegRemove};

int createKeymapMemfd(const char* str, size_t size) {
    int fd = ::memfd_create("ior-keymap", MFD_CLOEXEC);
    if (fd < 0) {
        char tmpl[] = "/tmp/ior-keymap-XXXXXX";
        fd = ::mkstemp(tmpl);
        if (fd < 0) return -1;
        ::unlink(tmpl);
    }
    size_t written = 0;
    while (written < size) {
        const ssize_t n = ::write(fd, str + written, size - written);
        if (n <= 0) {
            ::close(fd);
            return -1;
        }
        written += static_cast<size_t>(n);
    }
    ::lseek(fd, 0, SEEK_SET);
    return fd;
}

uint32_t modBit(xkb_keymap* km, const char* name) {
    const xkb_mod_index_t idx = xkb_keymap_mod_get_index(km, name);
    return idx == XKB_MOD_INVALID ? 0U : (1U << idx);
}

xkb_keysym_t resolveNamedKeysym(const std::string& raw) {
    const std::string low = toLowerAscii(raw);
    if (low == "enter" || low == "return") return XKB_KEY_Return;
    if (low == "esc" || low == "escape") return XKB_KEY_Escape;
    if (low == "tab") return XKB_KEY_Tab;
    if (low == "backspace" || low == "bs") return XKB_KEY_BackSpace;
    if (low == "del" || low == "delete") return XKB_KEY_Delete;
    if (low == "space") return XKB_KEY_space;
    if (low == "up") return XKB_KEY_Up;
    if (low == "down") return XKB_KEY_Down;
    if (low == "left") return XKB_KEY_Left;
    if (low == "right") return XKB_KEY_Right;
    if (low == "home") return XKB_KEY_Home;
    if (low == "end") return XKB_KEY_End;
    if (low == "pageup" || low == "pgup" || low == "page_up") return XKB_KEY_Page_Up;
    if (low == "pagedown" || low == "pgdn" || low == "page_down") return XKB_KEY_Page_Down;
    if (low == "insert" || low == "ins") return XKB_KEY_Insert;
    if (raw.size() == 1) {
        return xkb_utf32_to_keysym(static_cast<uint32_t>(static_cast<unsigned char>(raw[0])));
    }
    return xkb_keysym_from_name(raw.c_str(), XKB_KEYSYM_CASE_INSENSITIVE);
}

bool lookupKeysym(xkb_keymap* km, xkb_keysym_t target, uint32_t& evdevOut,
                  bool& needsShiftOut) {
    if (target == XKB_KEY_NoSymbol) return false;
    const xkb_keycode_t lo = xkb_keymap_min_keycode(km);
    const xkb_keycode_t hi = xkb_keymap_max_keycode(km);
    for (xkb_level_index_t level = 0; level < 2; ++level) {
        for (xkb_keycode_t kc = lo; kc <= hi; ++kc) {
            if (kc < 8) continue;
            const xkb_keysym_t* syms = nullptr;
            const int n = xkb_keymap_key_get_syms_by_level(km, kc, 0, level, &syms);
            for (int i = 0; i < n; ++i) {
                if (syms[i] == target) {
                    evdevOut = static_cast<uint32_t>(kc - 8);
                    needsShiftOut = (level == 1);
                    return true;
                }
            }
        }
    }
    return false;
}

void pressEvdevWithMods(VirtualKeyboardState& s, uint32_t evdevKey,
                        uint32_t mods, int holdMs) {
    const uint32_t combined = s.depressedMods | mods;
    if (combined != s.depressedMods) {
        zwp_virtual_keyboard_v1_modifiers(s.vkbd, combined, 0, 0, 0);
    }
    zwp_virtual_keyboard_v1_key(s.vkbd, monotonicNowMs(), evdevKey,
                                WL_KEYBOARD_KEY_STATE_PRESSED);
    wl_display_roundtrip(s.display);
    sleepBriefMs(holdMs);
    zwp_virtual_keyboard_v1_key(s.vkbd, monotonicNowMs(), evdevKey,
                                WL_KEYBOARD_KEY_STATE_RELEASED);
    if (combined != s.depressedMods) {
        zwp_virtual_keyboard_v1_modifiers(s.vkbd, s.depressedMods, 0, 0, 0);
    }
    wl_display_roundtrip(s.display);
}

uint32_t modifierMaskForName(const VirtualKeyboardState& s, const std::string& raw) {
    const std::string m = toLowerAscii(raw);
    if (m == "ctrl" || m == "control" || m == "ctrl_l" || m == "control_l") return s.modCtrl;
    if (m == "shift" || m == "shift_l") return s.modShift;
    if (m == "alt" || m == "mod1" || m == "alt_l") return s.modAlt;
    if (m == "super" || m == "meta" || m == "win" || m == "logo" || m == "mod4" ||
        m == "command" || m == "cmd") {
        return s.modSuper;
    }
    return 0U;
}

} // namespace

bool parseKeyCombo(const std::string& spec, KeyCombo& out) {
    out = KeyCombo{};
    if (spec.empty()) return false;
    if (spec == "+") {
        out.keyName = "plus";
        return true;
    }
    size_t start = 0;
    std::vector<std::string> parts;
    while (start <= spec.size()) {
        const size_t pos = spec.find('+', start);
        if (pos == std::string::npos) {
            parts.push_back(spec.substr(start));
            break;
        }
        parts.push_back(spec.substr(start, pos - start));
        start = pos + 1;
    }
    if (parts.empty()) return false;
    for (size_t i = 0; i + 1 < parts.size(); ++i) {
        const std::string m = toLowerAscii(parts[i]);
        if (m == "ctrl" || m == "control") out.ctrl = true;
        else if (m == "shift") out.shift = true;
        else if (m == "alt" || m == "mod1") out.alt = true;
        else if (m == "super" || m == "meta" || m == "win" || m == "logo" || m == "mod4" ||
                 m == "command" || m == "cmd")
            out.superMod = true;
        else return false;
    }
    out.keyName = parts.back();
    return !out.keyName.empty();
}

bool isPurePrintableAscii(const std::string& text) {
    for (unsigned char c : text) {
        if (c < 0x20 || c > 0x7E) return false;
    }
    return true;
}

void closeVirtualKeyboard(VirtualKeyboardState& s) {
    if (s.vkbd != nullptr) {
        for (auto it = s.heldEvdevKeys.rbegin(); it != s.heldEvdevKeys.rend(); ++it) {
            zwp_virtual_keyboard_v1_key(s.vkbd, monotonicNowMs(), *it,
                                        WL_KEYBOARD_KEY_STATE_RELEASED);
        }
        s.heldEvdevKeys.clear();
        if (s.depressedMods != 0) {
            s.depressedMods = 0;
            zwp_virtual_keyboard_v1_modifiers(s.vkbd, 0, 0, 0, 0);
        }
        wl_display_flush(s.display);
        wl_display_roundtrip(s.display);
        sleepBriefMs(30);
        zwp_virtual_keyboard_v1_destroy(s.vkbd);
        wl_display_roundtrip(s.display);
    }
    if (s.keymap != nullptr) xkb_keymap_unref(s.keymap);
    if (s.xkbCtx != nullptr) xkb_context_unref(s.xkbCtx);
    if (s.vkbdMgr != nullptr) zwp_virtual_keyboard_manager_v1_destroy(s.vkbdMgr);
    if (s.seat != nullptr) wl_seat_destroy(s.seat);
    if (s.registry != nullptr) wl_registry_destroy(s.registry);
    if (s.display != nullptr) wl_display_disconnect(s.display);
    s = VirtualKeyboardState{};
}

bool openVirtualKeyboard(VirtualKeyboardState& s) {
    const std::string disp = detectWaylandDisplay();
    s.display = wl_display_connect(disp.empty() ? nullptr : disp.c_str());
    if (s.display == nullptr) return false;
    s.registry = wl_display_get_registry(s.display);
    wl_registry_add_listener(s.registry, &kRegListener, &s);
    wl_display_roundtrip(s.display);
    if (s.vkbdMgr == nullptr || s.seat == nullptr) {
        std::fprintf(stderr, "ior-desktop: zwp_virtual_keyboard_manager_v1 unavailable\n");
        closeVirtualKeyboard(s);
        return false;
    }
    s.xkbCtx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    struct xkb_rule_names names {};
    names.layout = "us";
    s.keymap = xkb_keymap_new_from_names(s.xkbCtx, &names, XKB_KEYMAP_COMPILE_NO_FLAGS);
    if (s.keymap == nullptr) {
        closeVirtualKeyboard(s);
        return false;
    }
    char* kmStr = xkb_keymap_get_as_string(s.keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
    if (kmStr == nullptr) {
        closeVirtualKeyboard(s);
        return false;
    }
    const size_t kmSize = std::strlen(kmStr) + 1;
    const int fd = createKeymapMemfd(kmStr, kmSize);
    std::free(kmStr);
    if (fd < 0) {
        closeVirtualKeyboard(s);
        return false;
    }
    s.vkbd = zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(s.vkbdMgr, s.seat);
    zwp_virtual_keyboard_v1_keymap(s.vkbd, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd,
                                   static_cast<uint32_t>(kmSize));
    ::close(fd);
    wl_display_roundtrip(s.display);
    s.modShift = modBit(s.keymap, XKB_MOD_NAME_SHIFT);
    s.modCtrl = modBit(s.keymap, XKB_MOD_NAME_CTRL);
    s.modAlt = modBit(s.keymap, XKB_MOD_NAME_ALT);
    s.modSuper = modBit(s.keymap, XKB_MOD_NAME_LOGO);
    return true;
}

bool sendVirtualKeyCombo(VirtualKeyboardState& s, const KeyCombo& combo) {
    uint32_t evdev = 0;
    bool needsShift = false;
    if (!lookupKeysym(s.keymap, resolveNamedKeysym(combo.keyName), evdev, needsShift)) {
        std::fprintf(stderr, "ior-desktop: unknown key '%s'\n", combo.keyName.c_str());
        return false;
    }
    uint32_t mods = 0;
    if (combo.ctrl) mods |= s.modCtrl;
    if (combo.shift || needsShift) mods |= s.modShift;
    if (combo.alt) mods |= s.modAlt;
    if (combo.superMod) mods |= s.modSuper;
    pressEvdevWithMods(s, evdev, mods, 25);
    return true;
}

bool virtualKeyDown(VirtualKeyboardState& s, const std::string& keySpec) {
    const uint32_t modBit = modifierMaskForName(s, keySpec);
    if (modBit != 0) {
        s.depressedMods |= modBit;
        zwp_virtual_keyboard_v1_modifiers(s.vkbd, s.depressedMods, 0, 0, 0);
        wl_display_roundtrip(s.display);
        return true;
    }
    uint32_t evdev = 0;
    bool needsShift = false;
    if (!lookupKeysym(s.keymap, resolveNamedKeysym(keySpec), evdev, needsShift)) {
        std::fprintf(stderr, "ior-desktop: unknown key '%s'\n", keySpec.c_str());
        return false;
    }
    if (needsShift) {
        s.depressedMods |= s.modShift;
        zwp_virtual_keyboard_v1_modifiers(s.vkbd, s.depressedMods, 0, 0, 0);
    }
    zwp_virtual_keyboard_v1_key(s.vkbd, monotonicNowMs(), evdev,
                                WL_KEYBOARD_KEY_STATE_PRESSED);
    wl_display_roundtrip(s.display);
    if (std::find(s.heldEvdevKeys.begin(), s.heldEvdevKeys.end(), evdev) ==
        s.heldEvdevKeys.end()) {
        s.heldEvdevKeys.push_back(evdev);
    }
    return true;
}

bool virtualKeyUp(VirtualKeyboardState& s, const std::string& keySpec) {
    const uint32_t modBit = modifierMaskForName(s, keySpec);
    if (modBit != 0) {
        s.depressedMods &= ~modBit;
        zwp_virtual_keyboard_v1_modifiers(s.vkbd, s.depressedMods, 0, 0, 0);
        wl_display_roundtrip(s.display);
        return true;
    }
    uint32_t evdev = 0;
    bool needsShift = false;
    if (!lookupKeysym(s.keymap, resolveNamedKeysym(keySpec), evdev, needsShift)) {
        return false;
    }
    zwp_virtual_keyboard_v1_key(s.vkbd, monotonicNowMs(), evdev,
                                WL_KEYBOARD_KEY_STATE_RELEASED);
    wl_display_roundtrip(s.display);
    s.heldEvdevKeys.erase(
        std::remove(s.heldEvdevKeys.begin(), s.heldEvdevKeys.end(), evdev),
        s.heldEvdevKeys.end());
    return true;
}

void sendVirtualAsciiText(VirtualKeyboardState& s, const std::string& text,
                          int delayMs) {
    for (unsigned char ch : text) {
        uint32_t evdev = 0;
        bool needsShift = false;
        if (lookupKeysym(s.keymap, xkb_utf32_to_keysym(ch), evdev, needsShift)) {
            pressEvdevWithMods(s, evdev, needsShift ? s.modShift : 0U, delayMs);
            sleepBriefMs(delayMs);
        }
    }
}

} // namespace ior
