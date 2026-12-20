// Native Linux Wayland CUI overlay backend:
// - `zwp_input_popup_surface_v2` on Fcitx5's shared `wl_display*` (follows
//   focused caret natively in every Wayland app, zero roundtrip, zero focus loss)
// - 100% async non-blocking `zwlr_layer_shell_v1` (voice dock / fallback)
// Pure `struct` + free functions (0 `class`).
#include "cui_wayland.h"
#include "cui_im_popup.h"
#include "cui_layer_shell.h"
#include "cui_wayland_shm.h"

#include <wayland-client.h>

#include <algorithm>
#include <cstring>
#include <linux/input-event-codes.h>

namespace ior {
namespace {

// Fcitx5 5.1.x `libclassicui.so` (`WaylandPointer::enter` & `WaylandTouch::down`)
// receives compositor events for every `wl_surface` on Fcitx5's shared
// `wl_display*` and dereferences `static_cast<WlSurface*>(
// wl_proxy_get_user_data(surface))->userData()` without null-checking the
// `WlSurface*` pointer. Tagging foreign surfaces created on the borrowed
// display with a static zeroed block ensures `userData()` safely reads
// `nullptr` across all Fcitx5 5.1.x layouts so classicui ignores our surface
// cleanly instead of crashing with SIGSEGV at `0x0 + 0x28`.
alignas(64) constexpr uint8_t kForeignWlSurfaceUserDataGuard[256] = {};

wl_surface* createOverlaySurface(CuiWaylandState& st) {
    if (st.compositor == nullptr) {
        return nullptr;
    }
    wl_surface* surf = wl_compositor_create_surface(st.compositor);
    if (surf != nullptr && st.borrowedDisplay) {
        wl_proxy_set_user_data(
            reinterpret_cast<wl_proxy*>(surf),
            const_cast<uint8_t*>(kForeignWlSurfaceUserDataGuard));
    }
    return surf;
}

bool isOurSurface(const CuiWaylandState& st, wl_surface* surf) {
    return surf != nullptr &&
           (surf == st.panelV1Surface || surf == st.popupSurface ||
            surf == st.surface);
}

void computeSurfaceScale(uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                         uint32_t logicalH, int32_t& outScale,
                         uint32_t& outW, uint32_t& outH) {
    int32_t bufScale = std::clamp(
        static_cast<int32_t>((widthPx + logicalW / 2) / std::max(1u, logicalW)),
        1, 3);
    if (widthPx % static_cast<uint32_t>(bufScale) != 0 ||
        heightPx % static_cast<uint32_t>(bufScale) != 0) {
        bufScale = 1;
        outW = widthPx;
        outH = heightPx;
    } else {
        outW = widthPx / static_cast<uint32_t>(bufScale);
        outH = heightPx / static_cast<uint32_t>(bufScale);
    }
    outScale = bufScale;
    (void)logicalH;
}

void applyInputRegion(wl_compositor* comp, wl_surface* surf,
                      const CuiPlacement& p) {
    if (comp == nullptr || surf == nullptr) {
        return;
    }
    wl_region* region = wl_compositor_create_region(comp);
    if (region == nullptr) {
        return;
    }
    if (!p.clickThrough && p.inputW > 0 && p.inputH > 0) {
        wl_region_add(region, p.inputX, p.inputY, p.inputW, p.inputH);
    }
    wl_surface_set_input_region(surf, region);
    wl_region_destroy(region);
}

bool commitPixelsToSurface(CuiWaylandState& st, wl_surface* surf,
                           const uint8_t* pixels, uint32_t widthPx,
                           uint32_t heightPx, int32_t bufScale) {
    CuiShmSlot* slot = !st.slots[0].busy ? &st.slots[0]
                       : !st.slots[1].busy ? &st.slots[1]
                                           : &st.slots[0];
    if (!wayland_shm::ensureSlot(st.shm, *slot, widthPx, heightPx)) {
        return false;
    }
    std::memcpy(slot->data, pixels,
                static_cast<size_t>(widthPx) * heightPx * 4u);
    wl_surface_set_buffer_scale(surf, bufScale);
    wl_surface_attach(surf, slot->buffer, 0, 0);
    wl_surface_damage_buffer(surf, 0, 0, static_cast<int32_t>(widthPx),
                             static_cast<int32_t>(heightPx));
    slot->busy = true;
    wl_surface_commit(surf);
    wl_display_flush(st.display);
    return true;
}

void unmapSurface(wl_display* dpy, wl_surface* surf) {
    if (dpy == nullptr || surf == nullptr) {
        return;
    }
    wl_surface_attach(surf, nullptr, 0, 0);
    wl_surface_commit(surf);
    wl_display_flush(dpy);
}

void destroyPanelV1Objects(CuiWaylandState& st) {
    st.panelV1Visible = false;
    // Destroy `wl_surface` first so compositors (e.g. Wayfire `input-method-v1`)
    // trigger their `surface.events.destroy` cleanup hook cleanly before we drop
    // the client-side `zwp_input_panel_surface_v1` proxy.
    if (st.panelV1Surface != nullptr) {
        wl_surface_destroy(st.panelV1Surface);
        st.panelV1Surface = nullptr;
    }
    if (st.panelV1Role != nullptr) {
        im_popup::destroyProxyLocal(st.panelV1Role);
        st.panelV1Role = nullptr;
    }
}

void destroyPopupObjects(CuiWaylandState& st) {
    st.popupVisible = false;
    st.popupImProxy = nullptr;
    if (st.popupRole != nullptr) {
        im_popup::destroyPopupSurface(st.popupRole);
        st.popupRole = nullptr;
    }
    if (st.popupSurface != nullptr) {
        wl_surface_destroy(st.popupSurface);
        st.popupSurface = nullptr;
    }
}

void destroyLayerObjects(CuiWaylandState& st) {
    st.visible = false;
    st.configured = false;
    st.pendingLayer.valid = false;
    st.lastLogicalW = 0;
    st.lastLogicalH = 0;
    if (st.layerSurface != nullptr) {
        layer_shell::destroySurface(st.layerSurface);
        st.layerSurface = nullptr;
    }
    if (st.surface != nullptr) {
        wl_surface_destroy(st.surface);
        st.surface = nullptr;
    }
}

void onPopupTextRect(void*, wl_proxy*, int32_t, int32_t, int32_t, int32_t) {}
const im_popup::PopupListener kPopupListener = {onPopupTextRect};

void onLayerConfigure(void* data, wl_proxy* ls, uint32_t serial, uint32_t,
                      uint32_t) {
    auto* st = static_cast<CuiWaylandState*>(data);
    layer_shell::ackConfigure(ls, serial);
    st->configured = true;
    if (st->pendingLayer.valid && st->surface != nullptr &&
        !st->pendingLayer.pixels.empty()) {
        int32_t bufScale = 1;
        uint32_t sw = 0, sh = 0;
        computeSurfaceScale(st->pendingLayer.widthPx, st->pendingLayer.heightPx,
                            st->pendingLayer.logicalW, st->pendingLayer.logicalH,
                            bufScale, sw, sh);
        applyInputRegion(st->compositor, st->surface,
                         st->pendingLayer.placement);
        if (commitPixelsToSurface(*st, st->surface,
                                  st->pendingLayer.pixels.data(),
                                  st->pendingLayer.widthPx,
                                  st->pendingLayer.heightPx, bufScale)) {
            st->visible = true;
        }
        st->pendingLayer.valid = false;
        st->pendingLayer.pixels.clear();
    }
}
void onLayerClosed(void* data, wl_proxy*) {
    destroyLayerObjects(*static_cast<CuiWaylandState*>(data));
}
const layer_shell::SurfaceListener kLayerListener = {onLayerConfigure,
                                                     onLayerClosed};

void onPointerEnter(void* data, wl_pointer*, uint32_t, wl_surface* surf,
                    wl_fixed_t sx, wl_fixed_t sy) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if (!isOurSurface(*st, surf)) {
        return;
    }
    st->pointerInside = true;
    st->pointerX = static_cast<float>(wl_fixed_to_double(sx));
    st->pointerY = static_cast<float>(wl_fixed_to_double(sy));
    if (st->callbacks.onMove) {
        st->callbacks.onMove(st->pointerX, st->pointerY);
    }
}
void onPointerLeave(void* data, wl_pointer*, uint32_t, wl_surface* surf) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if (!isOurSurface(*st, surf) && !st->pointerInside) {
        return;
    }
    st->pointerInside = false;
    if (st->callbacks.onLeave) {
        st->callbacks.onLeave();
    }
}
void onPointerMotion(void* data, wl_pointer*, uint32_t, wl_fixed_t sx,
                     wl_fixed_t sy) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if (!st->pointerInside) {
        return;
    }
    st->pointerX = static_cast<float>(wl_fixed_to_double(sx));
    st->pointerY = static_cast<float>(wl_fixed_to_double(sy));
    if (st->callbacks.onMove) {
        st->callbacks.onMove(st->pointerX, st->pointerY);
    }
}
void onPointerButton(void* data, wl_pointer*, uint32_t, uint32_t,
                     uint32_t button, uint32_t btnState) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if (!st->pointerInside || button != BTN_LEFT ||
        btnState != WL_POINTER_BUTTON_STATE_PRESSED) {
        return;
    }
    if (st->callbacks.onClick) {
        st->callbacks.onClick(st->pointerX, st->pointerY);
    }
}
void onPointerAxis(void*, wl_pointer*, uint32_t, uint32_t, wl_fixed_t) {}
void onPointerFrame(void*, wl_pointer*) {}
void onPointerAxisSource(void*, wl_pointer*, uint32_t) {}
void onPointerAxisStop(void*, wl_pointer*, uint32_t, uint32_t) {}
void onPointerAxisDiscrete(void*, wl_pointer*, uint32_t, int32_t) {}
const wl_pointer_listener& pointerListener() {
    static const wl_pointer_listener kL = [] {
        wl_pointer_listener l{};
        l.enter = onPointerEnter; l.leave = onPointerLeave;
        l.motion = onPointerMotion; l.button = onPointerButton;
        l.axis = onPointerAxis; l.frame = onPointerFrame;
        l.axis_source = onPointerAxisSource; l.axis_stop = onPointerAxisStop;
        l.axis_discrete = onPointerAxisDiscrete;
        return l;
    }();
    return kL;
}

void onSeatCapabilities(void* data, wl_seat* seat, uint32_t caps) {
    auto* st = static_cast<CuiWaylandState*>(data);
    const bool hasPtr = (caps & WL_SEAT_CAPABILITY_POINTER) != 0;
    if (hasPtr && st->pointer == nullptr) {
        st->pointer = wl_seat_get_pointer(seat);
        wl_pointer_add_listener(st->pointer, &pointerListener(), st);
    } else if (!hasPtr && st->pointer != nullptr) {
        wl_pointer_destroy(st->pointer);
        st->pointer = nullptr;
    }
}
void onSeatName(void*, wl_seat*, const char*) {}
const wl_seat_listener kSeatListener = {onSeatCapabilities, onSeatName};

void onOutputGeometry(void*, wl_output*, int32_t, int32_t, int32_t, int32_t,
                      int32_t, const char*, const char*, int32_t) {}
void onOutputMode(void* data, wl_output*, uint32_t flags, int32_t w, int32_t h,
                  int32_t) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if ((flags & WL_OUTPUT_MODE_CURRENT) != 0 && w > 0 && h > 0) {
        st->outputW = w;
        st->outputH = h;
    }
}
void onOutputDone(void*, wl_output*) {}
void onOutputScale(void* data, wl_output*, int32_t factor) {
    if (factor >= 1 && factor <= 4) {
        static_cast<CuiWaylandState*>(data)->outputScale = factor;
    }
}
const wl_output_listener& outputListener() {
    static const wl_output_listener kL = [] {
        wl_output_listener l{};
        l.geometry = onOutputGeometry; l.mode = onOutputMode;
        l.done = onOutputDone; l.scale = onOutputScale;
        return l;
    }();
    return kL;
}

void onRegistryGlobal(void* data, wl_registry* reg, uint32_t name,
                      const char* iface, uint32_t version) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if (std::strcmp(iface, wl_compositor_interface.name) == 0 &&
        st->compositor == nullptr) {
        st->compositor = static_cast<wl_compositor*>(wl_registry_bind(
            reg, name, &wl_compositor_interface, std::min(version, 4u)));
    } else if (std::strcmp(iface, wl_shm_interface.name) == 0 &&
               st->shm == nullptr) {
        st->shm = static_cast<wl_shm*>(
            wl_registry_bind(reg, name, &wl_shm_interface, 1u));
    } else if (std::strcmp(iface, layer_shell::kShellIface.name) == 0 &&
               st->layerShell == nullptr) {
        st->layerShell = static_cast<wl_proxy*>(wl_registry_bind(
            reg, name, &layer_shell::kShellIface, std::min(version, 4u)));
    } else if (std::strcmp(iface, im_popup::kPanelIface.name) == 0 &&
               st->inputPanelV1 == nullptr) {
        st->inputPanelV1 = static_cast<wl_proxy*>(wl_registry_bind(
            reg, name, &im_popup::kPanelIface, 1u));
    } else if (std::strcmp(iface, wl_seat_interface.name) == 0 &&
               st->seat == nullptr) {
        st->seat = static_cast<wl_seat*>(wl_registry_bind(
            reg, name, &wl_seat_interface, std::min(version, 5u)));
        wl_seat_add_listener(st->seat, &kSeatListener, st);
    } else if (!st->borrowedDisplay &&
               std::strcmp(iface, wl_output_interface.name) == 0 &&
               st->output == nullptr) {
        // Never bind `wl_output` on Fcitx5's borrowed `wl_display*`: classicui's
        // `WlSurface::enter/leave` casts `wl_proxy_get_user_data(wl_output)` to
        // `fcitx::wayland::WlOutput*` for every `wl_output` bound on that display.
        st->output = static_cast<wl_output*>(wl_registry_bind(
            reg, name, &wl_output_interface, std::min(version, 3u)));
        wl_output_add_listener(st->output, &outputListener(), st);
    }
}
void onRegistryRemove(void*, wl_registry*, uint32_t) {}
const wl_registry_listener kRegistryListener = {onRegistryGlobal,
                                                onRegistryRemove};

bool placementEqual(const CuiPlacement& a, const CuiPlacement& b) {
    return a.bottomCenter == b.bottomCenter && a.x == b.x && a.y == b.y &&
           a.bottomMargin == b.bottomMargin && a.clickThrough == b.clickThrough &&
           a.inputX == b.inputX && a.inputY == b.inputY &&
           a.inputW == b.inputW && a.inputH == b.inputH;
}

void applyLayerPlacement(CuiWaylandState& st, uint32_t lw, uint32_t lh,
                         const CuiPlacement& p) {
    layer_shell::setSize(st.layerSurface, lw, lh);
    if (p.bottomCenter) {
        layer_shell::setAnchor(st.layerSurface, layer_shell::kAnchorBottom);
        layer_shell::setMargin(st.layerSurface, 0, 0, std::max(0, p.bottomMargin), 0);
    } else {
        layer_shell::setAnchor(st.layerSurface,
                               layer_shell::kAnchorTop | layer_shell::kAnchorLeft);
        layer_shell::setMargin(st.layerSurface, std::max(0, p.y), 0, 0,
                               std::max(0, p.x));
    }
    applyInputRegion(st.compositor, st.surface, p);
}

bool ensureLayerSurfaceAsync(CuiWaylandState& st, uint32_t lw, uint32_t lh,
                             const CuiPlacement& p) {
    if (st.layerShell == nullptr || st.compositor == nullptr) {
        return false;
    }
    if (st.surface != nullptr && st.layerSurface != nullptr) {
        if (lw != st.lastLogicalW || lh != st.lastLogicalH ||
            !placementEqual(p, st.lastPlacement)) {
            applyLayerPlacement(st, lw, lh, p);
            st.lastLogicalW = lw;
            st.lastLogicalH = lh;
            st.lastPlacement = p;
        }
        return true;
    }
    st.surface = createOverlaySurface(st);
    if (st.surface == nullptr) {
        return false;
    }
    st.layerSurface = layer_shell::getLayerSurface(
        st.layerShell, st.surface, layer_shell::kLayerOverlay, "ior-cui");
    if (st.layerSurface == nullptr) {
        wl_surface_destroy(st.surface);
        st.surface = nullptr;
        return false;
    }
    wl_proxy_add_listener(
        st.layerSurface,
        reinterpret_cast<void (**)(void)>(
            const_cast<layer_shell::SurfaceListener*>(&kLayerListener)),
        &st);
    layer_shell::setExclusiveZone(st.layerSurface, -1);
    layer_shell::setKeyboardInteractivity(st.layerSurface,
                                          layer_shell::kKeyboardNone);
    applyLayerPlacement(st, lw, lh, p);
    st.configured = false;
    // Initial empty commit triggers async compositor `configure` (ZERO roundtrip).
    wl_surface_commit(st.surface);
    wl_display_flush(st.display);
    st.lastLogicalW = lw;
    st.lastLogicalH = lh;
    st.lastPlacement = p;
    return true;
}

} // namespace

const void* cuiSharedSurfaceUserDataGuard() {
    return kForeignWlSurfaceUserDataGuard;
}

bool attachCuiWaylandShared(CuiWaylandState& state, wl_display* sharedDisplay,
                            CuiPointerCallbacks callbacks) {
    destroyCuiWayland(state);
    if (sharedDisplay == nullptr) {
        return false;
    }
    state.display = sharedDisplay;
    state.borrowedDisplay = true;
    state.callbacks = std::move(callbacks);
    state.registry = wl_display_get_registry(sharedDisplay);
    if (state.registry == nullptr) {
        destroyCuiWayland(state);
        return false;
    }
    wl_registry_add_listener(state.registry, &kRegistryListener, &state);
    wl_display_flush(sharedDisplay);
    return true;
}

bool initCuiWaylandAsync(CuiWaylandState& state, const char* displayName,
                         CuiPointerCallbacks callbacks) {
    destroyCuiWayland(state);
    state.callbacks = std::move(callbacks);
    if (displayName != nullptr && displayName[0] != '\0') {
        state.display = wl_display_connect(displayName);
    }
    if (state.display == nullptr) {
        state.display = wl_display_connect(nullptr);
    }
    state.borrowedDisplay = false;
    if (state.display == nullptr) {
        return false;
    }
    state.registry = wl_display_get_registry(state.display);
    if (state.registry == nullptr) {
        destroyCuiWayland(state);
        return false;
    }
    wl_registry_add_listener(state.registry, &kRegistryListener, &state);
    wl_display_flush(state.display);
    return true;
}

bool initCuiWayland(CuiWaylandState& state, CuiPointerCallbacks callbacks) {
    destroyCuiWayland(state);
    state.callbacks = std::move(callbacks);
    state.display = wl_display_connect(nullptr);
    state.borrowedDisplay = false;
    if (state.display == nullptr) {
        return false;
    }
    state.registry = wl_display_get_registry(state.display);
    if (state.registry == nullptr) {
        destroyCuiWayland(state);
        return false;
    }
    wl_registry_add_listener(state.registry, &kRegistryListener, &state);
    wl_display_roundtrip(state.display);
    wl_display_roundtrip(state.display);
    if (state.compositor == nullptr || state.shm == nullptr ||
        state.layerShell == nullptr) {
        destroyCuiWayland(state);
        return false;
    }
    return true;
}

int cuiWaylandFd(const CuiWaylandState& state) {
    if (state.display == nullptr || state.borrowedDisplay) {
        return -1;
    }
    return wl_display_get_fd(state.display);
}

bool dispatchCuiWayland(CuiWaylandState& state) {
    if (state.display == nullptr || state.borrowedDisplay) {
        return state.display != nullptr;
    }
    if (wl_display_get_error(state.display) != 0) {
        return false;
    }
    while (wl_display_prepare_read(state.display) != 0) {
        if (wl_display_dispatch_pending(state.display) < 0) {
            return false;
        }
    }
    wl_display_flush(state.display);
    if (wl_display_read_events(state.display) < 0) {
        return false;
    }
    if (wl_display_dispatch_pending(state.display) < 0) {
        return false;
    }
    wl_display_flush(state.display);
    return wl_display_get_error(state.display) == 0;
}

bool presentCuiWaylandPanelV1(CuiWaylandState& state, const uint8_t* pixels,
                              uint32_t widthPx, uint32_t heightPx,
                              uint32_t logicalW, uint32_t logicalH,
                              const CuiPlacement& placement) {
    if (state.display == nullptr || state.compositor == nullptr ||
        state.shm == nullptr || state.inputPanelV1 == nullptr ||
        pixels == nullptr || widthPx == 0 || heightPx == 0 || logicalW == 0 ||
        logicalH == 0) {
        return false;
    }
    if (wl_display_get_error(state.display) != 0) {
        return false;
    }
    if (state.surface != nullptr || state.layerSurface != nullptr) {
        destroyLayerObjects(state);
    }
    if (state.popupSurface != nullptr || state.popupRole != nullptr) {
        destroyPopupObjects(state);
    }
    if (state.panelV1Surface == nullptr || state.panelV1Role == nullptr) {
        destroyPanelV1Objects(state);
        state.panelV1Surface = createOverlaySurface(state);
        if (state.panelV1Surface == nullptr) {
            return false;
        }
        state.panelV1Role = im_popup::getInputPanelSurface(
            state.inputPanelV1, state.panelV1Surface);
        if (state.panelV1Role == nullptr) {
            wl_surface_destroy(state.panelV1Surface);
            state.panelV1Surface = nullptr;
            return false;
        }
        im_popup::setOverlayPanel(state.panelV1Role);
    }
    int32_t bufScale = 1;
    uint32_t sw = 0, sh = 0;
    computeSurfaceScale(widthPx, heightPx, logicalW, logicalH, bufScale, sw, sh);
    applyInputRegion(state.compositor, state.panelV1Surface, placement);
    if (!commitPixelsToSurface(state, state.panelV1Surface, pixels, widthPx,
                               heightPx, bufScale)) {
        return false;
    }
    state.panelV1Visible = true;
    return true;
}

bool presentCuiWaylandPopup(CuiWaylandState& state, wl_proxy* imProxy,
                            const uint8_t* pixels, uint32_t widthPx,
                            uint32_t heightPx, uint32_t logicalW,
                            uint32_t logicalH, const CuiPlacement& placement) {
    if (state.display == nullptr || state.compositor == nullptr ||
        state.shm == nullptr || imProxy == nullptr || pixels == nullptr ||
        widthPx == 0 || heightPx == 0 || logicalW == 0 || logicalH == 0) {
        return false;
    }
    if (wl_display_get_error(state.display) != 0) {
        return false;
    }
    if (state.panelV1Visible && state.panelV1Surface != nullptr) {
        state.panelV1Visible = false;
        unmapSurface(state.display, state.panelV1Surface);
    }
    // Destroy layer-shell dock cleanly if switching back to caret popup (wlroots 0.20).
    if (state.surface != nullptr || state.layerSurface != nullptr) {
        destroyLayerObjects(state);
        wl_display_flush(state.display);
    }
    if (state.popupSurface == nullptr || state.popupRole == nullptr ||
        state.popupImProxy != imProxy) {
        destroyPopupObjects(state);
        state.popupSurface = createOverlaySurface(state);
        if (state.popupSurface == nullptr) {
            return false;
        }
        state.popupRole =
            im_popup::getInputPopupSurface(imProxy, state.popupSurface);
        if (state.popupRole == nullptr) {
            wl_surface_destroy(state.popupSurface);
            state.popupSurface = nullptr;
            return false;
        }
        wl_proxy_add_listener(
            state.popupRole,
            reinterpret_cast<void (**)(void)>(
                const_cast<im_popup::PopupListener*>(&kPopupListener)),
            &state);
        state.popupImProxy = imProxy;
    }
    int32_t bufScale = 1;
    uint32_t sw = 0, sh = 0;
    computeSurfaceScale(widthPx, heightPx, logicalW, logicalH, bufScale, sw, sh);
    applyInputRegion(state.compositor, state.popupSurface, placement);
    state.lastPopupPlacement = placement;
    if (!commitPixelsToSurface(state, state.popupSurface, pixels, widthPx,
                               heightPx, bufScale)) {
        return false;
    }
    state.popupVisible = true;
    return true;
}

bool presentCuiWayland(CuiWaylandState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement) {
    if (state.display == nullptr || state.compositor == nullptr ||
        state.shm == nullptr || state.layerShell == nullptr ||
        pixels == nullptr || widthPx == 0 || heightPx == 0 || logicalW == 0 ||
        logicalH == 0) {
        return false;
    }
    if (wl_display_get_error(state.display) != 0) {
        return false;
    }
    if (state.panelV1Visible && state.panelV1Surface != nullptr) {
        state.panelV1Visible = false;
        unmapSurface(state.display, state.panelV1Surface);
    }
    if (state.popupSurface != nullptr || state.popupRole != nullptr) {
        destroyPopupObjects(state);
        wl_display_flush(state.display);
    }
    int32_t bufScale = 1;
    uint32_t surfaceW = 0, surfaceH = 0;
    computeSurfaceScale(widthPx, heightPx, logicalW, logicalH, bufScale,
                        surfaceW, surfaceH);
    if (!ensureLayerSurfaceAsync(state, surfaceW, surfaceH, placement)) {
        return false;
    }
    if (!state.configured) {
        // Stash frame until `onLayerConfigure` fires asynchronously (0 roundtrip!).
        const size_t nbytes = static_cast<size_t>(widthPx) * heightPx * 4u;
        state.pendingLayer.pixels.assign(pixels, pixels + nbytes);
        state.pendingLayer.widthPx = widthPx;
        state.pendingLayer.heightPx = heightPx;
        state.pendingLayer.logicalW = logicalW;
        state.pendingLayer.logicalH = logicalH;
        state.pendingLayer.placement = placement;
        state.pendingLayer.valid = true;
        state.visible = true;
        return true;
    }
    state.pendingLayer.valid = false;
    if (!commitPixelsToSurface(state, state.surface, pixels, widthPx, heightPx,
                               bufScale)) {
        return false;
    }
    state.visible = true;
    return true;
}

void hideCuiWayland(CuiWaylandState& state) {
    state.pointerInside = false;
    state.pendingLayer.valid = false;
    if (state.panelV1Visible && state.panelV1Surface != nullptr) {
        state.panelV1Visible = false;
        unmapSurface(state.display, state.panelV1Surface);
    }
    // On wlroots 0.20 `popup_surface_surface_role_commit` does NOT call
    // `wlr_surface_unmap` on null buffer while `im->active == true`, so destroy
    // `v2` popup objects cleanly (0 roundtrip, recreated atomically on show).
    if (state.popupSurface != nullptr || state.popupRole != nullptr) {
        destroyPopupObjects(state);
        if (state.display != nullptr) {
            wl_display_flush(state.display);
        }
    }
    if (state.surface != nullptr || state.layerSurface != nullptr) {
        destroyLayerObjects(state);
        if (state.display != nullptr) {
            wl_display_flush(state.display);
        }
    }
}

void destroyCuiWayland(CuiWaylandState& st) {
    destroyPanelV1Objects(st);
    destroyPopupObjects(st);
    destroyLayerObjects(st);
    st.pointerInside = false;
    wayland_shm::releaseSlot(st.slots[0]);
    wayland_shm::releaseSlot(st.slots[1]);
    if (st.pointer) { wl_pointer_destroy(st.pointer); st.pointer = nullptr; }
    if (st.seat) { wl_seat_destroy(st.seat); st.seat = nullptr; }
    if (st.output) { wl_output_destroy(st.output); st.output = nullptr; }
    if (st.inputPanelV1) { im_popup::destroyProxyLocal(st.inputPanelV1); st.inputPanelV1 = nullptr; }
    if (st.layerShell) { layer_shell::destroyShell(st.layerShell); st.layerShell = nullptr; }
    if (st.shm) { wl_shm_destroy(st.shm); st.shm = nullptr; }
    if (st.compositor) { wl_compositor_destroy(st.compositor); st.compositor = nullptr; }
    if (st.registry) { wl_registry_destroy(st.registry); st.registry = nullptr; }
    if (st.display != nullptr) {
        if (st.borrowedDisplay) {
            wl_display_flush(st.display);
        } else {
            wl_display_disconnect(st.display);
        }
        st.display = nullptr;
    }
    st.borrowedDisplay = false;
}

} // namespace ior
