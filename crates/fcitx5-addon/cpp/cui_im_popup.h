// Self-contained Wayland IME overlay protocol tables (`zwp_input_panel_v1` +
// `zwp_input_popup_surface_v2`) & safe runtime-verified proxy extractor.
// Pure structs + free functions, 0 `class`, requires only `wayland-client`.
#ifndef FCITX5_IOR_CUI_IM_POPUP_H_
#define FCITX5_IOR_CUI_IM_POPUP_H_

#include <wayland-client.h>

#include <cstddef>
#include <cstdint>
#include <cstring>

namespace ior::im_popup {

struct PopupListener {
    void (*text_input_rectangle)(void* data, wl_proxy* popup, int32_t x,
                                 int32_t y, int32_t width, int32_t height);
};

inline const wl_interface* kEmptyTypes[4] = {nullptr, nullptr, nullptr, nullptr};

// --- Protocol 1: `zwp_input_panel_v1` / `zwp_input_panel_surface_v1` ---
// Used by Wayfire `input-method-v1`, Weston, and KWin v1 (`frontendName == "wayland"`).
inline const wl_interface* kPanelSetToplevelTypes[2] = {&wl_output_interface,
                                                        nullptr};
inline const wl_message kPanelSurfaceRequests[2] = {
    {"set_toplevel", "ou", kPanelSetToplevelTypes},
    {"set_overlay_panel", "", nullptr},
};
inline const wl_interface kPanelSurfaceIface = {
    "zwp_input_panel_surface_v1", 1, 2, kPanelSurfaceRequests, 0, nullptr};

inline const wl_interface* kGetPanelSurfaceTypes[2] = {&kPanelSurfaceIface,
                                                       &wl_surface_interface};
inline const wl_message kPanelRequests[1] = {
    {"get_input_panel_surface", "no", kGetPanelSurfaceTypes},
};
inline const wl_interface kPanelIface = {
    "zwp_input_panel_v1", 1, 1, kPanelRequests, 0, nullptr};

// `zwp_input_panel_v1::get_input_panel_surface` (opcode 0).
inline wl_proxy* getInputPanelSurface(wl_proxy* panelV1, wl_surface* surf) {
    if (panelV1 == nullptr || surf == nullptr) {
        return nullptr;
    }
    return wl_proxy_marshal_flags(panelV1, 0, &kPanelSurfaceIface,
                                  wl_proxy_get_version(panelV1), 0, nullptr,
                                  surf);
}

// `zwp_input_panel_surface_v1::set_overlay_panel` (opcode 1): pins the surface
// near the focused text input cursor without ever stealing keyboard focus.
inline void setOverlayPanel(wl_proxy* panelSurf) {
    if (panelSurf != nullptr) {
        wl_proxy_marshal_flags(panelSurf, 1, nullptr,
                               wl_proxy_get_version(panelSurf), 0);
    }
}

// Client-side proxy destruction (`zwp_input_panel_v1` / `surface_v1` have no
// wire destructor; server cleans up when the backing `wl_surface` is destroyed).
inline void destroyProxyLocal(wl_proxy* proxy) {
    if (proxy != nullptr) {
        wl_proxy_destroy(proxy);
    }
}

// --- Protocol 2: `zwp_input_popup_surface_v2` ---
// Used by Sway, Hyprland, River, Niri, wlroots v2 (`frontendName == "wayland_v2"`).
inline const wl_message kPopupRequests[1] = {
    {"destroy", "", nullptr},
};
inline const wl_message kPopupEvents[1] = {
    {"text_input_rectangle", "iiii", kEmptyTypes},
};
inline const wl_interface kPopupIface = {
    "zwp_input_popup_surface_v2", 1, 1, kPopupRequests, 1, kPopupEvents};

// Extracts and validates the raw `zwp_input_method_v2` `wl_proxy*` stored at
// `dataOffset` inside Fcitx5's `ZwpInputMethodV2` wrapper. Verifies BOTH
// `wl_proxy_get_user_data(raw) == wrapperPtr` AND `wl_proxy_get_class(raw)`
// == `"zwp_input_method_v2"` so any ABI change degrades safely to `nullptr`.
inline wl_proxy* extractRawInputMethodV2(const void* wrapperPtr,
                                         size_t dataOffset) {
    if (wrapperPtr == nullptr) {
        return nullptr;
    }
    const auto* base = static_cast<const uint8_t*>(wrapperPtr);
    wl_proxy* raw = nullptr;
    std::memcpy(&raw, base + dataOffset, sizeof(raw));
    if (raw == nullptr) {
        return nullptr;
    }
    if (wl_proxy_get_user_data(raw) != wrapperPtr) {
        return nullptr;
    }
    const char* cls = wl_proxy_get_class(raw);
    if (cls == nullptr || std::strcmp(cls, "zwp_input_method_v2") != 0) {
        return nullptr;
    }
    return raw;
}

// `zwp_input_method_v2::get_input_popup_surface` (opcode 4).
inline wl_proxy* getInputPopupSurface(wl_proxy* imProxy, wl_surface* surf) {
    if (imProxy == nullptr || surf == nullptr) {
        return nullptr;
    }
    return wl_proxy_marshal_flags(imProxy, 4, &kPopupIface,
                                  wl_proxy_get_version(imProxy), 0, nullptr,
                                  surf);
}

// `zwp_input_popup_surface_v2::destroy` (opcode 0, destructor).
inline void destroyPopupSurface(wl_proxy* popup) {
    if (popup != nullptr) {
        wl_proxy_marshal_flags(popup, 0, nullptr, wl_proxy_get_version(popup),
                               WL_MARSHAL_FLAG_DESTROY);
    }
}

} // namespace ior::im_popup

#endif // FCITX5_IOR_CUI_IM_POPUP_H_
