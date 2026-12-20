//! Action-bitmask-to-effect reducer and tray snapshot helpers for [`DaemonController`].

use ior_engine::cui_bridge;
use ior_engine::engine_state::{self, IorEngine};
use ior_engine::host_state::{
    self, ACT_COMMIT, ACT_DELETE_CHANGED, ACT_ERROR_TIMER, ACT_HINT_TIMER, ACT_PIN_CHANGED,
    ACT_QUICK_ADD, ACT_SAVE_USERDB, ACT_UPDATE_UI, ACT_WIDTH_CHANGED, VOICE_ERROR_MS,
};
use ior_engine::voice;

use crate::controller_types::{
    ControllerEffect, DaemonController, IcId, InputPurpose, TimerKind, TraySnapshot,
    USERDB_SAVE_DELAY_MS, VOICE_POLL_INTERVAL_MS,
};

/// Computes the current tray state snapshot from engine flags.
pub fn tray_snapshot(ctrl: &DaemonController) -> TraySnapshot {
    TraySnapshot {
        ascii_mode: engine_state::ascii_mode(&ctrl.engine),
        full_width: ctrl.engine.session.full_width,
        delete_mode: ctrl.engine.host.delete_mode,
        pin_mode: ctrl.engine.host.pin_mode,
        voice_active: voice::phase(&ctrl.engine.voice) != 0,
        opencoder_active: false,
    }
}

/// True when the voice dictation hotkey is enabled.
pub fn needs_voice_poll_timer(ctrl: &DaemonController) -> bool {
    voice::hotkey(&ctrl.engine.voice).0 != 0
}

pub(crate) fn is_sensitive_ic(ctrl: &DaemonController, ic: IcId) -> bool {
    ctrl.ics
        .get(&ic)
        .is_some_and(|r| matches!(r.purpose, InputPurpose::Password | InputPurpose::Pin))
}

pub(crate) fn active_focused_ic(ctrl: &DaemonController) -> Option<IcId> {
    ctrl.focused_ic
        .filter(|id| ctrl.ics.get(id).is_some_and(|r| r.focused))
}

pub(crate) fn emit_commit(
    ctrl: &DaemonController,
    target: Option<IcId>,
    text: String,
    effects: &mut Vec<ControllerEffect>,
) {
    if text.is_empty() {
        return;
    }
    if let Some(ic) = target {
        if let Some(rec) = ctrl.ics.get(&ic) {
            effects.push(ControllerEffect::CommitText {
                ic,
                frontend: rec.frontend,
                text,
            });
        }
    }
}

pub(crate) fn clear_panel_owner(ctrl: &mut DaemonController, effects: &mut Vec<ControllerEffect>) {
    ctrl.panel_owner_ic = None;
    cui_bridge::hide_overlay(&mut ctrl.engine);
    effects.push(ControllerEffect::HideCui);
}

pub(crate) fn present_for_ic(
    ctrl: &mut DaemonController,
    ic: IcId,
    effects: &mut Vec<ControllerEffect>,
) {
    if ctrl.panel_owner_ic.is_some_and(|prev| prev != ic) {
        clear_panel_owner(ctrl, effects);
    }
    ctrl.panel_owner_ic = Some(ic);
    effects.push(ControllerEffect::PresentCui { ic });
    if let Some(rec) = ctrl.ics.get(&ic) {
        effects.push(ControllerEffect::ClearInlinePreedit {
            ic,
            frontend: rec.frontend,
        });
    }
}

pub(crate) fn run_host_action(
    ctrl: &mut DaemonController,
    target: Option<IcId>,
    f: fn(&mut IorEngine) -> u32,
) -> Vec<ControllerEffect> {
    let actions = f(&mut ctrl.engine);
    let mut effects = Vec::new();
    apply_actions(ctrl, target, actions, &mut effects);
    effects
}

/// Arms `TimerKind::VoicePoll` while voice dictation is actively recording or
/// finalizing (`STATE_RECORDING` / `STATE_FINALIZING`), and disarms it on idle
/// or terminal error so idle daemon wakeups remain zero.
pub(crate) fn sync_voice_poll_timer(
    ctrl: &mut DaemonController,
    effects: &mut Vec<ControllerEffect>,
) {
    let active = matches!(voice::phase(&ctrl.engine.voice), 1 | 2);
    if active && !ctrl.voice_poll_armed {
        ctrl.voice_poll_armed = true;
        effects.push(ControllerEffect::ArmTimer {
            kind: TimerKind::VoicePoll,
            delay_ms: VOICE_POLL_INTERVAL_MS,
        });
    } else if !active && ctrl.voice_poll_armed {
        ctrl.voice_poll_armed = false;
        effects.push(ControllerEffect::DisarmTimer {
            kind: TimerKind::VoicePoll,
        });
    }
}

pub(crate) fn apply_actions(
    ctrl: &mut DaemonController,
    target: Option<IcId>,
    actions: u32,
    effects: &mut Vec<ControllerEffect>,
) {
    if actions == 0 {
        sync_voice_poll_timer(ctrl, effects);
        maybe_emit_tray(ctrl, effects);
        return;
    }
    if (actions & ACT_QUICK_ADD) != 0 {
        effects.push(ControllerEffect::LaunchSettings { quick_add: true });
    }
    // Commit strictly BEFORE updating/hiding the candidate panel so Wayland
    // clients receive committed text before popup teardown.
    if (actions & ACT_COMMIT) != 0 {
        let text = host_state::take_commit(&mut ctrl.engine.host).to_string();
        emit_commit(ctrl, target, text, effects);
    }
    if (actions & ACT_UPDATE_UI) != 0 {
        if !ctrl.engine.host.panel_visible {
            if ctrl.panel_owner_ic.is_some() {
                clear_panel_owner(ctrl, effects);
            }
        } else if let Some(ic) = target {
            present_for_ic(ctrl, ic, effects);
        }
    }
    if (actions & ACT_HINT_TIMER) != 0 && ctrl.engine.host.hint_duration_ms > 0 {
        effects.push(ControllerEffect::ArmTimer {
            kind: TimerKind::HintClear,
            delay_ms: u64::from(ctrl.engine.host.hint_duration_ms),
        });
    }
    if (actions & ACT_ERROR_TIMER) != 0 {
        effects.push(ControllerEffect::ArmTimer {
            kind: TimerKind::VoiceErrorDismiss,
            delay_ms: u64::from(VOICE_ERROR_MS),
        });
    }
    if (actions & ACT_SAVE_USERDB) != 0 {
        ctrl.userdb_dirty = true;
        effects.push(ControllerEffect::ArmTimer {
            kind: TimerKind::UserdbSave,
            delay_ms: USERDB_SAVE_DELAY_MS,
        });
    }
    if (actions & (ACT_WIDTH_CHANGED | ACT_DELETE_CHANGED | ACT_PIN_CHANGED)) != 0 {
        let snap = tray_snapshot(ctrl);
        ctrl.last_tray = Some(snap);
        effects.push(ControllerEffect::UpdateTray(snap));
    } else {
        maybe_emit_tray(ctrl, effects);
    }
    sync_voice_poll_timer(ctrl, effects);
}

pub(crate) fn maybe_emit_tray(ctrl: &mut DaemonController, effects: &mut Vec<ControllerEffect>) {
    let snap = tray_snapshot(ctrl);
    if ctrl.last_tray != Some(snap) {
        ctrl.last_tray = Some(snap);
        effects.push(ControllerEffect::UpdateTray(snap));
    }
}
