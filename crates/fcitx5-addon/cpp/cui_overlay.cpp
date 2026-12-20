// Unified Linux CUI transparent overlay coordinator & pure anchor calculator.
// Pure `struct` + free functions (0 `class`).
#include "cui_overlay.h"

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <ctime>
#include <fstream>
#include <string>

namespace ior {
namespace {

constexpr int32_t kCaretGap = 6;
constexpr int32_t kScreenMargin = 8;
constexpr int32_t kVoiceBottomMargin = 42;
constexpr uint64_t kDarkProbeTtlMs = 10'000;

bool stringContainsCaseInsensitive(const std::string& hay,
                                   const char* needle) {
    if (needle == nullptr || needle[0] == '\0') {
        return false;
    }
    std::string lowerHay;
    lowerHay.reserve(hay.size());
    for (unsigned char c : hay) {
        lowerHay.push_back(
            (c >= 'A' && c <= 'Z') ? static_cast<char>(c + ('a' - 'A'))
                                   : static_cast<char>(c));
    }
    return lowerHay.find(needle) != std::string::npos;
}

bool probeSystemDarkNow() {
    if (const char* gtkTheme = std::getenv("GTK_THEME");
        gtkTheme != nullptr && gtkTheme[0] != '\0') {
        const std::string t(gtkTheme);
        if (stringContainsCaseInsensitive(t, "dark")) {
            return true;
        }
        if (stringContainsCaseInsensitive(t, "light")) {
            return false;
        }
    }
    if (const char* home = std::getenv("HOME"); home != nullptr && home[0]) {
        const std::string iniPath =
            std::string(home) + "/.config/gtk-3.0/settings.ini";
        std::ifstream in(iniPath);
        std::string line;
        while (std::getline(in, line)) {
            if (line.find("gtk-application-prefer-dark-theme") !=
                std::string::npos) {
                if (line.find("1") != std::string::npos ||
                    stringContainsCaseInsensitive(line, "true")) {
                    return true;
                }
                if (line.find("0") != std::string::npos ||
                    stringContainsCaseInsensitive(line, "false")) {
                    return false;
                }
            }
        }
    }
    return true;
}

void updatePrimaryBackend(CuiOverlayState& state) {
    state.hasWayland = state.hasOwnWayland || state.hasSharedWayland;
    if (state.hasWayland) {
        state.backend = CuiBackendKind::Wayland;
    } else if (state.hasX11) {
        state.backend = CuiBackendKind::X11;
    } else {
        state.backend = CuiBackendKind::None;
    }
}

bool anyWaylandVisible(const CuiOverlayState& state) {
    const auto isVis = [](const CuiWaylandState& wl) {
        return wl.visible || wl.panelV1Visible || wl.popupVisible;
    };
    return (state.hasOwnWayland && isVis(state.wayland)) ||
           (state.hasSharedWayland && isVis(state.waylandShared));
}

} // namespace

CuiPlacement computeCuiOverlayAnchor(const CuiAnchorInput& in) {
    CuiPlacement out;
    const int32_t pw = static_cast<int32_t>(std::max(1u, in.panelW));
    const int32_t ph = static_cast<int32_t>(std::max(1u, in.panelH));
    const int32_t padX = static_cast<int32_t>(std::lround(in.shadowPadX));
    const int32_t padTop = static_cast<int32_t>(std::lround(in.shadowPadTop));
    const int32_t padBot = static_cast<int32_t>(std::lround(in.shadowPadBottom));

    out.clickThrough = in.voiceMode;
    if (!out.clickThrough) {
        out.inputX = std::max(0, padX);
        out.inputY = std::max(0, padTop);
        out.inputW = std::max(1, pw - padX * 2);
        out.inputH = std::max(1, ph - padTop - padBot);
    }

    if ((in.voiceMode && in.voiceDockBottomCenter) || !in.hasCaret) {
        out.bottomCenter = true;
        out.bottomMargin = kVoiceBottomMargin;
        return out;
    }

    const int32_t sw = std::max(320, in.screenW);
    const int32_t sh = std::max(240, in.screenH);

    // Align the visual card left edge (caretX - shadowPadX) directly with caret.
    int32_t x = in.caretX - padX;
    const int32_t maxX = std::max(0, sw - pw - kScreenMargin);
    x = std::clamp(x, 0, maxX);

    // Place below the caret line by default; flip above when visible card clips bottom.
    const int32_t caretBottom = in.caretY + std::max(1, in.caretH);
    int32_t y = caretBottom + kCaretGap - padTop;
    if (y + ph - padBot > sh - kScreenMargin) {
        const int32_t above = in.caretY - kCaretGap - ph + padBot;
        if (above >= 0) {
            y = above;
        }
    }
    const int32_t maxY = std::max(0, sh - ph - kScreenMargin);
    y = std::clamp(y, 0, maxY);

    out.bottomCenter = false;
    out.x = x;
    out.y = y;
    out.bottomMargin = 0;
    return out;
}

bool initCuiOverlay(CuiOverlayState& state, CuiPointerCallbacks callbacks) {
    destroyCuiOverlay(state);
    if (initCuiWayland(state.wayland, callbacks)) {
        state.hasOwnWayland = true;
    }
    if (initCuiX11(state.x11, std::move(callbacks))) {
        state.hasX11 = true;
    }
    updatePrimaryBackend(state);
    return state.backend != CuiBackendKind::None;
}

bool initCuiOverlayWaylandAsync(CuiOverlayState& state, const char* displayName,
                                CuiPointerCallbacks callbacks) {
    state.hasOwnWayland =
        initCuiWaylandAsync(state.wayland, displayName, std::move(callbacks));
    updatePrimaryBackend(state);
    return state.hasOwnWayland;
}

void detachCuiOverlayOwnWayland(CuiOverlayState& state) {
    destroyCuiWayland(state.wayland);
    state.hasOwnWayland = false;
    updatePrimaryBackend(state);
    state.visible = anyWaylandVisible(state) || (state.hasX11 && state.x11.mapped);
}

bool attachCuiOverlayWaylandShared(CuiOverlayState& state,
                                   wl_display* sharedDisplay,
                                   CuiPointerCallbacks callbacks) {
    state.hasSharedWayland = attachCuiWaylandShared(
        state.waylandShared, sharedDisplay, std::move(callbacks));
    updatePrimaryBackend(state);
    return state.hasSharedWayland;
}

void detachCuiOverlayWayland(CuiOverlayState& state) {
    destroyCuiWayland(state.waylandShared);
    destroyCuiWayland(state.wayland);
    state.hasSharedWayland = false;
    state.hasOwnWayland = false;
    updatePrimaryBackend(state);
    state.visible = state.hasX11 && state.x11.mapped;
}

bool cuiOverlayHasPanelV1(const CuiOverlayState& state) {
    return (state.hasOwnWayland && state.wayland.inputPanelV1 != nullptr) ||
           (state.hasSharedWayland &&
            state.waylandShared.inputPanelV1 != nullptr);
}

bool initCuiOverlayX11(CuiOverlayState& state, CuiPointerCallbacks callbacks) {
    state.hasX11 = initCuiX11(state.x11, std::move(callbacks));
    updatePrimaryBackend(state);
    return state.hasX11;
}

int cuiOverlayWaylandFd(const CuiOverlayState& state) {
    return state.hasOwnWayland ? cuiWaylandFd(state.wayland) : -1;
}

int cuiOverlayFd(const CuiOverlayState& state) {
    if (const int fd = cuiOverlayWaylandFd(state); fd >= 0) {
        return fd;
    }
    if (state.hasX11) {
        return cuiX11Fd(state.x11);
    }
    return -1;
}

int cuiOverlayX11Fd(const CuiOverlayState& state) {
    return state.hasX11 ? cuiX11Fd(state.x11) : -1;
}

void cuiOverlayDisplayMetrics(const CuiOverlayState& state, int32_t& outW,
                              int32_t& outH, double& outScale) {
    if (state.hasWayland) {
        const int32_t sc = std::max(1, state.wayland.outputScale);
        outScale = static_cast<double>(sc);
        outW = std::max(320, state.wayland.outputW / sc);
        outH = std::max(240, state.wayland.outputH / sc);
        return;
    }
    if (state.hasX11) {
        outScale = 1.0;
        outW = std::max(320, state.x11.screenW);
        outH = std::max(240, state.x11.screenH);
        return;
    }
    outScale = 1.0;
    outW = 1920;
    outH = 1080;
}

void cuiOverlayX11Metrics(const CuiOverlayState& state, int32_t& outW,
                          int32_t& outH) {
    if (state.hasX11) {
        outW = std::max(320, state.x11.screenW);
        outH = std::max(240, state.x11.screenH);
    } else {
        outW = 1920;
        outH = 1080;
    }
}

double computeX11PixelScale(const CuiOverlayState& state,
                            double icScaleFactor) {
    if (state.hasWayland && state.wayland.outputW > 0 && state.x11.screenW > 0) {
        // Under XWayland: `outputW / x11.screenW` is 1.0 when native XWayland
        // HiDPI (`force_xwayland_scaling = true`) is active, or equals the
        // compositor upscale factor (e.g. 1.5) when XWayland runs in logical
        // space and the compositor zooms X11 windows up.
        const double compositorZoom =
            std::max(1.0, static_cast<double>(state.wayland.outputW) /
                              static_cast<double>(state.x11.screenW));
        double target = 1.0;
        if (state.x11.dpiScale > 0.5) {
            target = state.x11.dpiScale;
        } else if (icScaleFactor > 1.05) {
            target = icScaleFactor;
        } else {
            target = static_cast<double>(std::max(1, state.wayland.outputScale));
        }
        return std::clamp(target / compositorZoom, 1.0, 3.0);
    }
    if (state.x11.dpiScale > 0.5) {
        return std::clamp(state.x11.dpiScale, 0.75, 3.0);
    }
    if (icScaleFactor > 1.05) {
        return std::clamp(icScaleFactor, 1.0, 3.0);
    }
    return (state.x11.screenW >= 2400) ? 2.0 : 1.0;
}

bool dispatchCuiOverlay(CuiOverlayState& state) {
    bool ok = false;
    if (state.hasOwnWayland && !state.wayland.borrowedDisplay) {
        ok = dispatchCuiWayland(state.wayland) || ok;
    }
    if (state.hasX11) {
        ok = dispatchCuiX11(state.x11) || ok;
    }
    return ok;
}

bool dispatchCuiOverlayWayland(CuiOverlayState& state) {
    if (!state.hasOwnWayland) {
        return false;
    }
    if (!dispatchCuiWayland(state.wayland)) {
        detachCuiOverlayOwnWayland(state);
        return false;
    }
    return true;
}

bool dispatchCuiOverlayX11(CuiOverlayState& state) {
    if (!state.hasX11) {
        return false;
    }
    if (!dispatchCuiX11(state.x11)) {
        destroyCuiX11(state.x11);
        state.hasX11 = false;
        updatePrimaryBackend(state);
        return false;
    }
    return true;
}

bool presentCuiOverlayPanelV1(CuiOverlayState& state, const uint8_t* pixels,
                              uint32_t widthPx, uint32_t heightPx,
                              uint32_t logicalW, uint32_t logicalH,
                              const CuiPlacement& placement) {
    if (!state.hasWayland) {
        return false;
    }
    if (state.hasX11 && state.x11.mapped) {
        hideCuiX11(state.x11);
    }
    bool ok = false;
    if (state.hasOwnWayland && state.wayland.inputPanelV1 != nullptr) {
        if (state.hasSharedWayland) {
            hideCuiWayland(state.waylandShared);
        }
        ok = presentCuiWaylandPanelV1(state.wayland, pixels, widthPx, heightPx,
                                      logicalW, logicalH, placement);
    }
    if (!ok && state.hasSharedWayland &&
        state.waylandShared.inputPanelV1 != nullptr) {
        if (state.hasOwnWayland) {
            hideCuiWayland(state.wayland);
        }
        ok = presentCuiWaylandPanelV1(state.waylandShared, pixels, widthPx,
                                      heightPx, logicalW, logicalH, placement);
    }
    state.visible = ok;
    return ok;
}

bool presentCuiOverlayPopup(CuiOverlayState& state, wl_proxy* imProxy,
                            const uint8_t* pixels, uint32_t widthPx,
                            uint32_t heightPx, uint32_t logicalW,
                            uint32_t logicalH, const CuiPlacement& placement) {
    if (!state.hasSharedWayland) {
        return false;
    }
    if (state.hasX11 && state.x11.mapped) {
        hideCuiX11(state.x11);
    }
    if (state.hasOwnWayland) {
        hideCuiWayland(state.wayland);
    }
    const bool ok = presentCuiWaylandPopup(state.waylandShared, imProxy, pixels,
                                           widthPx, heightPx, logicalW,
                                           logicalH, placement);
    state.visible = ok;
    return ok;
}

bool presentCuiOverlayX11(CuiOverlayState& state, const uint8_t* pixels,
                          uint32_t widthPx, uint32_t heightPx,
                          uint32_t logicalW, uint32_t logicalH,
                          const CuiPlacement& placement) {
    if (!state.hasX11) {
        return false;
    }
    if (state.hasOwnWayland) {
        hideCuiWayland(state.wayland);
    }
    if (state.hasSharedWayland) {
        hideCuiWayland(state.waylandShared);
    }
    const bool ok = presentCuiX11(state.x11, pixels, widthPx, heightPx,
                                  logicalW, logicalH, placement);
    state.visible = ok;
    return ok;
}

bool presentCuiOverlay(CuiOverlayState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement) {
    bool ok = false;
    if (state.hasOwnWayland && state.wayland.layerShell != nullptr) {
        if (state.hasX11 && state.x11.mapped) {
            hideCuiX11(state.x11);
        }
        if (state.hasSharedWayland) {
            hideCuiWayland(state.waylandShared);
        }
        ok = presentCuiWayland(state.wayland, pixels, widthPx, heightPx,
                               logicalW, logicalH, placement);
    }
    if (!ok && state.hasSharedWayland &&
        state.waylandShared.layerShell != nullptr) {
        if (state.hasX11 && state.x11.mapped) {
            hideCuiX11(state.x11);
        }
        if (state.hasOwnWayland) {
            hideCuiWayland(state.wayland);
        }
        ok = presentCuiWayland(state.waylandShared, pixels, widthPx, heightPx,
                               logicalW, logicalH, placement);
    }
    if (!ok && state.hasX11) {
        ok = presentCuiX11(state.x11, pixels, widthPx, heightPx, logicalW,
                           logicalH, placement);
    }
    state.visible = ok;
    return ok;
}

void hideCuiOverlay(CuiOverlayState& state) {
    if (state.hasOwnWayland) {
        hideCuiWayland(state.wayland);
    }
    if (state.hasSharedWayland) {
        hideCuiWayland(state.waylandShared);
    }
    if (state.hasX11) {
        hideCuiX11(state.x11);
    }
    state.visible = false;
}

void destroyCuiOverlay(CuiOverlayState& state) {
    destroyCuiWayland(state.waylandShared);
    destroyCuiWayland(state.wayland);
    destroyCuiX11(state.x11);
    state.hasOwnWayland = false;
    state.hasSharedWayland = false;
    state.hasWayland = false;
    state.hasX11 = false;
    state.backend = CuiBackendKind::None;
    state.visible = false;
}

uint64_t cuiNowMs() {
    timespec ts{};
    ::clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000u +
           static_cast<uint64_t>(ts.tv_nsec / 1'000'000);
}

bool detectLinuxSystemDark(CuiOverlayState& state, uint64_t nowMs) {
    if (state.darkProbeAtMs == 0 ||
        nowMs >= state.darkProbeAtMs + kDarkProbeTtlMs) {
        state.cachedDark = probeSystemDarkNow();
        state.darkProbeAtMs = nowMs == 0 ? 1 : nowMs;
    }
    return state.cachedDark;
}

} // namespace ior
