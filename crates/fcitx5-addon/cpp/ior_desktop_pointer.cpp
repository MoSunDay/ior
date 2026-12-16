// Pure-functional Wayland virtual pointer (`zwlr_virtual_pointer_manager_v1`)
// Computer Use commands: `move`, `click`, `drag`/`swipe`, and `scroll`.
#include "ior_desktop_input.h"
#include "ior_desktop_wl.h"
#include "wlr_virtual_input_v1.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <linux/input-event-codes.h>

namespace ior {
namespace {

struct PointerSession {
    wl_display* display = nullptr;
    wl_registry* registry = nullptr;
    wl_seat* seat = nullptr;
    zwlr_virtual_pointer_manager_v1* vptrMgr = nullptr;
    zwlr_virtual_pointer_v1* vptr = nullptr;
};

void onRegGlobal(void* data, wl_registry* reg, uint32_t name,
                 const char* iface, uint32_t version) {
    auto* s = static_cast<PointerSession*>(data);
    if (std::strcmp(iface, wl_seat_interface.name) == 0 && s->seat == nullptr) {
        s->seat = static_cast<wl_seat*>(
            wl_registry_bind(reg, name, &wl_seat_interface, 1));
    } else if (std::strcmp(iface, zwlr_virtual_pointer_manager_v1_interface.name) == 0 &&
               s->vptrMgr == nullptr) {
        const uint32_t v = version < 2 ? version : 2;
        s->vptrMgr = static_cast<zwlr_virtual_pointer_manager_v1*>(
            wl_registry_bind(reg, name, &zwlr_virtual_pointer_manager_v1_interface, v));
    }
}

void onRegRemove(void*, wl_registry*, uint32_t) {}

const wl_registry_listener kRegListener = {onRegGlobal, onRegRemove};

void closePointer(PointerSession& s) {
    if (s.vptr != nullptr) {
        wl_display_flush(s.display);
        wl_display_roundtrip(s.display);
        sleepBriefMs(25);
        zwlr_virtual_pointer_v1_destroy(s.vptr);
        wl_display_roundtrip(s.display);
        s.vptr = nullptr;
    }
    if (s.vptrMgr != nullptr) zwlr_virtual_pointer_manager_v1_destroy(s.vptrMgr);
    if (s.seat != nullptr) wl_seat_destroy(s.seat);
    if (s.registry != nullptr) wl_registry_destroy(s.registry);
    if (s.display != nullptr) wl_display_disconnect(s.display);
    s = PointerSession{};
}

bool openPointer(PointerSession& s, DesktopScreen& scr) {
    if (!queryDesktopScreen(scr)) {
        std::fprintf(stderr, "ior-desktop: unable to determine desktop screen size\n");
        return false;
    }
    const std::string disp = detectWaylandDisplay();
    s.display = wl_display_connect(disp.empty() ? nullptr : disp.c_str());
    if (s.display == nullptr) {
        std::fprintf(stderr, "ior-desktop: Wayland display unavailable\n");
        return false;
    }
    s.registry = wl_display_get_registry(s.display);
    wl_registry_add_listener(s.registry, &kRegListener, &s);
    wl_display_roundtrip(s.display);
    if (s.vptrMgr == nullptr) {
        std::fprintf(stderr, "ior-desktop: zwlr_virtual_pointer_manager_v1 unavailable\n");
        closePointer(s);
        return false;
    }
    s.vptr = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(s.vptrMgr, s.seat);
    wl_display_roundtrip(s.display);
    return s.vptr != nullptr;
}

bool parseIntArg(const char* s, int32_t& out) {
    if (s == nullptr || s[0] == '\0') return false;
    char* end = nullptr;
    const long v = std::strtol(s, &end, 10);
    if (end == s || *end != '\0') return false;
    out = static_cast<int32_t>(v);
    return true;
}

void moveAbsolute(zwlr_virtual_pointer_v1* ptr, const DesktopScreen& scr,
                  int32_t x, int32_t y) {
    const uint32_t cx = clampToExtent(x, scr.minX, scr.width);
    const uint32_t cy = clampToExtent(y, scr.minY, scr.height);
    zwlr_virtual_pointer_v1_motion_absolute(
        ptr, monotonicNowMs(), cx, cy, static_cast<uint32_t>(scr.width),
        static_cast<uint32_t>(scr.height));
    zwlr_virtual_pointer_v1_frame(ptr);
}

} // namespace

bool parseMouseButton(const std::string& name, uint32_t& codeOut) {
    const std::string low = toLowerAscii(name);
    if (low == "left" || low == "l" || low == "1") {
        codeOut = BTN_LEFT;
        return true;
    }
    if (low == "right" || low == "r" || low == "2" || low == "3") {
        codeOut = BTN_RIGHT;
        return true;
    }
    if (low == "middle" || low == "mid" || low == "m") {
        codeOut = BTN_MIDDLE;
        return true;
    }
    return false;
}

uint32_t clampToExtent(int32_t coord, int32_t origin, int32_t extent) {
    if (extent <= 1) return 0;
    const int32_t rel = coord - origin;
    if (rel < 0) return 0;
    if (rel >= extent) return static_cast<uint32_t>(extent - 1);
    return static_cast<uint32_t>(rel);
}

int cmdMove(int argc, char** argv) {
    int32_t x = 0, y = 0;
    if (argc < 4 || !parseIntArg(argv[2], x) || !parseIntArg(argv[3], y)) {
        std::fprintf(stderr, "usage: ior-desktop move <x> <y>\n");
        return 2;
    }
    PointerSession s;
    DesktopScreen scr;
    if (!openPointer(s, scr)) return 1;
    moveAbsolute(s.vptr, scr, x, y);
    closePointer(s);
    std::printf("moved\t%d,%d\n", x, y);
    return 0;
}

int cmdClick(int argc, char** argv, uint32_t defaultButton, int defaultCount) {
    uint32_t button = defaultButton;
    int count = defaultCount;
    std::vector<int32_t> coords;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--button") == 0 && i + 1 < argc) {
            if (!parseMouseButton(argv[++i], button)) {
                std::fprintf(stderr, "ior-desktop: invalid button\n");
                return 2;
            }
        } else if (std::strcmp(argv[i], "--double") == 0) {
            count = 2;
        } else if (std::strcmp(argv[i], "--count") == 0 && i + 1 < argc) {
            int32_t c = 1;
            if (!parseIntArg(argv[++i], c) || c < 1 || c > 5) return 2;
            count = c;
        } else {
            int32_t v = 0;
            if (!parseIntArg(argv[i], v)) {
                std::fprintf(stderr, "usage: ior-desktop click [--button left|right|middle] [--double|--count N] <x> <y>\n");
                return 2;
            }
            coords.push_back(v);
        }
    }
    if (coords.size() != 2) {
        std::fprintf(stderr, "usage: ior-desktop click [--button left|right|middle] [--double|--count N] <x> <y>\n");
        return 2;
    }
    PointerSession s;
    DesktopScreen scr;
    if (!openPointer(s, scr)) return 1;
    moveAbsolute(s.vptr, scr, coords[0], coords[1]);
    wl_display_roundtrip(s.display);
    sleepBriefMs(25);
    for (int k = 0; k < count; ++k) {
        zwlr_virtual_pointer_v1_button(s.vptr, monotonicNowMs(), button,
                                       WL_POINTER_BUTTON_STATE_PRESSED);
        zwlr_virtual_pointer_v1_frame(s.vptr);
        wl_display_roundtrip(s.display);
        sleepBriefMs(35);
        zwlr_virtual_pointer_v1_button(s.vptr, monotonicNowMs(), button,
                                       WL_POINTER_BUTTON_STATE_RELEASED);
        zwlr_virtual_pointer_v1_frame(s.vptr);
        wl_display_roundtrip(s.display);
        if (k + 1 < count) sleepBriefMs(75);
    }
    closePointer(s);
    std::printf("clicked\t%d,%d\tcount=%d\n", coords[0], coords[1], count);
    return 0;
}

int cmdDrag(int argc, char** argv) {
    uint32_t button = BTN_LEFT;
    int32_t steps = 20, durationMs = 300;
    std::vector<int32_t> coords;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--button") == 0 && i + 1 < argc) {
            if (!parseMouseButton(argv[++i], button)) return 2;
        } else if (std::strcmp(argv[i], "--steps") == 0 && i + 1 < argc) {
            if (!parseIntArg(argv[++i], steps) || steps < 2 || steps > 200) return 2;
        } else if (std::strcmp(argv[i], "--duration-ms") == 0 && i + 1 < argc) {
            if (!parseIntArg(argv[++i], durationMs) || durationMs < 20 || durationMs > 10000) return 2;
        } else {
            int32_t v = 0;
            if (!parseIntArg(argv[i], v)) return 2;
            coords.push_back(v);
        }
    }
    if (coords.size() != 4) {
        std::fprintf(stderr, "usage: ior-desktop drag <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS]\n");
        return 2;
    }
    PointerSession s;
    DesktopScreen scr;
    if (!openPointer(s, scr)) return 1;
    moveAbsolute(s.vptr, scr, coords[0], coords[1]);
    wl_display_roundtrip(s.display);
    sleepBriefMs(25);
    zwlr_virtual_pointer_v1_button(s.vptr, monotonicNowMs(), button,
                                   WL_POINTER_BUTTON_STATE_PRESSED);
    zwlr_virtual_pointer_v1_frame(s.vptr);
    wl_display_roundtrip(s.display);
    const int stepDelay = std::max(5, durationMs / steps);
    for (int step = 1; step <= steps; ++step) {
        const double t = static_cast<double>(step) / steps;
        const int32_t nx = static_cast<int32_t>(std::lround(coords[0] + (coords[2] - coords[0]) * t));
        const int32_t ny = static_cast<int32_t>(std::lround(coords[1] + (coords[3] - coords[1]) * t));
        moveAbsolute(s.vptr, scr, nx, ny);
        wl_display_flush(s.display);
        sleepBriefMs(stepDelay);
    }
    zwlr_virtual_pointer_v1_button(s.vptr, monotonicNowMs(), button,
                                   WL_POINTER_BUTTON_STATE_RELEASED);
    zwlr_virtual_pointer_v1_frame(s.vptr);
    closePointer(s);
    std::printf("dragged\t%d,%d->%d,%d\n", coords[0], coords[1], coords[2], coords[3]);
    return 0;
}

int cmdScroll(int argc, char** argv) {
    if (argc < 3) {
        std::fprintf(stderr, "usage: ior-desktop scroll <up|down|left|right> [steps] [--at x y]\n");
        return 2;
    }
    const std::string dir = toLowerAscii(argv[2]);
    uint32_t axis = WL_POINTER_AXIS_VERTICAL_SCROLL;
    int32_t sign = 1;
    if (dir == "down") {
        axis = WL_POINTER_AXIS_VERTICAL_SCROLL;
        sign = 1;
    } else if (dir == "up") {
        axis = WL_POINTER_AXIS_VERTICAL_SCROLL;
        sign = -1;
    } else if (dir == "right") {
        axis = WL_POINTER_AXIS_HORIZONTAL_SCROLL;
        sign = 1;
    } else if (dir == "left") {
        axis = WL_POINTER_AXIS_HORIZONTAL_SCROLL;
        sign = -1;
    } else {
        std::fprintf(stderr, "ior-desktop: invalid scroll direction '%s'\n", argv[2]);
        return 2;
    }
    int32_t steps = 5, stepPx = 15, atX = 0, atY = 0;
    bool hasAt = false;
    for (int i = 3; i < argc; ++i) {
        if (std::strcmp(argv[i], "--at") == 0 && i + 2 < argc) {
            if (!parseIntArg(argv[i + 1], atX) || !parseIntArg(argv[i + 2], atY)) return 2;
            hasAt = true;
            i += 2;
        } else if (std::strcmp(argv[i], "--step-px") == 0 && i + 1 < argc) {
            if (!parseIntArg(argv[++i], stepPx) || stepPx < 1 || stepPx > 500) return 2;
        } else if (!parseIntArg(argv[i], steps) || steps < 1 || steps > 200) {
            return 2;
        }
    }
    PointerSession s;
    DesktopScreen scr;
    if (!openPointer(s, scr)) return 1;
    if (hasAt) {
        moveAbsolute(s.vptr, scr, atX, atY);
        wl_display_roundtrip(s.display);
        sleepBriefMs(25);
    }
    for (int i = 0; i < steps; ++i) {
        const uint32_t ts = monotonicNowMs();
        const wl_fixed_t val = wl_fixed_from_int(sign * stepPx);
        zwlr_virtual_pointer_v1_axis_source(s.vptr, WL_POINTER_AXIS_SOURCE_WHEEL);
        zwlr_virtual_pointer_v1_axis_discrete(s.vptr, ts, axis, val, sign);
        zwlr_virtual_pointer_v1_frame(s.vptr);
        wl_display_roundtrip(s.display);
        sleepBriefMs(20);
    }
    closePointer(s);
    std::printf("scrolled\t%s\tsteps=%d\n", dir.c_str(), steps);
    return 0;
}

} // namespace ior
