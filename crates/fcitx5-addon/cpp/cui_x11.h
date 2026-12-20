// Pure-functional Linux X11/XCB 32-bit ARGB override-redirect transparent
// CUI overlay backend loaded dynamically via `dlopen("libxcb.so.1")` (0 `class`).
#ifndef FCITX5_IOR_CUI_X11_H_
#define FCITX5_IOR_CUI_X11_H_

#include "cui_wayland.h"

#include <cstddef>
#include <cstdint>
#include <vector>

namespace ior {

struct CuiX11Api;

struct CuiX11State {
    void* dlHandle = nullptr;
    CuiX11Api* api = nullptr;
    void* conn = nullptr;
    uint32_t root = 0;
    uint32_t window = 0;
    uint32_t colormap = 0;
    uint32_t gc = 0;
    uint32_t visualId = 0;
    uint8_t depth = 0;
    int32_t screenW = 1920;
    int32_t screenH = 1080;
    // Desktop DPI scale parsed from X11 root `RESOURCE_MANAGER` `Xft.dpi / 96`
    // (0.0 when unavailable).
    double dpiScale = 0.0;
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t logicalW = 0;
    uint32_t logicalH = 0;
    int32_t posX = 0;
    int32_t posY = 0;
    bool mapped = false;
    std::vector<uint8_t> lastFrame;
    CuiPointerCallbacks callbacks;
};

// Pure parser for `Xft.dpi` inside X11 `RESOURCE_MANAGER` (`dpi / 96.0`, or 0.0).
double parseXftDpiScale(const char* data, size_t len);

// Connects to `$DISPLAY` via `libxcb.so.1` and prepares an ARGB32 visual.
bool initCuiX11(CuiX11State& state, CuiPointerCallbacks callbacks);

// Returns the XCB connection socket fd (`-1` if inactive).
int cuiX11Fd(const CuiX11State& state);

// Polls all queued XCB pointer/expose/leave events non-blockingly.
// Returns false if the X11 connection entered an error state.
bool dispatchCuiX11(CuiX11State& state);

// Uploads a premultiplied BGRA8888 frame and shows/moves the borderless window.
bool presentCuiX11(CuiX11State& state, const uint8_t* pixels, uint32_t widthPx,
                   uint32_t heightPx, uint32_t logicalW, uint32_t logicalH,
                   const CuiPlacement& placement);

// Unmaps the overlay window immediately.
void hideCuiX11(CuiX11State& state);

// Destroys X11 resources, closes the XCB connection, and releases `libxcb`.
void destroyCuiX11(CuiX11State& state);

} // namespace ior

#endif // FCITX5_IOR_CUI_X11_H_
