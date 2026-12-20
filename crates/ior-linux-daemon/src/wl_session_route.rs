//! Pure event routing between `WlSession` (`wl_im_v1` / `wl_im_v2` / `wl_vkey`)
//! and `DaemonController`.
//!
//! Splits routing + effect execution out of `wl_session.rs` so both modules stay
//! well under the 400-line limit and remain directly unit-testable without a
//! live Wayland compositor.

use crate::controller;
use crate::controller_types::{ControllerEffect, DaemonController, FrontendKind};
use crate::sys_ffi::{poll, PollFd, POLLIN};
use crate::wl_im_v1::{self, ImV1Event};
use crate::wl_im_v2::{self, ImV2Event};
use crate::wl_session::{self, SessionOut, WlImMode, WlSession};
use crate::wl_vkey;
use crate::xkb;

/// Non-blocking check whether the Wayland socket has unread incoming bytes.
pub fn has_pending_socket_input(sess: &WlSession) -> bool {
    let Some(fd) = wl_session::display_fd(sess) else {
        return false;
    };
    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    unsafe { poll(&mut pfd, 1, 0) > 0 && (pfd.revents & POLLIN) != 0 }
}

/// Drains all pending Wayland IM events (v1 or v2), routes them through `ctrl`,
/// executes Wayland-side effects, flushes the display, and returns outer outputs.
pub fn pump_im_events(sess: &mut WlSession, ctrl: &mut DaemonController) -> Vec<SessionOut> {
    let mut outs = Vec::new();
    match sess.mode {
        WlImMode::V1 => {
            for ev in wl_im_v1::drain_events(&mut sess.im_v1) {
                route_v1_event(sess, ctrl, ev, &mut outs);
            }
        }
        WlImMode::V2 => {
            for ev in wl_im_v2::drain_events(&mut sess.im_v2) {
                route_v2_event(sess, ctrl, ev, &mut outs);
            }
        }
        WlImMode::None => {}
    }
    wl_session::flush_display(sess);
    outs
}

/// Handles one software key-repeat timer expiration on the active IM frontend.
pub fn on_repeat_timer(
    sess: &mut WlSession,
    ctrl: &mut DaemonController,
    now_usec: u64,
    has_pending_io: bool,
) -> Vec<SessionOut> {
    let mut outs = Vec::new();
    match sess.mode {
        WlImMode::V1 => {
            let (ev, next_ms) = wl_im_v1::on_repeat_tick(&mut sess.im_v1, now_usec, has_pending_io);
            if let Some(e) = ev {
                route_v1_event(sess, ctrl, e, &mut outs);
            }
            if let Some(ms) = next_ms {
                outs.push(SessionOut::ArmRepeatMs(ms));
            } else {
                outs.push(SessionOut::DisarmRepeat);
            }
        }
        WlImMode::V2 => {
            let (ev, next_ms) = wl_im_v2::on_repeat_tick(&mut sess.im_v2, now_usec, has_pending_io);
            if let Some(e) = ev {
                route_v2_event(sess, ctrl, e, &mut outs);
            }
            if let Some(ms) = next_ms {
                outs.push(SessionOut::ArmRepeatMs(ms));
            } else {
                outs.push(SessionOut::DisarmRepeat);
            }
        }
        WlImMode::None => {}
    }
    wl_session::flush_display(sess);
    outs
}

/// Applies `ControllerEffect`s targeting Wayland (`CommitText` / `ClearInlinePreedit`)
/// and forwards remaining UI/Timer/Tray/Settings effects to `outs`.
pub fn apply_wayland_effects(
    sess: &mut WlSession,
    effects: Vec<ControllerEffect>,
    outs: &mut Vec<SessionOut>,
) {
    for eff in effects {
        match eff {
            ControllerEffect::CommitText {
                frontend: FrontendKind::WaylandV1,
                text,
                ..
            } => {
                let _ = wl_im_v1::commit_string(&sess.im_v1, &text);
                outs.push(SessionOut::Committed(text));
            }
            ControllerEffect::CommitText {
                frontend: FrontendKind::WaylandV2,
                text,
                ..
            } => {
                let _ = wl_im_v2::commit_string(&mut sess.im_v2, &text);
                outs.push(SessionOut::Committed(text));
            }
            ControllerEffect::ClearInlinePreedit {
                frontend: FrontendKind::WaylandV1,
                ..
            } => {
                let _ = wl_im_v1::clear_preedit(&sess.im_v1);
                outs.push(SessionOut::ClearedInlinePreedit);
            }
            ControllerEffect::ClearInlinePreedit {
                frontend: FrontendKind::WaylandV2,
                ..
            } => {
                let _ = wl_im_v2::clear_preedit(&sess.im_v2);
                outs.push(SessionOut::ClearedInlinePreedit);
            }
            other => outs.push(SessionOut::Effect(other)),
        }
    }
}

fn ensure_wayland_ic(sess: &mut WlSession, ctrl: &mut DaemonController, kind: FrontendKind) -> u64 {
    if let Some(ic) = sess.active_ic {
        if ctrl.ics.contains_key(&ic) {
            return ic;
        }
    }
    let ic = controller::register_ic(ctrl, kind, false, "wayland");
    sess.active_ic = Some(ic);
    ic
}

fn route_v1_event(
    sess: &mut WlSession,
    ctrl: &mut DaemonController,
    ev: ImV1Event,
    outs: &mut Vec<SessionOut>,
) {
    match ev {
        ImV1Event::Activated => {
            let ic = ensure_wayland_ic(sess, ctrl, FrontendKind::WaylandV1);
            let effs = controller::focus_in(ctrl, ic);
            apply_wayland_effects(sess, effs, outs);
        }
        ImV1Event::Deactivated => {
            if let Some(ic) = sess.active_ic {
                let effs = controller::focus_out(ctrl, ic);
                apply_wayland_effects(sess, effs, outs);
            }
        }
        ImV1Event::Reset => {
            if let Some(ic) = sess.active_ic {
                let effs = controller::reset_ic(ctrl, ic);
                apply_wayland_effects(sess, effs, outs);
            }
        }
        ImV1Event::PurposeChanged(purpose) => {
            let ic = ensure_wayland_ic(sess, ctrl, FrontendKind::WaylandV1);
            let effs = controller::set_purpose(ctrl, ic, purpose);
            apply_wayland_effects(sess, effs, outs);
        }
        ImV1Event::Key {
            serial,
            time,
            keycode,
            sym,
            mods,
            is_release,
            is_repeat,
        } => {
            let ic = ensure_wayland_ic(sess, ctrl, FrontendKind::WaylandV1);
            let outcome =
                controller::handle_key(ctrl, ic, sym, mods, keycode, is_release, is_repeat);
            apply_wayland_effects(sess, outcome.effects, outs);
            if !outcome.consumed {
                let _ = wl_im_v1::forward_key(&sess.im_v1, serial, time, keycode, is_release);
                outs.push(SessionOut::ForwardedKey {
                    keycode,
                    sym,
                    is_release,
                });
            }
        }
        ImV1Event::ArmRepeatTimerMs(ms) => outs.push(SessionOut::ArmRepeatMs(ms)),
        ImV1Event::DisarmRepeatTimer => outs.push(SessionOut::DisarmRepeat),
    }
}

fn route_v2_event(
    sess: &mut WlSession,
    ctrl: &mut DaemonController,
    ev: ImV2Event,
    outs: &mut Vec<SessionOut>,
) {
    match ev {
        ImV2Event::Activated => {
            let ic = ensure_wayland_ic(sess, ctrl, FrontendKind::WaylandV2);
            let effs = controller::focus_in(ctrl, ic);
            apply_wayland_effects(sess, effs, outs);
        }
        ImV2Event::Deactivated => {
            wl_vkey::clear_suppressed(&mut sess.vkey);
            if let Some(ic) = sess.active_ic {
                let effs = controller::focus_out(ctrl, ic);
                apply_wayland_effects(sess, effs, outs);
            }
        }
        ImV2Event::Unavailable => {
            wl_vkey::clear_suppressed(&mut sess.vkey);
            if let Some(ic) = sess.active_ic.take() {
                let effs = controller::destroy_ic(ctrl, ic);
                apply_wayland_effects(sess, effs, outs);
            }
            let _ = wl_session::fallback_v2_to_v1(sess);
        }
        ImV2Event::StateCommitted { .. } => {}
        ImV2Event::PurposeChanged(purpose) => {
            let ic = ensure_wayland_ic(sess, ctrl, FrontendKind::WaylandV2);
            let effs = controller::set_purpose(ctrl, ic, purpose);
            apply_wayland_effects(sess, effs, outs);
        }
        ImV2Event::KeymapUpdated => {
            if let Some(rt) = sess.im_v2.xkb.as_ref() {
                let _ = wl_vkey::upload_keymap_bytes(&mut sess.vkey, xkb::keymap_bytes(rt));
            }
        }
        ImV2Event::Modifiers {
            depressed,
            latched,
            locked,
            group,
        } => {
            let _ = wl_vkey::send_modifiers(&sess.vkey, depressed, latched, locked, group);
        }
        ImV2Event::Key {
            time,
            keycode,
            sym,
            mods,
            is_release,
            is_repeat,
            ..
        } => {
            let ic = ensure_wayland_ic(sess, ctrl, FrontendKind::WaylandV2);
            let outcome =
                controller::handle_key(ctrl, ic, sym, mods, keycode, is_release, is_repeat);
            apply_wayland_effects(sess, outcome.effects, outs);
            if outcome.consumed {
                if is_release {
                    let _ = wl_vkey::should_forward_key(&mut sess.vkey, keycode, true);
                } else {
                    wl_vkey::record_consumed_press(&mut sess.vkey, keycode);
                }
            } else if wl_vkey::should_forward_key(&mut sess.vkey, keycode, is_release) {
                let _ = wl_vkey::send_key(&mut sess.vkey, time, keycode, is_release);
                outs.push(SessionOut::ForwardedKey {
                    keycode,
                    sym,
                    is_release,
                });
            }
        }
        ImV2Event::ArmRepeatTimerMs(ms) => outs.push(SessionOut::ArmRepeatMs(ms)),
        ImV2Event::DisarmRepeatTimer => outs.push(SessionOut::DisarmRepeat),
    }
}
