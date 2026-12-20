// Unified Linux CUI transparent overlay coordinator supporting simultaneous
// native Wayland (`zwp_input_popup_surface_v2` caret popup + async
// `zwlr_layer_shell_v1` dock) and X11/XCB ARGB32 (for X11/XWayland apps).
// Pure `struct` + free functions (0 `class`).
#ifndef FCITX5_IOR_CUI_OVERLAY_H_
#define FCITX5_IOR_CUI_OVERLAY_H_

#include "cui_wayland.h"
#include "cui_x11.h"

#include <cstdint>

namespace ior {

enum struct CuiBackendKind : uint8_t {
    None = 0,
    Wayland = 1,
    X11 = 2,
};

struct CuiAnchorInput {
    int32_t screenW = 1920;
    int32_t screenH = 1080;
    uint32_t panelW = 320;
    uint32_t panelH = 96;
    int32_t caretX = 0;
    int32_t caretY = 0;
    int32_t caretW = 0;
    int32_t caretH = 0;
    bool hasCaret = false;
    bool voiceMode = false;
    bool voiceDockBottomCenter = true;
    float shadowPadX = 22.0f;
    float shadowPadTop = 16.0f;
    float shadowPadBottom = 28.0f;
};

struct CuiOverlayState {
    CuiBackendKind backend = CuiBackendKind::None;
    bool hasWayland = false;
    bool hasOwnWayland = false;
    bool hasSharedWayland = false;
    bool hasX11 = false;
    // Dedicated isolated Wayland display (owns `wl_output`, `zwlr_layer_shell_v1`,
    // and `zwp_input_panel_v1` so `libclassicui.so` never receives foreign events).
    CuiWaylandState wayland;
    // Borrowed Fcitx5 shared Wayland display (strictly for `zwp_input_popup_surface_v2`
    // and fallback when isolated display lacks a global; guards every `wl_surface`).
    CuiWaylandState waylandShared;
    CuiX11State x11;
    bool visible = false;
    bool cachedDark = true;
    uint64_t darkProbeAtMs = 0;
};

// Pure placement calculator shared by Wayland and X11 backends (unit tested).
CuiPlacement computeCuiOverlayAnchor(const CuiAnchorInput& in);

// Initializes standalone best-effort backend (Wayland -> X11 -> None).
bool initCuiOverlay(CuiOverlayState& state, CuiPointerCallbacks callbacks);

// Connects a dedicated isolated Wayland display asynchronously (0 roundtrip).
bool initCuiOverlayWaylandAsync(CuiOverlayState& state, const char* displayName,
                                CuiPointerCallbacks callbacks);

// Detaches only the dedicated isolated Wayland display (keeping shared intact).
void detachCuiOverlayOwnWayland(CuiOverlayState& state);

// Attaches the borrowed Wayland backend onto Fcitx5's own shared `wl_display*`.
bool attachCuiOverlayWaylandShared(CuiOverlayState& state,
                                   wl_display* sharedDisplay,
                                   CuiPointerCallbacks callbacks);

// Detaches all Wayland backends when Fcitx5 closes that Wayland connection.
void detachCuiOverlayWayland(CuiOverlayState& state);

// True when either isolated or shared Wayland display advertised `zwp_input_panel_v1`.
bool cuiOverlayHasPanelV1(const CuiOverlayState& state);

// Initializes the X11/XCB ARGB32 backend in parallel (for X11/XWayland apps).
bool initCuiOverlayX11(CuiOverlayState& state, CuiPointerCallbacks callbacks);

// Active standalone fds (`-1` when unavailable).
int cuiOverlayFd(const CuiOverlayState& state);
int cuiOverlayWaylandFd(const CuiOverlayState& state);
int cuiOverlayX11Fd(const CuiOverlayState& state);

// Returns logical display dimensions and scale factor for the active backend.
void cuiOverlayDisplayMetrics(const CuiOverlayState& state, int32_t& outW,
                              int32_t& outH, double& outScale);
void cuiOverlayX11Metrics(const CuiOverlayState& state, int32_t& outW,
                          int32_t& outH);

// Computes the exact physical pixel scale for X11/XWayland surfaces so that
// XWayland apps (e.g. WeChat) match native Wayland physical size identically.
double computeX11PixelScale(const CuiOverlayState& state, double icScaleFactor);

// Dispatches pending display/pointer events non-blockingly.
bool dispatchCuiOverlay(CuiOverlayState& state);
bool dispatchCuiOverlayWayland(CuiOverlayState& state);
bool dispatchCuiOverlayX11(CuiOverlayState& state);

// Presents via Wayland compositor-tracked `zwp_input_panel_v1` overlay panel.
bool presentCuiOverlayPanelV1(CuiOverlayState& state, const uint8_t* pixels,
                              uint32_t widthPx, uint32_t heightPx,
                              uint32_t logicalW, uint32_t logicalH,
                              const CuiPlacement& placement);

// Presents via Wayland compositor-tracked `zwp_input_popup_surface_v2`.
bool presentCuiOverlayPopup(CuiOverlayState& state, wl_proxy* imProxy,
                            const uint8_t* pixels, uint32_t widthPx,
                            uint32_t heightPx, uint32_t logicalW,
                            uint32_t logicalH, const CuiPlacement& placement);

// Presents via X11/XWayland ARGB32 override-redirect window at X11 caret.
bool presentCuiOverlayX11(CuiOverlayState& state, const uint8_t* pixels,
                          uint32_t widthPx, uint32_t heightPx,
                          uint32_t logicalW, uint32_t logicalH,
                          const CuiPlacement& placement);

// Presents via async Wayland layer-shell (or X11 fallback).
bool presentCuiOverlay(CuiOverlayState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement);

// Hides any active Wayland/X11 overlay surface immediately.
void hideCuiOverlay(CuiOverlayState& state);

// Releases all display resources.
void destroyCuiOverlay(CuiOverlayState& state);

// Monotonic millisecond clock suitable for `ior_cui_render(..., now_ms)`.
uint64_t cuiNowMs();

// Cached desktop dark-theme detector (zero subprocesses on hot paths).
bool detectLinuxSystemDark(CuiOverlayState& state, uint64_t nowMs);

} // namespace ior

#endif // FCITX5_IOR_CUI_OVERLAY_H_
