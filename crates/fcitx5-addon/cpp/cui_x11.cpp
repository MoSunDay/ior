// Dynamic `libxcb.so.1` 32-bit ARGB override-redirect transparent CUI overlay
// fallback for pure X11 sessions (pure `struct` + free functions, 0 `class`).
#include "cui_x11.h"
#include "cui_x11_wire.h"

#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>

namespace ior {

using namespace x11_wire;

namespace {

template <typename Fn>
bool loadSym(void* h, const char* name, Fn& out) {
    void* p = ::dlsym(h, name);
    if (p == nullptr) {
        return false;
    }
    std::memcpy(&out, &p, sizeof(Fn));
    return true;
}

} // namespace

struct CuiX11Api {
    void* (*connect)(const char*, int*);
    void (*disconnect)(void*);
    int (*connection_has_error)(void*);
    int (*get_file_descriptor)(void*);
    const void* (*get_setup)(void*);
    XcbScreenIter (*setup_roots_iterator)(const void*);
    XcbDepthIter (*screen_allowed_depths_iterator)(const XcbScreen*);
    void (*depth_next)(XcbDepthIter*);
    XcbVisualIter (*depth_visuals_iterator)(const XcbDepth*);
    void (*visualtype_next)(XcbVisualIter*);
    uint32_t (*generate_id)(void*);
    XcbVoidCookie (*create_colormap)(void*, uint8_t, uint32_t, uint32_t, uint32_t);
    XcbVoidCookie (*free_colormap)(void*, uint32_t);
    XcbVoidCookie (*create_window)(void*, uint8_t, uint32_t, uint32_t, int16_t,
                                   int16_t, uint16_t, uint16_t, uint16_t,
                                   uint16_t, uint32_t, uint32_t, const void*);
    XcbVoidCookie (*destroy_window)(void*, uint32_t);
    XcbVoidCookie (*configure_window)(void*, uint32_t, uint16_t, const void*);
    XcbVoidCookie (*map_window)(void*, uint32_t);
    XcbVoidCookie (*unmap_window)(void*, uint32_t);
    XcbVoidCookie (*create_gc)(void*, uint32_t, uint32_t, uint32_t, const void*);
    XcbVoidCookie (*free_gc)(void*, uint32_t);
    XcbVoidCookie (*put_image)(void*, uint8_t, uint32_t, uint32_t, uint16_t,
                               uint16_t, int16_t, int16_t, uint8_t, uint8_t,
                               uint32_t, const uint8_t*);
    int (*flush)(void*);
    XcbGenericEvent* (*poll_for_event)(void*);
    XcbVoidCookie (*intern_atom)(void*, uint8_t, uint16_t, const char*);
    XcbInternAtomReply* (*intern_atom_reply)(void*, XcbVoidCookie, void**);
    XcbVoidCookie (*change_property)(void*, uint8_t, uint32_t, uint32_t,
                                     uint32_t, uint8_t, uint32_t, const void*);
    XcbVoidCookie (*get_property)(void*, uint8_t, uint32_t, uint32_t, uint32_t,
                                  uint32_t, uint32_t);
    XcbGetPropertyReply* (*get_property_reply)(void*, XcbVoidCookie, void**);
    void* (*get_property_value)(const XcbGetPropertyReply*);
    int (*get_property_value_length)(const XcbGetPropertyReply*);
};

namespace {

bool loadX11Api(void* h, CuiX11Api& a) {
    return loadSym(h, "xcb_connect", a.connect) &&
           loadSym(h, "xcb_disconnect", a.disconnect) &&
           loadSym(h, "xcb_connection_has_error", a.connection_has_error) &&
           loadSym(h, "xcb_get_file_descriptor", a.get_file_descriptor) &&
           loadSym(h, "xcb_get_setup", a.get_setup) &&
           loadSym(h, "xcb_setup_roots_iterator", a.setup_roots_iterator) &&
           loadSym(h, "xcb_screen_allowed_depths_iterator",
                   a.screen_allowed_depths_iterator) &&
           loadSym(h, "xcb_depth_next", a.depth_next) &&
           loadSym(h, "xcb_depth_visuals_iterator", a.depth_visuals_iterator) &&
           loadSym(h, "xcb_visualtype_next", a.visualtype_next) &&
           loadSym(h, "xcb_generate_id", a.generate_id) &&
           loadSym(h, "xcb_create_colormap", a.create_colormap) &&
           loadSym(h, "xcb_free_colormap", a.free_colormap) &&
           loadSym(h, "xcb_create_window", a.create_window) &&
           loadSym(h, "xcb_destroy_window", a.destroy_window) &&
           loadSym(h, "xcb_configure_window", a.configure_window) &&
           loadSym(h, "xcb_map_window", a.map_window) &&
           loadSym(h, "xcb_unmap_window", a.unmap_window) &&
           loadSym(h, "xcb_create_gc", a.create_gc) &&
           loadSym(h, "xcb_free_gc", a.free_gc) &&
           loadSym(h, "xcb_put_image", a.put_image) &&
           loadSym(h, "xcb_flush", a.flush) &&
           loadSym(h, "xcb_poll_for_event", a.poll_for_event);
}

void loadOptionalAtomApi(void* h, CuiX11Api& a) {
    loadSym(h, "xcb_intern_atom", a.intern_atom);
    loadSym(h, "xcb_intern_atom_reply", a.intern_atom_reply);
    loadSym(h, "xcb_change_property", a.change_property);
    loadSym(h, "xcb_get_property", a.get_property);
    loadSym(h, "xcb_get_property_reply", a.get_property_reply);
    loadSym(h, "xcb_get_property_value", a.get_property_value);
    loadSym(h, "xcb_get_property_value_length", a.get_property_value_length);
}

double probeRootXftDpiScale(const CuiX11Api& a, void* conn, uint32_t root) {
    if (!a.get_property || !a.get_property_reply || !a.get_property_value ||
        !a.get_property_value_length) {
        return 0.0;
    }
    const auto cookie =
        a.get_property(conn, 0, root, kXcbAtomResourceManager, kXcbAtomString,
                       0, 16384u);
    XcbGetPropertyReply* rep = a.get_property_reply(conn, cookie, nullptr);
    if (rep == nullptr) {
        return 0.0;
    }
    double scale = 0.0;
    const int len = a.get_property_value_length(rep);
    if (len > 0) {
        const auto* val =
            static_cast<const char*>(a.get_property_value(rep));
        if (val != nullptr) {
            scale = parseXftDpiScale(val, static_cast<size_t>(len));
        }
    }
    std::free(rep);
    return scale;
}

uint32_t internAtom(const CuiX11Api& a, void* conn, const char* name) {
    if (!a.intern_atom || !a.intern_atom_reply || name == nullptr) {
        return 0;
    }
    const auto cookie = a.intern_atom(
        conn, 0, static_cast<uint16_t>(std::strlen(name)), name);
    XcbInternAtomReply* rep = a.intern_atom_reply(conn, cookie, nullptr);
    if (rep == nullptr) {
        return 0;
    }
    const uint32_t atom = rep->atom;
    std::free(rep);
    return atom;
}

void applyNoFocusHints(const CuiX11Api& a, void* conn, uint32_t window) {
    if (!a.change_property) {
        return;
    }
    // ICCCM WM_HINTS: InputHint (flag bit 0) = 0 -> never accept keyboard focus.
    const uint32_t wmHints[9] = {1u, 0u, 0u, 0u, 0u, 0u, 0u, 0u, 0u};
    a.change_property(conn, kXcbPropModeReplace, window, kXcbAtomWmHints,
                      kXcbAtomWmHints, 32, 9, wmHints);
    const uint32_t winType = internAtom(a, conn, "_NET_WM_WINDOW_TYPE");
    const uint32_t popupType =
        internAtom(a, conn, "_NET_WM_WINDOW_TYPE_POPUP_MENU");
    if (winType != 0 && popupType != 0) {
        a.change_property(conn, kXcbPropModeReplace, window, winType,
                          kXcbAtomAtom, 32, 1, &popupType);
    }
}

bool pickVisual32(const CuiX11Api& a, const XcbScreen* screen, uint32_t& visId,
                  uint8_t& depth) {
    for (auto d = a.screen_allowed_depths_iterator(screen); d.rem > 0;
         a.depth_next(&d)) {
        if (d.data->depth != 32) {
            continue;
        }
        for (auto v = a.depth_visuals_iterator(d.data); v.rem > 0;
             a.visualtype_next(&v)) {
            if (v.data->visual_class == kXcbVisualTrueColor) {
                visId = v.data->visual_id;
                depth = 32;
                return true;
            }
        }
    }
    visId = screen->root_visual;
    depth = screen->root_depth;
    return depth >= 24;
}

} // namespace

double parseXftDpiScale(const char* data, size_t len) {
    if (data == nullptr || len == 0) {
        return 0.0;
    }
    auto lowerAscii = [](char c) -> char {
        return (c >= 'A' && c <= 'Z') ? static_cast<char>(c + ('a' - 'A')) : c;
    };
    constexpr const char* kKey = "xft.dpi";
    constexpr size_t kKeyLen = 7;
    size_t i = 0;
    while (i < len) {
        size_t lineEnd = i;
        while (lineEnd < len && data[lineEnd] != '\n' && data[lineEnd] != '\0') {
            ++lineEnd;
        }
        size_t p = i;
        while (p < lineEnd && (data[p] == ' ' || data[p] == '\t')) {
            ++p;
        }
        if (lineEnd - p > kKeyLen) {
            bool match = true;
            for (size_t k = 0; k < kKeyLen; ++k) {
                if (lowerAscii(data[p + k]) != kKey[k]) {
                    match = false;
                    break;
                }
            }
            if (match) {
                size_t q = p + kKeyLen;
                while (q < lineEnd && (data[q] == ' ' || data[q] == '\t')) {
                    ++q;
                }
                if (q < lineEnd && data[q] == ':') {
                    ++q;
                    while (q < lineEnd && (data[q] == ' ' || data[q] == '\t')) {
                        ++q;
                    }
                    char numBuf[32] = {};
                    const size_t n =
                        std::min(sizeof(numBuf) - 1, lineEnd - q);
                    std::memcpy(numBuf, data + q, n);
                    char* endPtr = nullptr;
                    const double dpi = std::strtod(numBuf, &endPtr);
                    if (endPtr != numBuf && dpi >= 48.0 && dpi <= 576.0) {
                        return std::clamp(dpi / 96.0, 0.75, 3.0);
                    }
                }
            }
        }
        i = lineEnd + 1;
    }
    return 0.0;
}

bool initCuiX11(CuiX11State& st, CuiPointerCallbacks callbacks) {
    destroyCuiX11(st);
    st.callbacks = std::move(callbacks);
    const char* disp = std::getenv("DISPLAY");
    if (disp == nullptr || disp[0] == '\0') {
        return false;
    }
    st.dlHandle = ::dlopen("libxcb.so.1", RTLD_LAZY | RTLD_LOCAL);
    if (st.dlHandle == nullptr) {
        return false;
    }
    st.api = new CuiX11Api{};
    if (!loadX11Api(st.dlHandle, *st.api)) {
        destroyCuiX11(st);
        return false;
    }
    loadOptionalAtomApi(st.dlHandle, *st.api);
    int screenNum = 0;
    st.conn = st.api->connect(disp, &screenNum);
    if (st.conn == nullptr || st.api->connection_has_error(st.conn) != 0) {
        destroyCuiX11(st);
        return false;
    }
    const void* setup = st.api->get_setup(st.conn);
    XcbScreenIter iter = st.api->setup_roots_iterator(setup);
    if (iter.rem <= 0 || iter.data == nullptr) {
        destroyCuiX11(st);
        return false;
    }
    const XcbScreen* screen = iter.data;
    st.root = screen->root;
    st.screenW = screen->width_in_pixels;
    st.screenH = screen->height_in_pixels;
    st.dpiScale = probeRootXftDpiScale(*st.api, st.conn, st.root);
    if (!pickVisual32(*st.api, screen, st.visualId, st.depth)) {
        destroyCuiX11(st);
        return false;
    }
    st.colormap = st.api->generate_id(st.conn);
    st.api->create_colormap(st.conn, kXcbColormapAllocNone, st.colormap, st.root,
                            st.visualId);
    st.window = st.api->generate_id(st.conn);
    const uint32_t mask = kCwBackPixel | kCwBorderPixel | kCwOverrideRedirect |
                          kCwEventMask | kCwColormap;
    const uint32_t vals[5] = {
        0u, 0u, 1u,
        kEvButtonPress | kEvLeaveWindow | kEvPointerMotion | kEvExposure,
        st.colormap};
    st.api->create_window(st.conn, st.depth, st.window, st.root, 0, 0, 1, 1, 0,
                          kXcbWindowClassInputOutput, st.visualId, mask, vals);
    applyNoFocusHints(*st.api, st.conn, st.window);
    st.gc = st.api->generate_id(st.conn);
    st.api->create_gc(st.conn, st.gc, st.window, 0, nullptr);
    st.api->flush(st.conn);
    return true;
}

int cuiX11Fd(const CuiX11State& st) {
    return (st.conn != nullptr && st.api != nullptr)
               ? st.api->get_file_descriptor(st.conn)
               : -1;
}

namespace {

void uploadX11Strips(const CuiX11State& st, const uint8_t* pixels,
                     uint32_t widthPx, uint32_t heightPx) {
    const uint32_t stride = widthPx * 4u;
    const uint32_t rowsPerStrip = std::max(1u, 65536u / std::max(stride, 1u));
    for (uint32_t row = 0; row < heightPx; row += rowsPerStrip) {
        const uint32_t chunkH = std::min(rowsPerStrip, heightPx - row);
        st.api->put_image(st.conn, kXcbImageFormatZPixmap, st.window, st.gc,
                          static_cast<uint16_t>(widthPx),
                          static_cast<uint16_t>(chunkH), 0,
                          static_cast<int16_t>(row), 0, st.depth,
                          chunkH * stride,
                          pixels + static_cast<size_t>(row) * stride);
    }
    st.api->flush(st.conn);
}

void scaleX11Point(const CuiX11State& st, int16_t ex, int16_t ey, float& lx,
                   float& ly) {
    const float sx = (st.width > 0 && st.logicalW > 0)
                         ? static_cast<float>(st.logicalW) /
                               static_cast<float>(st.width)
                         : 1.0f;
    const float sy = (st.height > 0 && st.logicalH > 0)
                         ? static_cast<float>(st.logicalH) /
                               static_cast<float>(st.height)
                         : 1.0f;
    lx = static_cast<float>(ex) * sx;
    ly = static_cast<float>(ey) * sy;
}

} // namespace

bool dispatchCuiX11(CuiX11State& st) {
    if (st.conn == nullptr || st.api == nullptr) {
        return false;
    }
    if (st.api->connection_has_error(st.conn) != 0) {
        return false;
    }
    bool needExpose = false;
    while (XcbGenericEvent* ev = st.api->poll_for_event(st.conn)) {
        const uint8_t kind = ev->response_type & 0x7Fu;
        if (kind == kEvtMotionNotify && st.callbacks.onMove) {
            const auto* m = reinterpret_cast<const XcbMotionEvent*>(ev);
            float lx = 0.0f;
            float ly = 0.0f;
            scaleX11Point(st, m->event_x, m->event_y, lx, ly);
            st.callbacks.onMove(lx, ly);
        } else if (kind == kEvtButtonPress && st.callbacks.onClick) {
            const auto* m = reinterpret_cast<const XcbMotionEvent*>(ev);
            if (m->detail == 1) {
                float lx = 0.0f;
                float ly = 0.0f;
                scaleX11Point(st, m->event_x, m->event_y, lx, ly);
                st.callbacks.onClick(lx, ly);
            }
        } else if (kind == kEvtLeaveNotify && st.callbacks.onLeave) {
            st.callbacks.onLeave();
        } else if (kind == kEvtExpose) {
            needExpose = true;
        }
        std::free(ev);
    }
    if (needExpose && st.mapped && st.width > 0 && st.height > 0 &&
        st.lastFrame.size() == static_cast<size_t>(st.width) * st.height * 4u) {
        uploadX11Strips(st, st.lastFrame.data(), st.width, st.height);
    }
    return st.api->connection_has_error(st.conn) == 0;
}

bool presentCuiX11(CuiX11State& st, const uint8_t* pixels, uint32_t widthPx,
                   uint32_t heightPx, uint32_t logicalW, uint32_t logicalH,
                   const CuiPlacement& placement) {
    if (st.conn == nullptr || st.api == nullptr || pixels == nullptr ||
        widthPx == 0 || heightPx == 0) {
        return false;
    }
    const int32_t w = static_cast<int32_t>(widthPx);
    const int32_t h = static_cast<int32_t>(heightPx);
    const int32_t x = placement.bottomCenter
                          ? std::max(0, (st.screenW - w) / 2)
                          : std::clamp(placement.x, 0, std::max(0, st.screenW - w));
    const int32_t y =
        placement.bottomCenter
            ? std::max(0, st.screenH - h - std::max(0, placement.bottomMargin))
            : std::clamp(placement.y, 0, std::max(0, st.screenH - h));

    if (!st.mapped || st.width != widthPx || st.height != heightPx ||
        st.posX != x || st.posY != y) {
        const uint32_t cfg[5] = {static_cast<uint32_t>(x),
                                 static_cast<uint32_t>(y), widthPx, heightPx,
                                 kStackAbove};
        st.api->configure_window(
            st.conn, st.window,
            kCfgX | kCfgY | kCfgW | kCfgH | kCfgStackMode, cfg);
        st.width = widthPx;
        st.height = heightPx;
        st.posX = x;
        st.posY = y;
    }
    st.logicalW = logicalW > 0 ? logicalW : widthPx;
    st.logicalH = logicalH > 0 ? logicalH : heightPx;
    if (!st.mapped) {
        st.api->map_window(st.conn, st.window);
        st.mapped = true;
    }
    const size_t totalBytes = static_cast<size_t>(widthPx) * heightPx * 4u;
    st.lastFrame.assign(pixels, pixels + totalBytes);
    uploadX11Strips(st, pixels, widthPx, heightPx);
    return true;
}

void hideCuiX11(CuiX11State& st) {
    if (st.mapped && st.conn != nullptr && st.api != nullptr) {
        st.api->unmap_window(st.conn, st.window);
        st.api->flush(st.conn);
    }
    st.mapped = false;
}

void destroyCuiX11(CuiX11State& st) {
    hideCuiX11(st);
    if (st.conn != nullptr && st.api != nullptr) {
        if (st.gc != 0) { st.api->free_gc(st.conn, st.gc); }
        if (st.window != 0) { st.api->destroy_window(st.conn, st.window); }
        if (st.colormap != 0) { st.api->free_colormap(st.conn, st.colormap); }
        st.api->disconnect(st.conn);
    }
    st.conn = nullptr;
    st.gc = 0;
    st.window = 0;
    st.colormap = 0;
    delete st.api;
    st.api = nullptr;
    if (st.dlHandle != nullptr) {
        ::dlclose(st.dlHandle);
        st.dlHandle = nullptr;
    }
}

} // namespace ior
