// Thin fcitx5 EventLoop + InputContext adapter driving `ior::CuiOverlayState`
// and on-demand 60fps Siri animation timers (pure `struct` + free functions,
// 0 `class`). Keeps `ioraddon.cpp` compact and under the 800-line ceiling.
#ifndef FCITX5_IOR_CUI_FCITX_GLUE_H_
#define FCITX5_IOR_CUI_FCITX_GLUE_H_

#include "cui_overlay.h"
#include "ior_engine.h"

#include <fcitx-utils/event.h>
#include <fcitx/inputcontext.h>

#include <cstdint>
#include <functional>
#include <memory>

namespace ior {

struct CuiFcitxHost {
    CuiOverlayState overlay;
    std::unique_ptr<fcitx::EventSourceIO> ioEvent;
    std::unique_ptr<fcitx::EventSourceTime> animEvent;
    fcitx::EventLoop* loop = nullptr;
    IorEngineC* engine = nullptr;
    fcitx::TrackableObjectReference<fcitx::InputContext> activeIc;
    std::function<void(fcitx::InputContext*, uint32_t)> onActions;
};

// Connects the native Wayland/X11 CUI surface and wires its fd into `loop`.
bool initCuiFcitxHost(
    CuiFcitxHost& host, IorEngineC* engine, fcitx::EventLoop* loop,
    std::function<void(fcitx::InputContext*, uint32_t)> onActions);

// True when CUI self-drawn rendering is active for `host` (config enabled AND
// a native Wayland or X11 transparent surface is available).
bool cuiFcitxActive(const CuiFcitxHost& host);

// Renders and presents the current Rust CUI panel for `ic`, suppressing
// fcitx5 classicui and arming/disarming the 60fps timer as needed.
bool presentCuiForIc(CuiFcitxHost& host, fcitx::InputContext& ic);

// Hides the transparent CUI surface immediately and disarms the 60fps timer.
void hideCuiFcitxHost(CuiFcitxHost& host);

// Tears down event sources and releases display resources.
void destroyCuiFcitxHost(CuiFcitxHost& host);

} // namespace ior

#endif // FCITX5_IOR_CUI_FCITX_GLUE_H_
