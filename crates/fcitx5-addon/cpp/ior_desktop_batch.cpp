// Pure-functional persistent single-session Wayland batch executor (`ior-desktop batch`).
#include "ior_desktop_batch.h"
#include "ior_desktop_a11y.h"
#include "ior_desktop_json.h"
#include "ior_desktop_wl.h"

#include <cstdio>
#include <cstring>
#include <fstream>
#include <iostream>
#include <linux/input-event-codes.h>
#include <sstream>
#include <wayland-client.h>

namespace ior {
namespace {

std::string joinKeysSpec(const std::vector<std::string>& keys) {
    std::string out;
    for (size_t i = 0; i < keys.size(); ++i) {
        if (i > 0) out.push_back('+');
        out += keys[i];
    }
    return out;
}

bool readSpecPayload(const std::string& arg, std::string& out) {
    if (arg == "-") {
        std::ostringstream ss;
        ss << std::cin.rdbuf();
        out = ss.str();
        return true;
    }
    if (!arg.empty() && arg[0] == '@') {
        std::ifstream f(arg.substr(1));
        if (!f) return false;
        std::ostringstream ss;
        ss << f.rdbuf();
        out = ss.str();
        return true;
    }
    out = arg;
    return true;
}

bool ensurePtr(VirtualPointerState& p, bool& opened) {
    if (opened) return true;
    opened = openVirtualPointer(p);
    return opened;
}

bool ensureKbd(VirtualKeyboardState& k, bool& opened) {
    if (opened) return true;
    opened = openVirtualKeyboard(k);
    return opened;
}

bool executeOneAction(const BatchAction& a, VirtualPointerState& ptr,
                      bool& ptrOpen, VirtualKeyboardState& kbd, bool& kbdOpen,
                      std::string& errOut) {
    const std::string& act = a.action;
    if (act == "wait" || act == "sleep") {
        if (a.ms < 0 || a.ms > 60000) { errOut = "wait ms out of range"; return false; }
        sleepBriefMs(a.ms);
        return true;
    }
    if (act == "focus") {
        if (a.query.empty()) { errOut = "focus requires query"; return false; }
        return applyWaylandWindowAction("focus", a.query) == 0;
    }
    if (act == "act") {
        if (a.ref.empty()) { errOut = "act requires ref"; return false; }
        return invokeA11yAct(a.ref, "", true);
    }
    if (act == "move" || act == "move_cursor") {
        if (!a.hasX || !a.hasY) { errOut = "move requires x and y"; return false; }
        if (!ensurePtr(ptr, ptrOpen)) { errOut = "virtual pointer unavailable"; return false; }
        pointerMoveAbs(ptr, a.x, a.y);
        wl_display_roundtrip(ptr.display);
        return true;
    }
    if (act == "click" || act == "left_click" || act == "right_click" ||
        act == "double_click" || act == "middle_click" || act == "triple_click") {
        if (!a.hasX || !a.hasY) { errOut = "click requires x and y"; return false; }
        uint32_t btn = BTN_LEFT;
        int cnt = a.count > 0 ? a.count : 1;
        if (act == "right_click") btn = BTN_RIGHT;
        else if (act == "middle_click") btn = BTN_MIDDLE;
        else if (!parseMouseButton(a.button, btn)) { errOut = "invalid button"; return false; }
        if (act == "double_click") cnt = 2;
        if (act == "triple_click") cnt = 3;
        if (!ensurePtr(ptr, ptrOpen)) { errOut = "virtual pointer unavailable"; return false; }
        pointerClickAt(ptr, a.x, a.y, btn, cnt);
        return true;
    }
    if (act == "mouse_down" || act == "mouse_up") {
        uint32_t btn = BTN_LEFT;
        if (!parseMouseButton(a.button, btn)) { errOut = "invalid button"; return false; }
        if (!ensurePtr(ptr, ptrOpen)) { errOut = "virtual pointer unavailable"; return false; }
        if (a.hasX && a.hasY) {
            pointerMoveAbs(ptr, a.x, a.y);
            wl_display_roundtrip(ptr.display);
            sleepBriefMs(20);
        }
        pointerButtonEvent(ptr, btn, act == "mouse_down");
        return true;
    }
    if (act == "drag" || act == "swipe" || act == "drag_path") {
        uint32_t btn = BTN_LEFT;
        if (!parseMouseButton(a.button, btn)) { errOut = "invalid button"; return false; }
        std::vector<ScreenPoint> pts = a.path;
        if (pts.empty() && a.hasX && a.hasY && a.hasX2 && a.hasY2) {
            pts = {{a.x, a.y}, {a.x2, a.y2}};
        }
        if (pts.size() < 2) { errOut = "drag requires x1/y1/x2/y2 or path"; return false; }
        if (!ensurePtr(ptr, ptrOpen)) { errOut = "virtual pointer unavailable"; return false; }
        const int32_t st = a.steps > 1 ? a.steps : 16;
        pointerDragPath(ptr, pts, btn, st, a.durationMs > 0 ? a.durationMs : 300);
        return true;
    }
    if (act == "scroll") {
        if (a.direction.empty()) { errOut = "scroll requires direction"; return false; }
        if (!ensurePtr(ptr, ptrOpen)) { errOut = "virtual pointer unavailable"; return false; }
        const int32_t st = a.steps > 0 ? a.steps : 5;
        if (!pointerScrollSteps(ptr, a.direction, st, a.stepPx > 0 ? a.stepPx : 15,
                                a.hasX && a.hasY, a.x, a.y)) {
            errOut = "invalid scroll direction";
            return false;
        }
        return true;
    }
    if (act == "key" || act == "hotkey" || act == "press_key") {
        const std::string spec = !a.keys.empty() ? joinKeysSpec(a.keys) : a.key;
        KeyCombo combo;
        if (!parseKeyCombo(spec, combo)) { errOut = "invalid key combo"; return false; }
        if (!ensureKbd(kbd, kbdOpen)) { errOut = "virtual keyboard unavailable"; return false; }
        return sendVirtualKeyCombo(kbd, combo);
    }
    if (act == "key_down" || act == "key_up") {
        if (a.key.empty()) { errOut = "key_down/key_up requires key"; return false; }
        if (!ensureKbd(kbd, kbdOpen)) { errOut = "virtual keyboard unavailable"; return false; }
        return (act == "key_down") ? virtualKeyDown(kbd, a.key) : virtualKeyUp(kbd, a.key);
    }
    if (act == "type" || act == "type_text") {
        if (!ensureKbd(kbd, kbdOpen)) { errOut = "virtual keyboard unavailable"; return false; }
        TypeMode tm = TypeMode::Auto;
        if (a.mode == "keys") tm = TypeMode::KeysOnly;
        else if (a.mode == "paste") tm = TypeMode::PasteOnly;
        bool pasted = false;
        return performTypeText(kbd, a.text, tm, a.enter, 12, pasted);
    }
    errOut = "unknown batch action '" + act + "'";
    return false;
}

} // namespace

int cmdBatch(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    std::string specArg;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        if (specArg.empty()) specArg = argv[i];
    }
    if (specArg.empty()) {
        std::fprintf(stderr, "usage: ior-desktop batch [--json] <json-array|@file|->\n");
        return 2;
    }
    std::string payload;
    if (!readSpecPayload(specArg, payload)) {
        std::fprintf(stderr, "ior-desktop: unable to read batch payload '%s'\n", specArg.c_str());
        return 2;
    }
    std::vector<BatchAction> actions;
    std::string err;
    if (!parseBatchActionsJson(payload, actions, err)) {
        std::fprintf(stderr, "ior-desktop: batch parse error: %s\n", err.c_str());
        return 2;
    }

    VirtualPointerState ptr;
    VirtualKeyboardState kbd;
    bool ptrOpen = false, kbdOpen = false;
    size_t executed = 0;
    bool allOk = true;
    for (size_t i = 0; i < actions.size(); ++i) {
        if (!executeOneAction(actions[i], ptr, ptrOpen, kbd, kbdOpen, err)) {
            allOk = false;
            err = "step " + std::to_string(i) + " (" + actions[i].action + "): " + err;
            break;
        }
        ++executed;
        if (i + 1 < actions.size()) sleepBriefMs(20);
    }
    if (kbdOpen) closeVirtualKeyboard(kbd);
    if (ptrOpen) closeVirtualPointer(ptr);

    if (jsonOut) {
        std::printf("{\"ok\":%s,\"executed\":%zu,\"total\":%zu,\"error\":%s}\n",
                    jsonBool(allOk), executed, actions.size(),
                    allOk ? "null" : jsonQuote(err).c_str());
    } else if (allOk) {
        std::printf("batch\tok\texecuted=%zu\n", executed);
    } else {
        std::fprintf(stderr, "ior-desktop: batch failed: %s\n", err.c_str());
    }
    return allOk ? 0 : 1;
}

} // namespace ior
