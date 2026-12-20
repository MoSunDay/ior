// Pure-functional native Linux Wayland CUI overlay backend (0 `class`):
// 1. Primary caret-anchored path: `zwp_input_popup_surface_v2` on Fcitx5's own
//    shared `wl_display*` (compositor-native focus/caret tracking, 0 roundtrip,
//    0 focus disruption, strictly ordered with `zwp_input_method_v2.commit`).
// 2. Secondary dock/fallback path: 100% async non-blocking `zwlr_layer_shell_v1`
//    (0 `wl_display_roundtrip`, non-destructive `attach(NULL)` hide).
#ifndef FCITX5_IOR_CUI_WAYLAND_H_
#define FCITX5_IOR_CUI_WAYLAND_H_

#include <cstddef>
#include <cstdint>
#include <functional>
#include <vector>

struct wl_buffer;
struct wl_compositor;
struct wl_display;
struct wl_output;
struct wl_pointer;
struct wl_proxy;
struct wl_registry;
struct wl_seat;
struct wl_shm;
struct wl_surface;

namespace ior {

struct CuiPointerCallbacks {
    std::function<void(float, float)> onMove;
    std::function<void()> onLeave;
    std::function<void(float, float)> onClick;
};

struct CuiPlacement {
    // True -> bottom-center floating dock (Siri voice / OpenCoder / no caret).
    // False -> anchored at top-left logical coordinates `(x, y)`.
    bool bottomCenter = false;
    int32_t x = 0;
    int32_t y = 0;
    int32_t bottomMargin = 44;
    // True -> entire overlay surface is click-through (Siri voice overlays).
    bool clickThrough = false;
    // Interactive logical card rect inside the transparent shadow surface.
    int32_t inputX = 0;
    int32_t inputY = 0;
    int32_t inputW = 0;
    int32_t inputH = 0;
};

struct CuiShmSlot {
    wl_buffer* buffer = nullptr;
    uint8_t* data = nullptr;
    size_t capacity = 0;
    uint32_t width = 0;
    uint32_t height = 0;
    bool busy = false;
};

struct CuiPendingFrame {
    bool valid = false;
    std::vector<uint8_t> pixels;
    uint32_t widthPx = 0;
    uint32_t heightPx = 0;
    uint32_t logicalW = 0;
    uint32_t logicalH = 0;
    CuiPlacement placement;
};

struct CuiWaylandState {
    wl_display* display = nullptr;
    bool borrowedDisplay = false;
    wl_registry* registry = nullptr;
    wl_compositor* compositor = nullptr;
    wl_shm* shm = nullptr;
    wl_seat* seat = nullptr;
    wl_pointer* pointer = nullptr;
    wl_output* output = nullptr;
    wl_proxy* layerShell = nullptr;
    wl_proxy* inputPanelV1 = nullptr;

    // Native compositor-positioned IME overlay (`zwp_input_panel_v1`, Wayfire/Weston).
    wl_surface* panelV1Surface = nullptr;
    wl_proxy* panelV1Role = nullptr;
    bool panelV1Visible = false;

    // Native compositor-positioned IME popup (`zwp_input_popup_surface_v2`, Sway/Hyprland).
    wl_surface* popupSurface = nullptr;
    wl_proxy* popupRole = nullptr;
    wl_proxy* popupImProxy = nullptr;
    bool popupVisible = false;
    CuiPlacement lastPopupPlacement;

    // Async non-blocking `zwlr_layer_shell_v1` surface (bottom-center dock / fallback).
    wl_surface* surface = nullptr;
    wl_proxy* layerSurface = nullptr;
    bool configured = false;
    bool visible = false;
    uint32_t lastLogicalW = 0;
    uint32_t lastLogicalH = 0;
    CuiPlacement lastPlacement;
    CuiPendingFrame pendingLayer;

    int32_t outputW = 1920;
    int32_t outputH = 1080;
    int32_t outputScale = 1;

    bool pointerInside = false;
    float pointerX = 0.0f;
    float pointerY = 0.0f;

    CuiShmSlot slots[2];
    CuiPointerCallbacks callbacks;
};

// Attaches to Fcitx5's own shared `wl_display*` (non-blocking, non-owning).
// Used strictly for protocol surfaces that must share Fcitx5's connection
// (e.g. `zwp_input_popup_surface_v2`); never binds `wl_output` and tags every
// created `wl_surface*` so `libclassicui.so` pointer/touch callbacks ignore it.
bool attachCuiWaylandShared(CuiWaylandState& state, wl_display* sharedDisplay,
                            CuiPointerCallbacks callbacks);

// Connects standalone to `displayName` (or `WAYLAND_DISPLAY` when null/empty)
// asynchronously with ZERO `wl_display_roundtrip()` calls. Callers integrate
// `cuiWaylandFd(state)` into their event loop and pump `dispatchCuiWayland`.
bool initCuiWaylandAsync(CuiWaylandState& state, const char* displayName,
                         CuiPointerCallbacks callbacks);

// Connects standalone to `WAYLAND_DISPLAY` synchronously (used by tests / CLI).
bool initCuiWayland(CuiWaylandState& state, CuiPointerCallbacks callbacks);

// Returns the static zero-filled guard pointer attached to foreign `wl_surface`
// proxies created on Fcitx5's borrowed `wl_display*` (for unit verification).
const void* cuiSharedSurfaceUserDataGuard();

// Returns Wayland socket fd ONLY for standalone connections (`-1` when shared
// with Fcitx5's own event loop or inactive).
int cuiWaylandFd(const CuiWaylandState& state);

// Dispatches pending non-blocking Wayland events for standalone connections.
bool dispatchCuiWayland(CuiWaylandState& state);

// Presents one frame via compositor-tracked `zwp_input_panel_v1` overlay panel.
bool presentCuiWaylandPanelV1(CuiWaylandState& state, const uint8_t* pixels,
                              uint32_t widthPx, uint32_t heightPx,
                              uint32_t logicalW, uint32_t logicalH,
                              const CuiPlacement& placement);

// Presents one frame via compositor-tracked `zwp_input_popup_surface_v2`.
bool presentCuiWaylandPopup(CuiWaylandState& state, wl_proxy* imProxy,
                            const uint8_t* pixels, uint32_t widthPx,
                            uint32_t heightPx, uint32_t logicalW,
                            uint32_t logicalH, const CuiPlacement& placement);

// Presents one frame via 100% async non-blocking `zwlr_layer_shell_v1`.
bool presentCuiWayland(CuiWaylandState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement);

// Unmaps any active Wayland popup/layer surface cleanly without blocking.
void hideCuiWayland(CuiWaylandState& state);

// Releases all Wayland proxies & SHM slots (disconnects only if standalone).
void destroyCuiWayland(CuiWaylandState& state);

} // namespace ior

#endif // FCITX5_IOR_CUI_WAYLAND_H_
