// Thin fcitx5 EventLoop + InputContext adapter for `ior::CuiOverlayState`.
// Pure `struct` + free functions (0 `class`).
#include "cui_fcitx_glue.h"

#include <fcitx/inputpanel.h>

#include <algorithm>
#include <cmath>

namespace ior {
namespace {

void disarmAnimTimer(CuiFcitxHost& host) {
    if (host.animEvent != nullptr) {
        host.animEvent->setEnabled(false);
    }
}

void syncAnimTimer(CuiFcitxHost& host);

bool renderAndPresent(CuiFcitxHost& host, fcitx::InputContext* ic) {
    if (!cuiFcitxActive(host)) {
        return false;
    }
    int32_t screenW = 1920;
    int32_t screenH = 1080;
    double scale = 1.0;
    cuiOverlayDisplayMetrics(host.overlay, screenW, screenH, scale);
    if (ic != nullptr && ic->scaleFactor() > 0.5) {
        scale = std::max(scale, ic->scaleFactor());
    }
    if (host.overlay.backend == CuiBackendKind::Wayland) {
        scale = std::max(1.0, std::round(scale));
    }

    const uint64_t nowMs = cuiNowMs();
    const bool sysDark = detectLinuxSystemDark(host.overlay, nowMs);
    uint32_t wPx = 0;
    uint32_t hPx = 0;
    uint32_t lw = 0;
    uint32_t lh = 0;
    const uint8_t* pixels = ior_cui_render(host.engine, scale, sysDark ? 1u : 0u,
                                           nowMs, &wPx, &hPx, &lw, &lh);
    if (pixels == nullptr || wPx == 0 || hPx == 0 || lw == 0 || lh == 0) {
        hideCuiFcitxHost(host);
        return true;
    }

    const float uScale = std::max(0.75f, ior_cui_user_scale(host.engine));
    CuiAnchorInput anchor;
    anchor.screenW = screenW;
    anchor.screenH = screenH;
    anchor.panelW = lw;
    anchor.panelH = lh;
    anchor.voiceMode = ior_cui_is_voice_mode(host.engine) != 0u;
    anchor.voiceDockBottomCenter =
        ior_cui_voice_dock_mode(host.engine) == IOR_VOICE_DOCK_BOTTOM_CENTER;
    anchor.shadowPadX = ior_cui_shadow_pad_x() * uScale;
    anchor.shadowPadTop = ior_cui_shadow_pad_top() * uScale;
    anchor.shadowPadBottom = ior_cui_shadow_pad_bottom() * uScale;

    if (ic != nullptr) {
        const auto& r = ic->cursorRect();
        if (!r.isEmpty() || r.left() != 0 || r.top() != 0) {
            anchor.hasCaret = true;
            anchor.caretX = r.left();
            anchor.caretY = r.top();
            anchor.caretW = r.width();
            anchor.caretH = r.height();
            // Fractional-scaled Wayland outputs report integer ceil(scale) via
            // `wl_output::scale`; widen logical clamp bounds if caret exceeds it.
            if (host.overlay.backend == CuiBackendKind::Wayland) {
                if (anchor.caretX > anchor.screenW - 32) {
                    anchor.screenW =
                        std::max(anchor.screenW, host.overlay.wayland.outputW);
                }
                if (anchor.caretY > anchor.screenH - 32) {
                    anchor.screenH =
                        std::max(anchor.screenH, host.overlay.wayland.outputH);
                }
            }
        }
    }

    const CuiPlacement placement = computeCuiOverlayAnchor(anchor);
    const bool ok =
        presentCuiOverlay(host.overlay, pixels, wPx, hPx, lw, lh, placement);
    if (ok) {
        syncAnimTimer(host);
    } else {
        disarmAnimTimer(host);
    }
    return ok;
}

void syncAnimTimer(CuiFcitxHost& host) {
    if (host.loop == nullptr || host.engine == nullptr ||
        !host.overlay.visible || ior_cui_needs_animation(host.engine) == 0u) {
        disarmAnimTimer(host);
        return;
    }
    const uint32_t fps = std::clamp(ior_cui_animation_fps(host.engine), 15u, 120u);
    const uint64_t intervalUsec = 1'000'000u / fps;
    if (host.animEvent == nullptr) {
        host.animEvent = host.loop->addTimeEvent(
            CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + intervalUsec,
            intervalUsec / 4,
            [&host](fcitx::EventSourceTime* source, uint64_t) {
                if (!host.overlay.visible || host.engine == nullptr ||
                    ior_cui_needs_animation(host.engine) == 0u) {
                    source->setEnabled(false);
                    return true;
                }
                renderAndPresent(host, host.activeIc.get());
                const uint32_t curFps =
                    std::clamp(ior_cui_animation_fps(host.engine), 15u, 120u);
                source->setNextInterval(1'000'000u / curFps);
                source->setEnabled(host.overlay.visible &&
                                   ior_cui_needs_animation(host.engine) != 0u);
                return true;
            });
    } else if (!host.animEvent->isEnabled()) {
        host.animEvent->setTime(fcitx::now(CLOCK_MONOTONIC) + intervalUsec);
        host.animEvent->setEnabled(true);
    }
}

} // namespace

bool initCuiFcitxHost(
    CuiFcitxHost& host, IorEngineC* engine, fcitx::EventLoop* loop,
    std::function<void(fcitx::InputContext*, uint32_t)> onActions) {
    destroyCuiFcitxHost(host);
    host.engine = engine;
    host.loop = loop;
    host.onActions = std::move(onActions);
    if (engine == nullptr) {
        return false;
    }

    CuiPointerCallbacks cbs;
    cbs.onMove = [&host](float x, float y) {
        if (host.engine != nullptr &&
            ior_cui_pointer_move(host.engine, x, y) != 0u) {
            renderAndPresent(host, host.activeIc.get());
        }
    };
    cbs.onLeave = [&host]() {
        if (host.engine != nullptr &&
            ior_cui_pointer_leave(host.engine) != 0u) {
            renderAndPresent(host, host.activeIc.get());
        }
    };
    cbs.onClick = [&host](float x, float y) {
        if (host.engine == nullptr) {
            return;
        }
        const uint32_t actions = ior_cui_pointer_click(host.engine, x, y);
        if (actions != 0u && host.onActions) {
            host.onActions(host.activeIc.get(), actions);
        }
    };

    if (!initCuiOverlay(host.overlay, std::move(cbs))) {
        return false;
    }
    const int fd = cuiOverlayFd(host.overlay);
    if (loop != nullptr && fd >= 0) {
        host.ioEvent = loop->addIOEvent(
            fd, fcitx::IOEventFlag::In,
            [&host](fcitx::EventSourceIO*, int, fcitx::IOEventFlags) {
                if (!dispatchCuiOverlay(host.overlay)) {
                    disarmAnimTimer(host);
                    host.ioEvent.reset();
                    destroyCuiOverlay(host.overlay);
                    return false;
                }
                return true;
            });
    }
    return true;
}

bool cuiFcitxActive(const CuiFcitxHost& host) {
    return host.engine != nullptr &&
           host.overlay.backend != CuiBackendKind::None &&
           ior_cui_is_enabled(host.engine) != 0u;
}

bool presentCuiForIc(CuiFcitxHost& host, fcitx::InputContext& ic) {
    if (!cuiFcitxActive(host)) {
        return false;
    }
    host.activeIc = ic.watch();
    if (!renderAndPresent(host, &ic)) {
        return false;
    }
    // Suppress fcitx5 classicui ONLY after CUI presentation succeeds so any
    // display failure seamlessly falls back to native classicui.
    if (!ic.inputPanel().empty()) {
        ic.inputPanel().reset();
        ic.updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
    }
    return true;
}

void hideCuiFcitxHost(CuiFcitxHost& host) {
    disarmAnimTimer(host);
    hideCuiOverlay(host.overlay);
    if (host.engine != nullptr) {
        ior_cui_hide(host.engine);
    }
    host.activeIc.unwatch();
}

void destroyCuiFcitxHost(CuiFcitxHost& host) {
    disarmAnimTimer(host);
    host.animEvent.reset();
    host.ioEvent.reset();
    destroyCuiOverlay(host.overlay);
    host.activeIc.unwatch();
    host.engine = nullptr;
    host.loop = nullptr;
}

} // namespace ior
