// Pure-functional native Linux Wayland CUI overlay backend
// (`wl_shm` ARGB8888 + `zwlr_layer_shell_v1` OVERLAY surface, 0 `class`).
//
// Renders pre-rasterized premultiplied BGRA8888/ARGB8888 buffers directly from
// Rust `ior_cui_render` with zero dependency on fcitx5 classicui, GTK, or Qt.
#ifndef FCITX5_IOR_CUI_WAYLAND_H_
#define FCITX5_IOR_CUI_WAYLAND_H_

#include <cstddef>
#include <cstdint>
#include <functional>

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

struct CuiWaylandState {
    wl_display* display = nullptr;
    wl_registry* registry = nullptr;
    wl_compositor* compositor = nullptr;
    wl_shm* shm = nullptr;
    wl_seat* seat = nullptr;
    wl_pointer* pointer = nullptr;
    wl_output* output = nullptr;
    wl_proxy* layerShell = nullptr;

    wl_surface* surface = nullptr;
    wl_proxy* layerSurface = nullptr;
    bool configured = false;
    bool visible = false;

    uint32_t lastLogicalW = 0;
    uint32_t lastLogicalH = 0;
    CuiPlacement lastPlacement;

    int32_t outputW = 1920;
    int32_t outputH = 1080;
    int32_t outputScale = 1;

    bool pointerInside = false;
    float pointerX = 0.0f;
    float pointerY = 0.0f;

    CuiShmSlot slots[2];
    CuiPointerCallbacks callbacks;
};

// Connects to the active Wayland display (`WAYLAND_DISPLAY`) and binds
// `wl_compositor`, `wl_shm`, and `zwlr_layer_shell_v1`. Returns true if ready.
bool initCuiWayland(CuiWaylandState& state, CuiPointerCallbacks callbacks);

// Returns the Wayland socket fd for event-loop integration (`-1` if inactive).
int cuiWaylandFd(const CuiWaylandState& state);

// Dispatches pending non-blocking Wayland events. Returns false if the display
// connection entered an error/disconnected state (caller should detach IO fd).
bool dispatchCuiWayland(CuiWaylandState& state);

// Presents one premultiplied ARGB8888 frame (`4 * widthPx * heightPx` bytes).
bool presentCuiWayland(CuiWaylandState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement);

// Destroys the active layer surface immediately so no stale popup remains.
void hideCuiWayland(CuiWaylandState& state);

// Releases all Wayland proxies, SHM mappings, and the display connection.
void destroyCuiWayland(CuiWaylandState& state);

} // namespace ior

#endif // FCITX5_IOR_CUI_WAYLAND_H_
