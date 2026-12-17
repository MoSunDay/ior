// Pure-functional Wayland virtual pointer (`zwlr_virtual_pointer_manager_v1`)
// primitives and CLI commands: `move`, `click`, `drag`, `drag-path`, `scroll`.
#include "ior_desktop_input.h"
#include "ior_desktop_a11y.h"
#include "ior_desktop_json.h"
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

void onRegGlobal(void* data, wl_registry* reg, uint32_t name,
                 const char* iface, uint32_t version) {
    auto* s = static_cast<VirtualPointerState*>(data);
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

bool parseIntArg(const char* s, int32_t& out) {
    if (s == nullptr || s[0] == '\0') return false;
    char* end = nullptr;
    const long v = std::strtol(s, &end, 10);
    if (end == s || *end != '\0') return false;
    out = static_cast<int32_t>(v);
    return true;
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

bool parsePointSpec(const std::string& spec, ScreenPoint& out) {
    const size_t comma = spec.find(',');
    if (comma == std::string::npos || spec.find(',', comma + 1) != std::string::npos) {
        return false;
    }
    const std::string sx = spec.substr(0, comma);
    const std::string sy = spec.substr(comma + 1);
    return parseIntArg(sx.c_str(), out.x) && parseIntArg(sy.c_str(), out.y);
}

uint32_t clampToExtent(int32_t coord, int32_t origin, int32_t extent) {
    if (extent <= 1) return 0;
    const int32_t rel = coord - origin;
    if (rel < 0) return 0;
    if (rel >= extent) return static_cast<uint32_t>(extent - 1);
    return static_cast<uint32_t>(rel);
}

bool openVirtualPointer(VirtualPointerState& s) {
    if (!queryDesktopScreen(s.screen)) {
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
        closeVirtualPointer(s);
        return false;
    }
    s.vptr = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(s.vptrMgr, s.seat);
    wl_display_roundtrip(s.display);
    return s.vptr != nullptr;
}

void closeVirtualPointer(VirtualPointerState& s) {
    if (s.vptr != nullptr) {
        for (auto it = s.heldButtons.rbegin(); it != s.heldButtons.rend(); ++it) {
            zwlr_virtual_pointer_v1_button(s.vptr, monotonicNowMs(), *it,
                                           WL_POINTER_BUTTON_STATE_RELEASED);
            zwlr_virtual_pointer_v1_frame(s.vptr);
        }
        s.heldButtons.clear();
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
    s = VirtualPointerState{};
}

void pointerMoveAbs(VirtualPointerState& s, int32_t x, int32_t y) {
    const uint32_t cx = clampToExtent(x, s.screen.minX, s.screen.width);
    const uint32_t cy = clampToExtent(y, s.screen.minY, s.screen.height);
    zwlr_virtual_pointer_v1_motion_absolute(
        s.vptr, monotonicNowMs(), cx, cy, static_cast<uint32_t>(s.screen.width),
        static_cast<uint32_t>(s.screen.height));
    zwlr_virtual_pointer_v1_frame(s.vptr);
}

void pointerButtonEvent(VirtualPointerState& s, uint32_t button, bool pressed) {
    zwlr_virtual_pointer_v1_button(
        s.vptr, monotonicNowMs(), button,
        pressed ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
    zwlr_virtual_pointer_v1_frame(s.vptr);
    wl_display_roundtrip(s.display);
    if (pressed) {
        if (std::find(s.heldButtons.begin(), s.heldButtons.end(), button) == s.heldButtons.end()) {
            s.heldButtons.push_back(button);
        }
    } else {
        s.heldButtons.erase(
            std::remove(s.heldButtons.begin(), s.heldButtons.end(), button),
            s.heldButtons.end());
    }
}

void pointerClickAt(VirtualPointerState& s, int32_t x, int32_t y,
                    uint32_t button, int count) {
    pointerMoveAbs(s, x, y);
    wl_display_roundtrip(s.display);
    sleepBriefMs(25);
    for (int k = 0; k < count; ++k) {
        pointerButtonEvent(s, button, true);
        sleepBriefMs(35);
        pointerButtonEvent(s, button, false);
        if (k + 1 < count) sleepBriefMs(75);
    }
}

void pointerDragPath(VirtualPointerState& s,
                     const std::vector<ScreenPoint>& path, uint32_t button,
                     int32_t stepsPerSeg, int32_t durationMs) {
    if (path.size() < 2) return;
    pointerMoveAbs(s, path[0].x, path[0].y);
    wl_display_roundtrip(s.display);
    sleepBriefMs(25);
    pointerButtonEvent(s, button, true);
    const int totalSteps = std::max(2, static_cast<int>(path.size() - 1) * std::max(2, stepsPerSeg));
    const int stepDelay = std::max(5, durationMs / totalSteps);
    for (size_t seg = 0; seg + 1 < path.size(); ++seg) {
        const auto a = path[seg];
        const auto b = path[seg + 1];
        const int n = std::max(2, stepsPerSeg);
        for (int step = 1; step <= n; ++step) {
            const double t = static_cast<double>(step) / n;
            const int32_t nx = static_cast<int32_t>(std::lround(a.x + (b.x - a.x) * t));
            const int32_t ny = static_cast<int32_t>(std::lround(a.y + (b.y - a.y) * t));
            pointerMoveAbs(s, nx, ny);
            wl_display_flush(s.display);
            sleepBriefMs(stepDelay);
        }
    }
    pointerButtonEvent(s, button, false);
}

bool pointerScrollSteps(VirtualPointerState& s, const std::string& rawDir,
                        int32_t steps, int32_t stepPx, bool hasAt, int32_t atX,
                        int32_t atY) {
    const std::string dir = toLowerAscii(rawDir);
    uint32_t axis = WL_POINTER_AXIS_VERTICAL_SCROLL;
    int32_t sign = 1;
    if (dir == "down") { axis = WL_POINTER_AXIS_VERTICAL_SCROLL; sign = 1; }
    else if (dir == "up") { axis = WL_POINTER_AXIS_VERTICAL_SCROLL; sign = -1; }
    else if (dir == "right") { axis = WL_POINTER_AXIS_HORIZONTAL_SCROLL; sign = 1; }
    else if (dir == "left") { axis = WL_POINTER_AXIS_HORIZONTAL_SCROLL; sign = -1; }
    else return false;

    if (hasAt) {
        pointerMoveAbs(s, atX, atY);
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
    return true;
}

int cmdMove(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    std::vector<int32_t> coords;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        int32_t v = 0;
        if (!parseIntArg(argv[i], v)) {
            std::fprintf(stderr, "usage: ior-desktop move <x> <y> [--json]\n");
            return 2;
        }
        coords.push_back(v);
    }
    if (coords.size() != 2) {
        std::fprintf(stderr, "usage: ior-desktop move <x> <y> [--json]\n");
        return 2;
    }
    VirtualPointerState s;
    if (!openVirtualPointer(s)) return 1;
    pointerMoveAbs(s, coords[0], coords[1]);
    closeVirtualPointer(s);
    if (jsonOut) std::printf("{\"ok\":true,\"action\":\"move\",\"x\":%d,\"y\":%d}\n", coords[0], coords[1]);
    else std::printf("moved\t%d,%d\n", coords[0], coords[1]);
    return 0;
}

int cmdClick(int argc, char** argv, uint32_t defaultButton, int defaultCount) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    uint32_t button = defaultButton;
    int count = defaultCount;
    std::string refId;
    std::vector<int32_t> coords;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        if (std::strcmp(argv[i], "--button") == 0 && i + 1 < argc) {
            if (!parseMouseButton(argv[++i], button)) {
                std::fprintf(stderr, "ior-desktop: invalid button\n");
                return 2;
            }
        } else if (std::strcmp(argv[i], "--ref") == 0 && i + 1 < argc) {
            refId = argv[++i];
        } else if (std::strcmp(argv[i], "--double") == 0) {
            count = 2;
        } else if (std::strcmp(argv[i], "--triple") == 0) {
            count = 3;
        } else if (std::strcmp(argv[i], "--count") == 0 && i + 1 < argc) {
            int32_t c = 1;
            if (!parseIntArg(argv[++i], c) || c < 1 || c > 5) return 2;
            count = c;
        } else {
            int32_t v = 0;
            if (!parseIntArg(argv[i], v)) {
                std::fprintf(stderr, "usage: ior-desktop click [--button left|right|middle] [--double|--triple|--count N] [--ref eN | <x> <y>] [--json]\n");
                return 2;
            }
            coords.push_back(v);
        }
    }
    if (!refId.empty()) {
        CachedElementRef el;
        if (!resolveCachedElementRef(refId, el)) {
            std::fprintf(stderr, "ior-desktop: ref '%s' not found (run `ior-desktop a11y tree` first)\n",
                         refId.c_str());
            return 1;
        }
        if (el.coordsSpace == "screen") {
            coords = {el.centerX, el.centerY};
        } else if (el.hasAction && button == BTN_LEFT && count == 1) {
            const bool ok = invokeA11yAct(refId, "", jsonOut);
            if (jsonOut) {
                std::printf("{\"ok\":%s,\"action\":\"click\",\"via\":\"atspi\",\"ref\":%s}\n",
                            jsonBool(ok), jsonQuote(refId).c_str());
            }
            return ok ? 0 : 1;
        } else {
            std::fprintf(stderr, "ior-desktop: ref '%s' only has window-relative coordinates; use `ior-desktop see` for screen coordinates or `ior-desktop act %s`\n",
                         refId.c_str(), refId.c_str());
            return 1;
        }
    }
    if (coords.size() != 2) {
        std::fprintf(stderr, "usage: ior-desktop click [--button left|right|middle] [--double|--triple|--count N] [--ref eN | <x> <y>] [--json]\n");
        return 2;
    }
    VirtualPointerState s;
    if (!openVirtualPointer(s)) return 1;
    pointerClickAt(s, coords[0], coords[1], button, count);
    closeVirtualPointer(s);
    if (jsonOut) {
        std::printf("{\"ok\":true,\"action\":\"click\",\"x\":%d,\"y\":%d,\"count\":%d}\n",
                    coords[0], coords[1], count);
    } else {
        std::printf("clicked\t%d,%d\tcount=%d\n", coords[0], coords[1], count);
    }
    return 0;
}

int cmdDrag(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    uint32_t button = BTN_LEFT;
    int32_t steps = 20, durationMs = 300;
    std::vector<int32_t> coords;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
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
        std::fprintf(stderr, "usage: ior-desktop drag <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS] [--json]\n");
        return 2;
    }
    VirtualPointerState s;
    if (!openVirtualPointer(s)) return 1;
    pointerDragPath(s, {{coords[0], coords[1]}, {coords[2], coords[3]}}, button, steps, durationMs);
    closeVirtualPointer(s);
    if (jsonOut) {
        std::printf("{\"ok\":true,\"action\":\"drag\",\"from\":[%d,%d],\"to\":[%d,%d]}\n",
                    coords[0], coords[1], coords[2], coords[3]);
    } else {
        std::printf("dragged\t%d,%d->%d,%d\n", coords[0], coords[1], coords[2], coords[3]);
    }
    return 0;
}

int cmdDragPath(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    uint32_t button = BTN_LEFT;
    int32_t steps = 12, durationMs = 350;
    std::vector<ScreenPoint> path;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        if (std::strcmp(argv[i], "--button") == 0 && i + 1 < argc) {
            if (!parseMouseButton(argv[++i], button)) return 2;
        } else if (std::strcmp(argv[i], "--steps") == 0 && i + 1 < argc) {
            if (!parseIntArg(argv[++i], steps) || steps < 2 || steps > 200) return 2;
        } else if (std::strcmp(argv[i], "--duration-ms") == 0 && i + 1 < argc) {
            if (!parseIntArg(argv[++i], durationMs) || durationMs < 20 || durationMs > 10000) return 2;
        } else {
            ScreenPoint pt;
            if (!parsePointSpec(argv[i], pt)) {
                std::fprintf(stderr, "usage: ior-desktop drag-path <x1,y1> <x2,y2> [x3,y3 ...] [--steps N] [--duration-ms MS] [--json]\n");
                return 2;
            }
            path.push_back(pt);
        }
    }
    if (path.size() < 2) {
        std::fprintf(stderr, "usage: ior-desktop drag-path <x1,y1> <x2,y2> [x3,y3 ...]\n");
        return 2;
    }
    VirtualPointerState s;
    if (!openVirtualPointer(s)) return 1;
    pointerDragPath(s, path, button, steps, durationMs);
    closeVirtualPointer(s);
    if (jsonOut) {
        std::printf("{\"ok\":true,\"action\":\"drag-path\",\"points\":%zu}\n", path.size());
    } else {
        std::printf("dragged_path\tpoints=%zu\n", path.size());
    }
    return 0;
}

int cmdScroll(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    if (argc < 3) {
        std::fprintf(stderr, "usage: ior-desktop scroll <up|down|left|right> [steps] [--at x y] [--json]\n");
        return 2;
    }
    const std::string dir = toLowerAscii(argv[2]);
    int32_t steps = 5, stepPx = 15, atX = 0, atY = 0;
    bool hasAt = false;
    for (int i = 3; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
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
    VirtualPointerState s;
    if (!openVirtualPointer(s)) return 1;
    const bool ok = pointerScrollSteps(s, dir, steps, stepPx, hasAt, atX, atY);
    closeVirtualPointer(s);
    if (!ok) {
        std::fprintf(stderr, "ior-desktop: invalid scroll direction '%s'\n", argv[2]);
        return 2;
    }
    if (jsonOut) {
        std::printf("{\"ok\":true,\"action\":\"scroll\",\"direction\":%s,\"steps\":%d}\n",
                    jsonQuote(dir).c_str(), steps);
    } else {
        std::printf("scrolled\t%s\tsteps=%d\n", dir.c_str(), steps);
    }
    return 0;
}

} // namespace ior
