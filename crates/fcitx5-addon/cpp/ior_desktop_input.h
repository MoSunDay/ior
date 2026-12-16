// Pure-functional Wayland screen geometry, virtual pointer, virtual keyboard,
// and clipboard helpers for `ior-desktop` Computer Use commands.
#ifndef FCITX5_IOR_DESKTOP_INPUT_H_
#define FCITX5_IOR_DESKTOP_INPUT_H_

#include <cstdint>
#include <string>
#include <vector>

struct wl_display;
struct wl_registry;
struct wl_seat;
struct zwp_virtual_keyboard_manager_v1;
struct zwp_virtual_keyboard_v1;
struct xkb_context;
struct xkb_keymap;

namespace ior {

struct DesktopOutputInfo {
    std::string name;
    int32_t logicalX = 0;
    int32_t logicalY = 0;
    int32_t logicalW = 0;
    int32_t logicalH = 0;
    int32_t physW = 0;
    int32_t physH = 0;
    int32_t intScale = 1;
};

struct DesktopScreen {
    int32_t minX = 0;
    int32_t minY = 0;
    int32_t width = 0;
    int32_t height = 0;
    std::vector<DesktopOutputInfo> outputs;
};

struct KeyCombo {
    bool ctrl = false;
    bool shift = false;
    bool alt = false;
    bool superMod = false;
    std::string keyName;
};

struct VirtualKeyboardState {
    wl_display* display = nullptr;
    wl_registry* registry = nullptr;
    wl_seat* seat = nullptr;
    zwp_virtual_keyboard_manager_v1* vkbdMgr = nullptr;
    zwp_virtual_keyboard_v1* vkbd = nullptr;
    xkb_context* xkbCtx = nullptr;
    xkb_keymap* keymap = nullptr;
    uint32_t modShift = 0;
    uint32_t modCtrl = 0;
    uint32_t modAlt = 0;
    uint32_t modSuper = 0;
};

enum class TypeMode {
    Auto,
    KeysOnly,
    PasteOnly,
};

// Shared monotonic timing & pure parsing helpers (unit-tested without Wayland).
uint32_t monotonicNowMs();
void sleepBriefMs(int ms);
bool parseMouseButton(const std::string& name, uint32_t& codeOut);
bool parseKeyCombo(const std::string& spec, KeyCombo& out);
bool isPurePrintableAscii(const std::string& text);
uint32_t clampToExtent(int32_t coord, int32_t origin, int32_t extent);

// Screen geometry via `zxdg_output_manager_v1` (with `wl_output` fallback).
bool queryDesktopScreen(DesktopScreen& out);
int cmdScreen();

// Virtual keyboard session helpers (`ior_desktop_xkb.cpp`).
bool openVirtualKeyboard(VirtualKeyboardState& s);
void closeVirtualKeyboard(VirtualKeyboardState& s);
bool sendVirtualKeyCombo(VirtualKeyboardState& s, const KeyCombo& combo);
void sendVirtualAsciiText(VirtualKeyboardState& s, const std::string& text,
                          int delayMs);

// Pointer subcommands (`move`, `click`, `right-click`, `double-click`, `drag`/`swipe`, `scroll`).
int cmdMove(int argc, char** argv);
int cmdClick(int argc, char** argv, uint32_t defaultButton, int defaultCount);
int cmdDrag(int argc, char** argv);
int cmdScroll(int argc, char** argv);

// Keyboard & clipboard subcommands (`key`, `type`, `clipboard`).
int cmdKey(int argc, char** argv);
int cmdType(int argc, char** argv);
int cmdClipboard(int argc, char** argv);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_INPUT_H_
