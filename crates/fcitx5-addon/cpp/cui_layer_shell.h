// Minimal self-contained `zwlr_layer_shell_v1` (v1..v4) wl_interface table and
// thin request wrappers so `cui_wayland.cpp` builds with only `wayland-client`.
#ifndef FCITX5_IOR_CUI_LAYER_SHELL_H_
#define FCITX5_IOR_CUI_LAYER_SHELL_H_

#include <wayland-client.h>

#include <cstdint>

namespace ior::layer_shell {

constexpr uint32_t kLayerOverlay = 3u;
constexpr uint32_t kAnchorTop = 1u;
constexpr uint32_t kAnchorBottom = 2u;
constexpr uint32_t kAnchorLeft = 4u;
constexpr uint32_t kKeyboardNone = 0u;

struct SurfaceListener {
    void (*configure)(void* data, wl_proxy* surf, uint32_t serial, uint32_t w,
                      uint32_t h);
    void (*closed)(void* data, wl_proxy* surf);
};

inline const wl_interface* kEmptyTypes[4] = {nullptr, nullptr, nullptr, nullptr};
inline const wl_message kSurfaceRequests[8] = {
    {"set_size", "uu", kEmptyTypes},
    {"set_anchor", "u", kEmptyTypes},
    {"set_exclusive_zone", "i", kEmptyTypes},
    {"set_margin", "iiii", kEmptyTypes},
    {"set_keyboard_interactivity", "u", kEmptyTypes},
    {"get_popup", "o", kEmptyTypes},
    {"ack_configure", "u", kEmptyTypes},
    {"destroy", "", nullptr},
};
inline const wl_message kSurfaceEvents[2] = {
    {"configure", "uuu", kEmptyTypes},
    {"closed", "", nullptr},
};
inline const wl_interface kSurfaceIface = {
    "zwlr_layer_surface_v1", 4, 8, kSurfaceRequests, 2, kSurfaceEvents};

inline const wl_interface* kGetSurfaceTypes[5] = {
    &kSurfaceIface, &wl_surface_interface, &wl_output_interface, nullptr,
    nullptr};
inline const wl_message kShellRequests[2] = {
    {"get_layer_surface", "no?ous", kGetSurfaceTypes},
    {"destroy", "3", nullptr},
};
inline const wl_interface kShellIface = {
    "zwlr_layer_shell_v1", 4, 2, kShellRequests, 0, nullptr};

inline wl_proxy* getLayerSurface(wl_proxy* shell, wl_surface* surf,
                                 uint32_t layer, const char* ns) {
    return wl_proxy_marshal_flags(shell, 0, &kSurfaceIface,
                                  wl_proxy_get_version(shell), 0, nullptr, surf,
                                  nullptr, layer, ns);
}
inline void destroyShell(wl_proxy* shell) {
    if (wl_proxy_get_version(shell) >= 3) {
        wl_proxy_marshal_flags(shell, 1, nullptr, wl_proxy_get_version(shell),
                               WL_MARSHAL_FLAG_DESTROY);
    } else {
        wl_proxy_destroy(shell);
    }
}
inline void setSize(wl_proxy* ls, uint32_t w, uint32_t h) {
    wl_proxy_marshal_flags(ls, 0, nullptr, wl_proxy_get_version(ls), 0, w, h);
}
inline void setAnchor(wl_proxy* ls, uint32_t anchor) {
    wl_proxy_marshal_flags(ls, 1, nullptr, wl_proxy_get_version(ls), 0, anchor);
}
inline void setExclusiveZone(wl_proxy* ls, int32_t zone) {
    wl_proxy_marshal_flags(ls, 2, nullptr, wl_proxy_get_version(ls), 0, zone);
}
inline void setMargin(wl_proxy* ls, int32_t top, int32_t right, int32_t bottom,
                      int32_t left) {
    wl_proxy_marshal_flags(ls, 3, nullptr, wl_proxy_get_version(ls), 0, top,
                           right, bottom, left);
}
inline void setKeyboardInteractivity(wl_proxy* ls, uint32_t mode) {
    wl_proxy_marshal_flags(ls, 4, nullptr, wl_proxy_get_version(ls), 0, mode);
}
inline void ackConfigure(wl_proxy* ls, uint32_t serial) {
    wl_proxy_marshal_flags(ls, 6, nullptr, wl_proxy_get_version(ls), 0, serial);
}
inline void destroySurface(wl_proxy* ls) {
    wl_proxy_marshal_flags(ls, 7, nullptr, wl_proxy_get_version(ls),
                           WL_MARSHAL_FLAG_DESTROY);
}

} // namespace ior::layer_shell

#endif // FCITX5_IOR_CUI_LAYER_SHELL_H_
