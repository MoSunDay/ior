// Pure-functional Wayland screen geometry, virtual pointer, virtual keyboard,
// clipboard, and persistent session primitives for `ior-desktop` Computer Use.
#ifndef FCITX5_IOR_DESKTOP_INPUT_H_
#define FCITX5_IOR_DESKTOP_INPUT_H_

#include <cstdint>
#include <string>
#include <vector>

struct wl_display;
struct wl_registry;
struct wl_seat;
struct zwlr_virtual_pointer_manager_v1;
struct zwlr_virtual_pointer_v1;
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

struct ScreenPoint {
    int32_t x = 0;
    int32_t y = 0;
};

struct KeyCombo {
    bool ctrl = false;
    bool shift = false;
    bool alt = false;
    bool superMod = false;
    std::string keyName;
};

struct VirtualPointerState {
    wl_display* display = nullptr;
    wl_registry* registry = nullptr;
    wl_seat* seat = nullptr;
    zwlr_virtual_pointer_manager_v1* vptrMgr = nullptr;
    zwlr_virtual_pointer_v1* vptr = nullptr;
    DesktopScreen screen;
    std::vector<uint32_t> heldButtons;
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
    uint32_t depressedMods = 0;
    std::vector<uint32_t> heldEvdevKeys;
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
bool parsePointSpec(const std::string& spec, ScreenPoint& out);
bool isPurePrintableAscii(const std::string& text);
uint32_t clampToExtent(int32_t coord, int32_t origin, int32_t extent);

// Screen geometry via `zxdg_output_manager_v1` (with `wl_output` fallback).
bool queryDesktopScreen(DesktopScreen& out);
int cmdScreen(int argc, char** argv);

// Persistent virtual pointer primitives (`ior_desktop_pointer.cpp`).
bool openVirtualPointer(VirtualPointerState& s);
void closeVirtualPointer(VirtualPointerState& s);
void pointerMoveAbs(VirtualPointerState& s, int32_t x, int32_t y);
void pointerButtonEvent(VirtualPointerState& s, uint32_t button, bool pressed);
void pointerClickAt(VirtualPointerState& s, int32_t x, int32_t y,
                    uint32_t button, int count);
void pointerDragPath(VirtualPointerState& s,
                     const std::vector<ScreenPoint>& path, uint32_t button,
                     int32_t stepsPerSeg, int32_t durationMs);
bool pointerScrollSteps(VirtualPointerState& s, const std::string& dir,
                        int32_t steps, int32_t stepPx, bool hasAt, int32_t atX,
                        int32_t atY);

// Persistent virtual keyboard primitives (`ior_desktop_xkb.cpp`).
bool openVirtualKeyboard(VirtualKeyboardState& s);
void closeVirtualKeyboard(VirtualKeyboardState& s);
bool sendVirtualKeyCombo(VirtualKeyboardState& s, const KeyCombo& combo);
bool virtualKeyDown(VirtualKeyboardState& s, const std::string& keySpec);
bool virtualKeyUp(VirtualKeyboardState& s, const std::string& keySpec);
void sendVirtualAsciiText(VirtualKeyboardState& s, const std::string& text,
                          int delayMs);
bool performTypeText(VirtualKeyboardState& s, const std::string& text,
                     TypeMode mode, bool enter, int delayMs,
                     bool& usedPasteOut);

// Pointer, keyboard, and clipboard CLI subcommands.
int cmdMove(int argc, char** argv);
int cmdClick(int argc, char** argv, uint32_t defaultButton, int defaultCount);
int cmdDrag(int argc, char** argv);
int cmdDragPath(int argc, char** argv);
int cmdScroll(int argc, char** argv);
int cmdKey(int argc, char** argv);
int cmdType(int argc, char** argv);
int cmdClipboard(int argc, char** argv);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_INPUT_H_
