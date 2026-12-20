// Native Linux Wayland CUI overlay backend (`wl_shm` + `zwlr_layer_shell_v1`).
// Pure `struct` + free functions (0 `class`).
#include "cui_wayland.h"
#include "cui_layer_shell.h"
#include "cui_wayland_shm.h"

#include <wayland-client.h>

#include <algorithm>
#include <cstring>
#include <linux/input-event-codes.h>

namespace ior {
namespace {

void onLayerConfigure(void* data, wl_proxy* ls, uint32_t serial, uint32_t,
                      uint32_t) {
    auto* st = static_cast<CuiWaylandState*>(data);
    layer_shell::ackConfigure(ls, serial);
    st->configured = true;
}
void onLayerClosed(void* data, wl_proxy*) {
    hideCuiWayland(*static_cast<CuiWaylandState*>(data));
}
const layer_shell::SurfaceListener kLayerListener = {onLayerConfigure,
                                                     onLayerClosed};

void onPointerEnter(void* data, wl_pointer*, uint32_t, wl_surface* surf,
                    wl_fixed_t sx, wl_fixed_t sy) {
    auto* st = static_cast<CuiWaylandState*>(data);
    if (surf != st->surface) {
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
    if (surf != st->surface && !st->pointerInside) {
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
    } else if (std::strcmp(iface, wl_seat_interface.name) == 0 &&
               st->seat == nullptr) {
        st->seat = static_cast<wl_seat*>(wl_registry_bind(
            reg, name, &wl_seat_interface, std::min(version, 5u)));
        wl_seat_add_listener(st->seat, &kSeatListener, st);
    } else if (std::strcmp(iface, wl_output_interface.name) == 0 &&
               st->output == nullptr) {
        st->output = static_cast<wl_output*>(wl_registry_bind(
            reg, name, &wl_output_interface, std::min(version, 3u)));
        wl_output_add_listener(st->output, &outputListener(), st);
    }
}
void onRegistryRemove(void*, wl_registry*, uint32_t) {}
const wl_registry_listener kRegistryListener = {onRegistryGlobal,
                                                onRegistryRemove};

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

bool placementEqual(const CuiPlacement& a, const CuiPlacement& b) {
    return a.bottomCenter == b.bottomCenter && a.x == b.x && a.y == b.y &&
           a.bottomMargin == b.bottomMargin && a.clickThrough == b.clickThrough &&
           a.inputX == b.inputX && a.inputY == b.inputY &&
           a.inputW == b.inputW && a.inputH == b.inputH;
}

bool ensureSurface(CuiWaylandState& st, uint32_t lw, uint32_t lh,
                   const CuiPlacement& p) {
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
    st.surface = wl_compositor_create_surface(st.compositor);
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
    wl_surface_commit(st.surface);
    wl_display_roundtrip(st.display);
    st.lastLogicalW = lw;
    st.lastLogicalH = lh;
    st.lastPlacement = p;
    return st.configured;
}

} // namespace

bool initCuiWayland(CuiWaylandState& state, CuiPointerCallbacks callbacks) {
    destroyCuiWayland(state);
    state.callbacks = std::move(callbacks);
    state.display = wl_display_connect(nullptr);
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
    return state.display != nullptr ? wl_display_get_fd(state.display) : -1;
}

bool dispatchCuiWayland(CuiWaylandState& state) {
    if (state.display == nullptr) {
        return false;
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
    return wl_display_get_error(state.display) == 0;
}

bool presentCuiWayland(CuiWaylandState& state, const uint8_t* pixels,
                       uint32_t widthPx, uint32_t heightPx, uint32_t logicalW,
                       uint32_t logicalH, const CuiPlacement& placement) {
    if (state.display == nullptr || pixels == nullptr || widthPx == 0 ||
        heightPx == 0 || logicalW == 0 || logicalH == 0) {
        return false;
    }
    if (wl_display_get_error(state.display) != 0) {
        return false;
    }
    // Enforce Wayland `wl_surface` buffer_scale divisibility invariant: never
    // attach a buffer whose pixel size is not an exact multiple of `bufScale`.
    int32_t bufScale = std::clamp(
        static_cast<int32_t>((widthPx + logicalW / 2) / logicalW), 1, 3);
    uint32_t surfaceW = logicalW;
    uint32_t surfaceH = logicalH;
    if (widthPx % static_cast<uint32_t>(bufScale) != 0 ||
        heightPx % static_cast<uint32_t>(bufScale) != 0) {
        bufScale = 1;
        surfaceW = widthPx;
        surfaceH = heightPx;
    } else {
        surfaceW = widthPx / static_cast<uint32_t>(bufScale);
        surfaceH = heightPx / static_cast<uint32_t>(bufScale);
    }

    if (!ensureSurface(state, surfaceW, surfaceH, placement)) {
        return false;
    }
    CuiShmSlot* slot = !state.slots[0].busy ? &state.slots[0]
                       : !state.slots[1].busy ? &state.slots[1]
                                              : &state.slots[0];
    if (!wayland_shm::ensureSlot(state.shm, *slot, widthPx, heightPx)) {
        return false;
    }
    std::memcpy(slot->data, pixels,
                static_cast<size_t>(widthPx) * heightPx * 4u);
    wl_surface_set_buffer_scale(state.surface, bufScale);
    wl_surface_attach(state.surface, slot->buffer, 0, 0);
    wl_surface_damage_buffer(state.surface, 0, 0, static_cast<int32_t>(widthPx),
                             static_cast<int32_t>(heightPx));
    slot->busy = true;
    wl_surface_commit(state.surface);
    wl_display_flush(state.display);
    state.visible = true;
    return true;
}

void hideCuiWayland(CuiWaylandState& state) {
    state.visible = false;
    state.configured = false;
    state.pointerInside = false;
    state.lastLogicalW = 0;
    state.lastLogicalH = 0;
    if (state.layerSurface != nullptr) {
        layer_shell::destroySurface(state.layerSurface);
        state.layerSurface = nullptr;
    }
    if (state.surface != nullptr) {
        wl_surface_destroy(state.surface);
        state.surface = nullptr;
    }
    if (state.display != nullptr) {
        wl_display_flush(state.display);
    }
}

void destroyCuiWayland(CuiWaylandState& st) {
    hideCuiWayland(st);
    wayland_shm::releaseSlot(st.slots[0]);
    wayland_shm::releaseSlot(st.slots[1]);
    if (st.pointer) { wl_pointer_destroy(st.pointer); st.pointer = nullptr; }
    if (st.seat) { wl_seat_destroy(st.seat); st.seat = nullptr; }
    if (st.output) { wl_output_destroy(st.output); st.output = nullptr; }
    if (st.layerShell) { layer_shell::destroyShell(st.layerShell); st.layerShell = nullptr; }
    if (st.shm) { wl_shm_destroy(st.shm); st.shm = nullptr; }
    if (st.compositor) { wl_compositor_destroy(st.compositor); st.compositor = nullptr; }
    if (st.registry) { wl_registry_destroy(st.registry); st.registry = nullptr; }
    if (st.display) { wl_display_disconnect(st.display); st.display = nullptr; }
}

} // namespace ior
