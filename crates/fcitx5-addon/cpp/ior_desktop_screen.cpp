// Pure-functional Wayland screen geometry (`zxdg_output_manager_v1` + `wl_output`)
// and virtual-pointer connection helpers shared by `screen` and pointer commands.
#include "ior_desktop_input.h"
#include "ior_desktop_json.h"
#include "ior_desktop_wl.h"
#include "wlr_virtual_input_v1.h"

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <time.h>
#include <unistd.h>

namespace ior {
namespace {

struct OutputNode {
    wl_output* wlOutput = nullptr;
    zxdg_output_v1* xdgOutput = nullptr;
    DesktopOutputInfo info;
    bool hasLogicalSize = false;
};

struct OutputProbeSession {
    wl_display* display = nullptr;
    wl_registry* registry = nullptr;
    zxdg_output_manager_v1* xdgOutMgr = nullptr;
    std::vector<OutputNode*> outputs;
};

void onWlOutGeometry(void*, wl_output*, int32_t, int32_t, int32_t, int32_t,
                     int32_t, const char*, const char*, int32_t) {}

void onWlOutMode(void* data, wl_output*, uint32_t flags, int32_t w, int32_t h,
                 int32_t) {
    if ((flags & WL_OUTPUT_MODE_CURRENT) != 0) {
        auto* n = static_cast<OutputNode*>(data);
        n->info.physW = w;
        n->info.physH = h;
    }
}

void onWlOutDone(void*, wl_output*) {}

void onWlOutScale(void* data, wl_output*, int32_t factor) {
    if (factor > 0) {
        static_cast<OutputNode*>(data)->info.intScale = factor;
    }
}

void onWlOutName(void* data, wl_output*, const char* name) {
    auto* n = static_cast<OutputNode*>(data);
    if (n->info.name.empty() && name != nullptr) {
        n->info.name = name;
    }
}

void onWlOutDesc(void*, wl_output*, const char*) {}

const wl_output_listener kWlOutputListener = {
    onWlOutGeometry, onWlOutMode, onWlOutDone, onWlOutScale,
#ifdef WL_OUTPUT_NAME_SINCE_VERSION
    onWlOutName, onWlOutDesc,
#endif
};

void onXdgPos(void* data, zxdg_output_v1*, int32_t x, int32_t y) {
    auto* n = static_cast<OutputNode*>(data);
    n->info.logicalX = x;
    n->info.logicalY = y;
}

void onXdgSize(void* data, zxdg_output_v1*, int32_t w, int32_t h) {
    auto* n = static_cast<OutputNode*>(data);
    n->info.logicalW = w;
    n->info.logicalH = h;
    n->hasLogicalSize = true;
}

void onXdgDone(void*, zxdg_output_v1*) {}

void onXdgName(void* data, zxdg_output_v1*, const char* name) {
    if (name != nullptr && name[0] != '\0') {
        static_cast<OutputNode*>(data)->info.name = name;
    }
}

void onXdgDesc(void*, zxdg_output_v1*, const char*) {}

const zxdg_output_v1_listener kXdgOutListener = {
    onXdgPos, onXdgSize, onXdgDone, onXdgName, onXdgDesc,
};

void onProbeGlobal(void* data, wl_registry* reg, uint32_t name,
                   const char* iface, uint32_t version) {
    auto* s = static_cast<OutputProbeSession*>(data);
    if (std::strcmp(iface, zxdg_output_manager_v1_interface.name) == 0 &&
        s->xdgOutMgr == nullptr) {
        const uint32_t v = version < 3 ? version : 3;
        s->xdgOutMgr = static_cast<zxdg_output_manager_v1*>(
            wl_registry_bind(reg, name, &zxdg_output_manager_v1_interface, v));
    } else if (std::strcmp(iface, wl_output_interface.name) == 0) {
        const uint32_t maxV =
#ifdef WL_OUTPUT_NAME_SINCE_VERSION
            4;
#else
            3;
#endif
        const uint32_t v = version < maxV ? version : maxV;
        auto* node = new OutputNode();
        node->wlOutput = static_cast<wl_output*>(
            wl_registry_bind(reg, name, &wl_output_interface, v));
        wl_output_add_listener(node->wlOutput, &kWlOutputListener, node);
        s->outputs.push_back(node);
    }
}

void onProbeRemove(void*, wl_registry*, uint32_t) {}

const wl_registry_listener kProbeListener = {onProbeGlobal, onProbeRemove};

void closeProbe(OutputProbeSession& s) {
    for (OutputNode* node : s.outputs) {
        if (node->xdgOutput != nullptr) zxdg_output_v1_destroy(node->xdgOutput);
        if (node->wlOutput != nullptr) wl_output_destroy(node->wlOutput);
        delete node;
    }
    s.outputs.clear();
    if (s.xdgOutMgr != nullptr) zxdg_output_manager_v1_destroy(s.xdgOutMgr);
    if (s.registry != nullptr) wl_registry_destroy(s.registry);
    if (s.display != nullptr) wl_display_disconnect(s.display);
}

DesktopScreen assembleScreen(const OutputProbeSession& s) {
    DesktopScreen scr;
    bool first = true;
    int32_t maxX = 0, maxY = 0;
    for (const OutputNode* node : s.outputs) {
        DesktopOutputInfo info = node->info;
        if (!node->hasLogicalSize && info.physW > 0 && info.physH > 0) {
            const int32_t sc = info.intScale > 0 ? info.intScale : 1;
            info.logicalW = info.physW / sc;
            info.logicalH = info.physH / sc;
        }
        if (info.logicalW <= 0 || info.logicalH <= 0) {
            continue;
        }
        if (info.name.empty()) {
            info.name = "output-" + std::to_string(scr.outputs.size());
        }
        if (first) {
            scr.minX = info.logicalX;
            scr.minY = info.logicalY;
            maxX = info.logicalX + info.logicalW;
            maxY = info.logicalY + info.logicalH;
            first = false;
        } else {
            scr.minX = std::min(scr.minX, info.logicalX);
            scr.minY = std::min(scr.minY, info.logicalY);
            maxX = std::max(maxX, info.logicalX + info.logicalW);
            maxY = std::max(maxY, info.logicalY + info.logicalH);
        }
        scr.outputs.push_back(info);
    }
    if (!first) {
        scr.width = maxX - scr.minX;
        scr.height = maxY - scr.minY;
    }
    return scr;
}

} // namespace

uint32_t monotonicNowMs() {
    struct timespec ts {};
    ::clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint32_t>(ts.tv_sec * 1000ULL + ts.tv_nsec / 1000000ULL);
}

void sleepBriefMs(int ms) {
    if (ms > 0) {
        ::usleep(static_cast<useconds_t>(ms) * 1000U);
    }
}

bool queryDesktopScreen(DesktopScreen& out) {
    OutputProbeSession s;
    const std::string disp = detectWaylandDisplay();
    s.display = wl_display_connect(disp.empty() ? nullptr : disp.c_str());
    if (s.display == nullptr) {
        return false;
    }
    s.registry = wl_display_get_registry(s.display);
    wl_registry_add_listener(s.registry, &kProbeListener, &s);
    wl_display_roundtrip(s.display);
    if (s.xdgOutMgr != nullptr) {
        for (OutputNode* node : s.outputs) {
            node->xdgOutput = zxdg_output_manager_v1_get_xdg_output(
                s.xdgOutMgr, node->wlOutput);
            zxdg_output_v1_add_listener(node->xdgOutput, &kXdgOutListener, node);
        }
        wl_display_roundtrip(s.display);
    } else if (!s.outputs.empty()) {
        wl_display_roundtrip(s.display);
    }
    out = assembleScreen(s);
    closeProbe(s);
    return out.width > 0 && out.height > 0;
}

int cmdScreen(int argc, char** argv) {
    const bool jsonOutput = hasFlag(argc, argv, "--json");
    DesktopScreen scr;
    if (!queryDesktopScreen(scr)) {
        std::fprintf(stderr, "ior-desktop: failed to query Wayland outputs\n");
        return 1;
    }
    if (jsonOutput) {
        std::printf("{\"width\":%d,\"height\":%d,\"origin_x\":%d,\"origin_y\":%d,\"outputs\":[",
                    scr.width, scr.height, scr.minX, scr.minY);
        for (size_t i = 0; i < scr.outputs.size(); ++i) {
            const auto& o = scr.outputs[i];
            const double sc = (o.logicalW > 0 && o.physW > 0)
                                  ? static_cast<double>(o.physW) / o.logicalW
                                  : static_cast<double>(o.intScale);
            if (i > 0) std::printf(",");
            std::printf(
                "{\"name\":%s,\"x\":%d,\"y\":%d,\"width\":%d,\"height\":%d,"
                "\"phys_width\":%d,\"phys_height\":%d,\"scale\":%.2f}",
                jsonQuote(o.name).c_str(), o.logicalX, o.logicalY, o.logicalW,
                o.logicalH, o.physW, o.physH, sc);
        }
        std::printf("]}\n");
        return 0;
    }
    std::printf("desktop\t%dx%d\torigin=%d,%d\n", scr.width, scr.height,
                scr.minX, scr.minY);
    for (const auto& o : scr.outputs) {
        const double sc = (o.logicalW > 0 && o.physW > 0)
                              ? static_cast<double>(o.physW) / o.logicalW
                              : static_cast<double>(o.intScale);
        std::printf("output\t%s\t%dx%d+%d+%d\tphys=%dx%d\tscale=%.2f\n",
                    o.name.c_str(), o.logicalW, o.logicalH, o.logicalX,
                    o.logicalY, o.physW, o.physH, sc);
    }
    return 0;
}

} // namespace ior
