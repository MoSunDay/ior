// Unified Linux CUI transparent overlay coordinator: auto-selects native
// Wayland (`zwlr_layer_shell_v1`) -> X11/XCB ARGB32 -> headless noop, computes
// screen-clamped caret/Siri-dock placement, and caches desktop dark preference.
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
    CuiWaylandState wayland;
    CuiX11State x11;
    bool visible = false;
    bool cachedDark = true;
    uint64_t darkProbeAtMs = 0;
};

// Pure placement calculator shared by Wayland and X11 backends (unit tested).
CuiPlacement computeCuiOverlayAnchor(const CuiAnchorInput& in);

// Initializes the best available display backend (Wayland -> X11 -> None).
bool initCuiOverlay(CuiOverlayState& state, CuiPointerCallbacks callbacks);

// Returns the active backend socket fd (`-1` when headless / unavailable).
int cuiOverlayFd(const CuiOverlayState& state);

// Returns logical display dimensions and scale factor for the active backend.
void cuiOverlayDisplayMetrics(const CuiOverlayState& state, int32_t& outW,
                              int32_t& outH, double& outScale);

// Dispatches pending display/pointer events non-blockingly. Returns false if
// the active display connection failed (caller should detach IO watcher).
bool dispatchCuiOverlay(CuiOverlayState& state);

// Presents one rendered premultiplied BGRA8888 frame.
bool presentCuiOverlay(CuiOverlayState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement);

// Hides any active overlay surface immediately.
void hideCuiOverlay(CuiOverlayState& state);

// Releases all display resources.
void destroyCuiOverlay(CuiOverlayState& state);

// Monotonic millisecond clock suitable for `ior_cui_render(..., now_ms)`.
uint64_t cuiNowMs();

// Cached desktop dark-theme detector (zero subprocesses on hot paths).
bool detectLinuxSystemDark(CuiOverlayState& state, uint64_t nowMs);

} // namespace ior

#endif // FCITX5_IOR_CUI_OVERLAY_H_
