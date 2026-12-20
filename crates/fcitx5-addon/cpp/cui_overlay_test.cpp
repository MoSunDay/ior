// Standalone unit tests for Linux CUI overlay anchor placement, clamping,
// headless safety, and backend fallback routing (pure functions, 0 `class`).
#include "cui_im_popup.h"
#include "cui_overlay.h"

#include <cmath>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <string>

namespace {

int gFailures = 0;

void expect(bool cond, const char* name, const std::string& msg) {
    if (!cond) {
        std::cerr << "FAIL [" << name << "]: " << msg << "\n";
        ++gFailures;
    }
}

void testCaretAnchorBelowAndShadowOffset() {
    ior::CuiAnchorInput in;
    in.screenW = 1920;
    in.screenH = 1080;
    in.panelW = 360;
    in.panelH = 110;
    in.caretX = 400;
    in.caretY = 300;
    in.caretW = 2;
    in.caretH = 20;
    in.hasCaret = true;
    in.voiceMode = false;
    in.shadowPadX = 22.0f;
    in.shadowPadTop = 16.0f;

    const auto p = ior::computeCuiOverlayAnchor(in);
    expect(!p.bottomCenter, "caret_below", "should use top-left anchor");
    expect(p.x == 400 - 22, "caret_below_x",
           "card visual edge should align to caretX");
    expect(p.y == 300 + 20 + 6 - 16, "caret_below_y",
           "card top edge should sit 6px below caret bottom");
    expect(!p.clickThrough, "cand_interactive", "candidate bar must accept clicks");
    expect(p.inputX == 22 && p.inputY == 16 && p.inputW == 360 - 44 &&
               p.inputH == 110 - 16 - 28,
           "cand_input_region",
           "interactive input region should exclude transparent shadow margins");
}

void testBottomEdgeFlipsAboveCaret() {
    ior::CuiAnchorInput in;
    in.screenW = 1920;
    in.screenH = 1080;
    in.panelW = 360;
    in.panelH = 120;
    in.caretX = 500;
    in.caretY = 1020;
    in.caretH = 20;
    in.hasCaret = true;
    in.shadowPadTop = 16.0f;
    in.shadowPadBottom = 28.0f;

    const auto p = ior::computeCuiOverlayAnchor(in);
    expect(!p.bottomCenter, "flip_above", "should stay caret-anchored");
    expect(p.y == 1020 - 6 - 120 + 28, "flip_above_exact_bottom_pad",
           "flipped card bottom edge must sit exactly 6px above caretY using shadowPadBottom");
    expect(p.y >= 0 && p.y + 120 <= 1080, "flip_above_bounds",
           "must remain inside screen vertically");
}

void testRightAndLeftEdgeClamp() {
    ior::CuiAnchorInput in;
    in.screenW = 1280;
    in.screenH = 720;
    in.panelW = 400;
    in.panelH = 100;
    in.caretX = 1220;
    in.caretY = 200;
    in.caretH = 18;
    in.hasCaret = true;

    const auto right = ior::computeCuiOverlayAnchor(in);
    expect(right.x + 400 <= 1280, "right_clamp",
           "right edge must clamp inside screen");

    in.caretX = 4;
    const auto left = ior::computeCuiOverlayAnchor(in);
    expect(left.x >= 0, "left_clamp", "left edge must stay >= 0");
}

void testVoiceDockAndMissingCaretFallback() {
    ior::CuiAnchorInput in;
    in.hasCaret = true;
    in.caretX = 300;
    in.caretY = 300;
    in.voiceMode = true;
    in.voiceDockBottomCenter = true;
    const auto dock = ior::computeCuiOverlayAnchor(in);
    expect(dock.bottomCenter && dock.bottomMargin >= 32, "voice_bottom_dock",
           "voice mode with bottom_center must dock at bottom center");
    expect(dock.clickThrough, "voice_click_through",
           "voice overlay must enable click-through so it never blocks apps");

    in.voiceDockBottomCenter = false;
    const auto voiceCaret = ior::computeCuiOverlayAnchor(in);
    expect(!voiceCaret.bottomCenter, "voice_caret_dock",
           "voice mode with caret dock should follow caret");

    in.voiceMode = false;
    in.hasCaret = false;
    const auto noCaret = ior::computeCuiOverlayAnchor(in);
    expect(noCaret.bottomCenter, "missing_caret_fallback",
           "missing caret rect should avoid (0,0) and dock bottom-center");
}

void testHeadlessOverlayLifecycleIsSafe() {
    ::unsetenv("WAYLAND_DISPLAY");
    ::unsetenv("DISPLAY");
    ior::CuiOverlayState st;
    const bool ok = ior::initCuiOverlay(st, {});
    expect(!ok, "headless_init", "headless init should return false cleanly");
    expect(st.backend == ior::CuiBackendKind::None, "headless_backend",
           "backend should be None");
    expect(ior::cuiOverlayFd(st) == -1, "headless_fd", "fd must be -1");

    int32_t w = 0;
    int32_t h = 0;
    double scale = 0.0;
    ior::cuiOverlayDisplayMetrics(st, w, h, scale);
    expect(w >= 320 && h >= 240 && scale >= 1.0, "headless_metrics",
           "metrics must return safe defaults");

    expect(!ior::dispatchCuiOverlay(st), "headless_dispatch",
           "dispatch on headless overlay should return false");
    const uint8_t dummy[16] = {};
    expect(!ior::presentCuiOverlay(st, dummy, 2, 2, 2, 2, {}),
           "headless_present", "present should return false without backend");
    expect(!ior::presentCuiOverlayPanelV1(st, dummy, 2, 2, 2, 2, {}),
           "headless_panel_v1", "panel_v1 should return false without backend");
    expect(!ior::presentCuiOverlayPopup(st, nullptr, dummy, 2, 2, 2, 2, {}),
           "headless_popup_v2", "popup_v2 should return false without backend");
    expect(!ior::presentCuiOverlayX11(st, dummy, 2, 2, 2, 2, {}),
           "headless_x11", "x11 should return false without backend");
    expect(!ior::attachCuiOverlayWaylandShared(st, nullptr, {}),
           "null_shared_wl", "null shared display must return false safely");
    expect(!ior::initCuiOverlayWaylandAsync(st, nullptr, {}),
           "headless_async_wl", "async Wayland connect must return false headless");
    expect(ior::cuiOverlayWaylandFd(st) == -1, "headless_wl_fd",
           "standalone Wayland fd must be -1 headless");
    expect(!ior::dispatchCuiOverlayWayland(st), "headless_dispatch_wl",
           "standalone Wayland dispatch must return false headless");
    expect(!st.hasWayland && !st.hasOwnWayland && !st.hasSharedWayland &&
               !st.hasX11,
           "headless_flags", "all backend flags must remain false");
    ior::hideCuiOverlay(st);
    ior::destroyCuiOverlay(st);
}

void testSharedSurfaceGuardAndRoutingFlags() {
    const void* guard = ior::cuiSharedSurfaceUserDataGuard();
    expect(guard != nullptr, "guard_non_null",
           "shared wl_surface user_data guard must be non-null");
    const auto addr = reinterpret_cast<uintptr_t>(guard);
    expect((addr % 64u) == 0u, "guard_aligned",
           "guard must be 64-byte aligned for safe pointer loads");
    const auto* bytes = static_cast<const uint8_t*>(guard);
    bool allZero = true;
    for (size_t i = 0; i < 256u; ++i) {
        if (bytes[i] != 0u) {
            allZero = false;
            break;
        }
    }
    expect(allZero, "guard_all_zero",
           "all 256 guard bytes must be zero so classicui WlSurface::userData() reads nullptr");

    ior::CuiOverlayState st;
    expect(!ior::cuiOverlayHasPanelV1(st), "panel_v1_empty",
           "empty overlay must report no panel_v1");
    int dummyProxy = 0;
    st.hasSharedWayland = true;
    st.hasWayland = true;
    st.waylandShared.inputPanelV1 = reinterpret_cast<wl_proxy*>(&dummyProxy);
    expect(ior::cuiOverlayHasPanelV1(st), "panel_v1_shared_fallback",
           "shared display panel_v1 must be detected as fallback");
    ior::detachCuiOverlayOwnWayland(st);
    expect(st.hasSharedWayland && st.hasWayland && !st.hasOwnWayland,
           "detach_own_keeps_shared",
           "detaching isolated display must preserve shared Wayland state");
    st.waylandShared.inputPanelV1 = nullptr;
    st.hasSharedWayland = false;
    st.hasWayland = false;
}

void testImPopupProtocolSafety() {
    expect(ior::im_popup::extractRawInputMethodV2(nullptr, 0x80) == nullptr,
           "im_v2_null_wrapper", "null wrapper must return nullptr");
    uint8_t zeroBuf[256] = {};
    expect(ior::im_popup::extractRawInputMethodV2(zeroBuf, 0x80) == nullptr,
           "im_v2_null_raw", "zeroed raw slot must return nullptr");
    expect(ior::im_popup::getInputPanelSurface(nullptr, nullptr) == nullptr,
           "panel_v1_null", "null panel_v1 request must return nullptr");
    expect(ior::im_popup::getInputPopupSurface(nullptr, nullptr) == nullptr,
           "popup_v2_null", "null popup_v2 request must return nullptr");
    expect(std::strcmp(ior::im_popup::kPanelIface.name,
                       "zwp_input_panel_v1") == 0,
           "panel_v1_iface_name", "panel v1 interface name must match protocol");
    expect(std::strcmp(ior::im_popup::kPopupIface.name,
                       "zwp_input_popup_surface_v2") == 0,
           "popup_v2_iface_name", "popup v2 interface name must match protocol");
}

void testX11DpiScaleParity() {
    const char* rm144 = "Xcursor.size:\t24\nXft.dpi:\t144\n";
    expect(std::abs(ior::parseXftDpiScale(rm144, std::strlen(rm144)) - 1.5) < 1e-4,
           "xft_dpi_144", "144 DPI must yield exact 1.5x scale");
    const char* rm192 = "  xft.dpi : 192  \n";
    expect(std::abs(ior::parseXftDpiScale(rm192, std::strlen(rm192)) - 2.0) < 1e-4,
           "xft_dpi_192", "192 DPI must yield exact 2.0x scale");
    expect(ior::parseXftDpiScale("", 0) == 0.0, "xft_dpi_empty",
           "empty RESOURCE_MANAGER must return 0.0");

    // XWayland with `force_xwayland_scaling = true` (2880x1920, Xft.dpi = 144,
    // Wayland output 2880x1920 @ scale=2, WeChat ic->scaleFactor() == 1.0):
    // must render at exact 1.5x so physical size matches Wayland 1:1.
    ior::CuiOverlayState st;
    st.hasWayland = true;
    st.hasX11 = true;
    st.wayland.outputW = 2880;
    st.wayland.outputScale = 2;
    st.x11.screenW = 2880;
    st.x11.dpiScale = 1.5;
    expect(std::abs(ior::computeX11PixelScale(st, 1.0) - 1.5) < 1e-4,
           "xwayland_native_hidpi_15",
           "native HiDPI XWayland must match Wayland 1.5x physical size");

    // XWayland without `force_xwayland_scaling` (1920x1280 upscaled 1.5x by compositor):
    st.x11.screenW = 1920;
    expect(std::abs(ior::computeX11PixelScale(st, 1.0) - 1.0) < 1e-4,
           "xwayland_zoomed_10",
           "compositor-upscaled XWayland must stay 1.0x to avoid double scaling");

    // Pure X11 with 144 DPI:
    st.hasWayland = false;
    st.x11.screenW = 2880;
    expect(std::abs(ior::computeX11PixelScale(st, 1.0) - 1.5) < 1e-4,
           "pure_x11_15", "pure X11 must honor Xft.dpi 1.5x");
}

} // namespace

int main() {
    testCaretAnchorBelowAndShadowOffset();
    testBottomEdgeFlipsAboveCaret();
    testRightAndLeftEdgeClamp();
    testVoiceDockAndMissingCaretFallback();
    testHeadlessOverlayLifecycleIsSafe();
    testSharedSurfaceGuardAndRoutingFlags();
    testImPopupProtocolSafety();
    testX11DpiScaleParity();
    if (gFailures != 0) {
        std::cerr << "cui_overlay_test: " << gFailures << " failure(s)\n";
        return 1;
    }
    std::cout << "cui_overlay_test: all checks passed\n";
    return 0;
}
