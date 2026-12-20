// Thin fcitx5 EventLoop + InputContext adapter for `ior::CuiOverlayState`.
// Pure `struct` + free functions (0 `class`).
#include "cui_fcitx_glue.h"
#include "cui_im_popup.h"

#include <fcitx-utils/signals.h>
#include <fcitx/addoninstance.h>
#include <fcitx/addonmanager.h>
#include <fcitx/event.h>
#include <fcitx/inputpanel.h>

#include <algorithm>
#include <cmath>
#include <ctime>

namespace fcitx::wayland {
struct ZwpInputMethodV2;
} // namespace fcitx::wayland

namespace ior {
namespace {

using WaylandCreatedSig =
    std::unique_ptr<fcitx::HandlerTableEntry<CuiWlCreatedFn>>(CuiWlCreatedFn);
using WaylandClosedSig =
    std::unique_ptr<fcitx::HandlerTableEntry<CuiWlClosedFn>>(CuiWlClosedFn);
using GetInputMethodV2Sig =
    fcitx::wayland::ZwpInputMethodV2*(fcitx::InputContext*);

void disarmAnimTimer(CuiFcitxHost& host) {
    if (host.animEvent != nullptr) {
        host.animEvent->setEnabled(false);
    }
}

void attachOwnWaylandIo(CuiFcitxHost& host) {
    const int wfd = cuiOverlayWaylandFd(host.overlay);
    if (host.loop == nullptr || wfd < 0) {
        return;
    }
    host.wlIoEvent = host.loop->addIOEvent(
        wfd, fcitx::IOEventFlag::In,
        [&host](fcitx::EventSourceIO*, int, fcitx::IOEventFlags flags) {
            if (flags.test(fcitx::IOEventFlag::Err) ||
                flags.test(fcitx::IOEventFlag::Hup) ||
                !dispatchCuiOverlayWayland(host.overlay)) {
                detachCuiOverlayOwnWayland(host.overlay);
                host.wlIoEvent.reset();
                if (!host.overlay.visible) {
                    disarmAnimTimer(host);
                }
                return false;
            }
            return true;
        });
}

void syncAnimTimer(CuiFcitxHost& host);
bool renderAndPresent(CuiFcitxHost& host, fcitx::InputContext* ic);

CuiPointerCallbacks makePointerCallbacks(CuiFcitxHost& host) {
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
    return cbs;
}

wl_proxy* lookupWaylandImV2Proxy(const CuiFcitxHost& host,
                                 fcitx::InputContext* ic) {
    if (host.instance == nullptr || ic == nullptr ||
        ic->frontendName() != "wayland_v2") {
        return nullptr;
    }
    auto* waylandim = host.instance->addonManager().addon("waylandim", false);
    if (waylandim == nullptr) {
        return nullptr;
    }
    auto* imv2 = waylandim->callWithSignature<GetInputMethodV2Sig>(
        "WaylandIMModule::getInputMethodV2", ic);
    constexpr size_t kDataOffset =
        7u * sizeof(fcitx::Signal<void()>) + 2u * sizeof(void*);
    return im_popup::extractRawInputMethodV2(imv2, kDataOffset);
}

bool isX11InputContext(const fcitx::InputContext* ic) {
    if (ic == nullptr) {
        return false;
    }
    if (const auto* fg = ic->focusGroup(); fg != nullptr) {
        if (fg->display().rfind("x11:", 0) == 0) {
            return true;
        }
    }
    return ic->frontendName() == "xim";
}

bool hasValidCaretRect(const fcitx::InputContext* ic) {
    if (ic == nullptr) {
        return false;
    }
    const auto& r = ic->cursorRect();
    return !r.isEmpty() || r.left() != 0 || r.top() != 0;
}

bool renderAndPresent(CuiFcitxHost& host, fcitx::InputContext* ic) {
    if (!cuiFcitxActive(host)) {
        return false;
    }

    const bool voiceMode = ior_cui_is_voice_mode(host.engine) != 0u;
    const bool voiceBottom =
        ior_cui_voice_dock_mode(host.engine) == IOR_VOICE_DOCK_BOTTOM_CENTER;
    const bool wantCaret = !voiceMode || !voiceBottom;
    const bool hasCaret = hasValidCaretRect(ic);
    const bool x11Ic = isX11InputContext(ic);

    wl_proxy* imProxy =
        (wantCaret && host.overlay.hasSharedWayland)
            ? lookupWaylandImV2Proxy(host, ic)
            : nullptr;
    const bool useWaylandPopup = (imProxy != nullptr);
    const bool useWaylandPanelV1 =
        !useWaylandPopup && wantCaret && cuiOverlayHasPanelV1(host.overlay) &&
        ic != nullptr && ic->frontendName() == "wayland";
    const bool useX11Caret =
        !useWaylandPopup && !useWaylandPanelV1 && wantCaret &&
        host.overlay.hasX11 &&
        (x11Ic || (!host.overlay.hasWayland && hasCaret));

    int32_t screenW = 1920;
    int32_t screenH = 1080;
    double scale = 1.0;
    if (useX11Caret) {
        cuiOverlayX11Metrics(host.overlay, screenW, screenH);
        scale = computeX11PixelScale(host.overlay,
                                     ic != nullptr ? ic->scaleFactor() : 1.0);
    } else {
        cuiOverlayDisplayMetrics(host.overlay, screenW, screenH, scale);
        if (ic != nullptr && ic->scaleFactor() > 0.5) {
            scale = std::max(scale, ic->scaleFactor());
        }
        if (host.overlay.hasWayland) {
            scale = std::max(1.0, std::round(scale));
        }
    }

    const uint64_t nowMs = cuiNowMs();
    const bool sysDark = detectLinuxSystemDark(host.overlay, nowMs);
    uint32_t wPx = 0, hPx = 0, lw = 0, lh = 0;
    const uint8_t* pixels =
        useX11Caret
            ? ior_cui_render_exact(host.engine, scale, sysDark ? 1u : 0u, nowMs,
                                   &wPx, &hPx, &lw, &lh)
            : ior_cui_render(host.engine, scale, sysDark ? 1u : 0u, nowMs, &wPx,
                             &hPx, &lw, &lh);
    if (pixels == nullptr || wPx == 0 || hPx == 0 || lw == 0 || lh == 0) {
        hideCuiFcitxHost(host);
        return true;
    }

    const float uScale = std::max(0.75f, ior_cui_user_scale(host.engine));
    CuiAnchorInput anchor;
    anchor.screenW = screenW;
    anchor.screenH = screenH;
    anchor.voiceMode = voiceMode;
    anchor.voiceDockBottomCenter = voiceBottom;

    if (useX11Caret) {
        const float pxRatio =
            static_cast<float>(wPx) / static_cast<float>(std::max(1u, lw));
        anchor.panelW = wPx;
        anchor.panelH = hPx;
        anchor.shadowPadX = ior_cui_shadow_pad_x() * uScale * pxRatio;
        anchor.shadowPadTop = ior_cui_shadow_pad_top() * uScale * pxRatio;
        anchor.shadowPadBottom = ior_cui_shadow_pad_bottom() * uScale * pxRatio;
    } else {
        anchor.panelW = lw;
        anchor.panelH = lh;
        anchor.shadowPadX = ior_cui_shadow_pad_x() * uScale;
        anchor.shadowPadTop = ior_cui_shadow_pad_top() * uScale;
        anchor.shadowPadBottom = ior_cui_shadow_pad_bottom() * uScale;
    }

    if (hasCaret) {
        const auto& r = ic->cursorRect();
        anchor.hasCaret = true;
        anchor.caretX = r.left();
        anchor.caretY = r.top();
        anchor.caretW = r.width();
        anchor.caretH = r.height();
        if (!useX11Caret && host.overlay.hasWayland) {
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

    const CuiPlacement placement = computeCuiOverlayAnchor(anchor);
    bool ok = false;
    if (useWaylandPopup) {
        ok = presentCuiOverlayPopup(host.overlay, imProxy, pixels, wPx, hPx, lw,
                                    lh, placement);
    } else if (useWaylandPanelV1) {
        ok = presentCuiOverlayPanelV1(host.overlay, pixels, wPx, hPx, lw, lh,
                                      placement);
    } else if (useX11Caret) {
        ok = presentCuiOverlayX11(host.overlay, pixels, wPx, hPx, lw, lh,
                                  placement);
    }
    if (!ok) {
        ok = presentCuiOverlay(host.overlay, pixels, wPx, hPx, lw, lh,
                               placement);
    }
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
                if (host.overlay.visible &&
                    ior_cui_needs_animation(host.engine) != 0u) {
                    // Use `setOneShot()` with monotonic `now + interval` so a
                    // slow frame can NEVER spin `SD_EVENT_ON` and starve I/O.
                    source->setTime(fcitx::now(CLOCK_MONOTONIC) +
                                    1'000'000u / curFps);
                    source->setOneShot();
                } else {
                    source->setEnabled(false);
                }
                return true;
            });
    } else if (!host.animEvent->isEnabled()) {
        host.animEvent->setTime(fcitx::now(CLOCK_MONOTONIC) + intervalUsec);
        host.animEvent->setOneShot();
    }
}

} // namespace

bool initCuiFcitxHost(
    CuiFcitxHost& host, fcitx::Instance* instance, IorEngineC* engine,
    fcitx::EventLoop* loop,
    std::function<void(fcitx::InputContext*, uint32_t)> onActions) {
    destroyCuiFcitxHost(host);
    host.instance = instance;
    host.engine = engine;
    host.loop = loop;
    host.onActions = std::move(onActions);
    if (engine == nullptr) {
        return false;
    }

    // 1. Hook Fcitx5's own shared `wl_display*` (for `zwp_input_popup_surface_v2`
    //    caret tracking) AND open a dedicated non-blocking isolated `wl_display`
    //    for `wl_output`, `zwp_input_panel_v1`, and `zwlr_layer_shell_v1` so
    //    `libclassicui.so` never receives foreign surface/output callbacks.
    if (instance != nullptr) {
        if (auto* wayland = instance->addonManager().addon("wayland", false)) {
            host.wlCreatedEntry = wayland->callWithSignature<WaylandCreatedSig>(
                "WaylandModule::addConnectionCreatedCallback",
                CuiWlCreatedFn([&host](const std::string& name, wl_display* dpy,
                                       fcitx::FocusGroup*) {
                    if (dpy != nullptr && host.sharedWlDisplay == nullptr) {
                        const auto cbs = makePointerCallbacks(host);
                        const bool sharedOk = attachCuiOverlayWaylandShared(
                            host.overlay, dpy, cbs);
                        const bool ownOk = initCuiOverlayWaylandAsync(
                            host.overlay, name.c_str(), cbs);
                        if (ownOk) {
                            attachOwnWaylandIo(host);
                        }
                        if (sharedOk || ownOk) {
                            host.sharedWlDisplay = dpy;
                        }
                    }
                }));
            host.wlClosedEntry = wayland->callWithSignature<WaylandClosedSig>(
                "WaylandModule::addConnectionClosedCallback",
                CuiWlClosedFn([&host](const std::string&, wl_display* dpy) {
                    if (host.sharedWlDisplay == dpy) {
                        disarmAnimTimer(host);
                        host.wlIoEvent.reset();
                        detachCuiOverlayWayland(host.overlay);
                        host.sharedWlDisplay = nullptr;
                    }
                }));
        }
        // Keep X11/XWayland and dbus/ibus caret overlays glued to cursor updates.
        host.cursorEntry = instance->watchEvent(
            fcitx::EventType::InputContextCursorRectChanged,
            fcitx::EventWatcherPhase::PostInputMethod,
            [&host](fcitx::Event& ev) {
                if (!host.overlay.visible) {
                    return;
                }
                auto& icEv = static_cast<fcitx::InputContextEvent&>(ev);
                auto* ic = icEv.inputContext();
                if (ic != nullptr && ic == host.activeIc.get() &&
                    ic->frontendName() != "wayland_v2" &&
                    ic->frontendName() != "wayland") {
                    renderAndPresent(host, ic);
                }
            });
    }

    // 2. Also initialize X11/XCB ARGB32 in parallel for X11/XWayland apps.
    if (initCuiOverlayX11(host.overlay, makePointerCallbacks(host))) {
        const int xfd = cuiOverlayX11Fd(host.overlay);
        if (loop != nullptr && xfd >= 0) {
            host.x11IoEvent = loop->addIOEvent(
                xfd, fcitx::IOEventFlag::In,
                [&host](fcitx::EventSourceIO*, int, fcitx::IOEventFlags) {
                    if (!dispatchCuiOverlayX11(host.overlay)) {
                        host.x11IoEvent.reset();
                        return false;
                    }
                    return true;
                });
        }
    }

    // 3. Fallback standalone Wayland connect only if Fcitx5 has no wayland addon.
    if (!host.overlay.hasWayland && host.wlCreatedEntry == nullptr) {
        if (initCuiOverlayWaylandAsync(host.overlay, nullptr,
                                       makePointerCallbacks(host))) {
            attachOwnWaylandIo(host);
        }
    }

    return host.overlay.hasWayland || host.overlay.hasX11;
}

bool cuiFcitxActive(const CuiFcitxHost& host) {
    return host.engine != nullptr &&
           (host.overlay.hasWayland || host.overlay.hasX11) &&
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
    host.wlIoEvent.reset();
    host.x11IoEvent.reset();
    host.cursorEntry.reset();
    host.wlCreatedEntry.reset();
    host.wlClosedEntry.reset();
    host.sharedWlDisplay = nullptr;
    destroyCuiOverlay(host.overlay);
    host.activeIc.unwatch();
    host.instance = nullptr;
    host.engine = nullptr;
    host.loop = nullptr;
}

} // namespace ior
