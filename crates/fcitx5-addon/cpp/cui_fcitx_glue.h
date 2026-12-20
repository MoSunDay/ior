// Thin fcitx5 EventLoop + InputContext adapter driving `ior::CuiOverlayState`
// (shared Fcitx5 `wl_display*` + `zwp_input_popup_surface_v2` caret popup +
// parallel X11/XWayland caret window + async `zwlr_layer_shell_v1` voice dock).
// Pure `struct` + free functions (0 `class`).
#ifndef FCITX5_IOR_CUI_FCITX_GLUE_H_
#define FCITX5_IOR_CUI_FCITX_GLUE_H_

#include "cui_overlay.h"
#include "ior_engine.h"

#include <fcitx-utils/event.h>
#include <fcitx-utils/handlertable.h>
#include <fcitx/focusgroup.h>
#include <fcitx/inputcontext.h>
#include <fcitx/instance.h>

#include <cstdint>
#include <functional>
#include <memory>
#include <string>

struct wl_display;

namespace ior {

using CuiWlCreatedFn =
    std::function<void(const std::string&, wl_display*, fcitx::FocusGroup*)>;
using CuiWlClosedFn = std::function<void(const std::string&, wl_display*)>;

struct CuiFcitxHost {
    CuiOverlayState overlay;
    std::unique_ptr<fcitx::EventSourceIO> wlIoEvent;
    std::unique_ptr<fcitx::EventSourceIO> x11IoEvent;
    std::unique_ptr<fcitx::EventSourceTime> animEvent;
    std::unique_ptr<fcitx::HandlerTableEntry<CuiWlCreatedFn>> wlCreatedEntry;
    std::unique_ptr<fcitx::HandlerTableEntry<CuiWlClosedFn>> wlClosedEntry;
    std::unique_ptr<fcitx::HandlerTableEntry<fcitx::EventHandler>> cursorEntry;
    wl_display* sharedWlDisplay = nullptr;
    fcitx::Instance* instance = nullptr;
    fcitx::EventLoop* loop = nullptr;
    IorEngineC* engine = nullptr;
    fcitx::TrackableObjectReference<fcitx::InputContext> activeIc;
    std::function<void(fcitx::InputContext*, uint32_t)> onActions;
};

// Connects shared Fcitx5 Wayland + parallel X11 CUI backends into `loop`.
bool initCuiFcitxHost(
    CuiFcitxHost& host, fcitx::Instance* instance, IorEngineC* engine,
    fcitx::EventLoop* loop,
    std::function<void(fcitx::InputContext*, uint32_t)> onActions);

// True when CUI self-drawn rendering is active for `host` (config enabled AND
// a native Wayland or X11 transparent surface is available).
bool cuiFcitxActive(const CuiFcitxHost& host);

// Renders and presents the current Rust CUI panel for `ic`, following focus
// natively via `zwp_input_popup_surface_v2` (Wayland) or X11 caret window.
bool presentCuiForIc(CuiFcitxHost& host, fcitx::InputContext& ic);

// Hides any active transparent CUI surface immediately and disarms 60fps timer.
void hideCuiFcitxHost(CuiFcitxHost& host);

// Tears down event sources and releases display resources.
void destroyCuiFcitxHost(CuiFcitxHost& host);

} // namespace ior

#endif // FCITX5_IOR_CUI_FCITX_GLUE_H_
