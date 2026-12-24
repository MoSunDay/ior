//! Pure-functional Linux daemon host controller wrapping `ior_engine::IorEngine`.
//!
//! Zero OS I/O inside this module: all frontend events enter pure transition
//! functions and emit declarative [`ControllerEffect`] values.

use std::collections::{HashMap, HashSet};

use ior_engine::config_store;
use ior_engine::cui_bridge;
use ior_engine::engine_state::{self, IorEngine};
use ior_engine::host_keys;
use ior_engine::host_panel;
use ior_engine::host_state::{self, ACT_CONSUMED, ACT_FILTER_ONLY, ACT_UPDATE_UI};
use ior_engine::keysym::{XK_SHIFT_L, XK_SHIFT_R};
use ior_engine::voice;

use crate::controller_actions::{
    active_focused_ic, apply_actions, clear_panel_owner, emit_commit, is_sensitive_ic,
    maybe_emit_tray, run_host_action, sync_voice_poll_timer,
};

pub use crate::controller_actions::{needs_voice_poll_timer, tray_snapshot};
pub use crate::controller_types::*;

/// Wraps a caller-supplied [`IorEngine`] (ideal for disk-free unit tests).
pub fn new_controller(engine: IorEngine) -> DaemonController {
    let mut ctrl = DaemonController {
        engine,
        ics: HashMap::new(),
        next_ic_id: 1,
        focused_ic: None,
        panel_owner_ic: None,
        consumed_key_ids: HashSet::new(),
        userdb_dirty: false,
        voice_poll_armed: false,
        last_tray: None,
    };
    ctrl.last_tray = Some(tray_snapshot(&ctrl));
    ctrl
}

/// Builds a production [`DaemonController`] using XDG defaults + userdb decay.
pub fn new_default_controller() -> DaemonController {
    let mut engine = engine_state::new_engine();
    host_state::load_default_userdb(&mut engine);
    new_controller(engine)
}

/// Registers a new client input context and returns its assigned [`IcId`].
pub fn register_ic(
    ctrl: &mut DaemonController,
    frontend: FrontendKind,
    is_x11: bool,
    app_name: impl Into<String>,
) -> IcId {
    let id = ctrl.next_ic_id;
    ctrl.next_ic_id = ctrl.next_ic_id.saturating_add(1);
    ctrl.ics.insert(
        id,
        IcRecord {
            id,
            frontend,
            focused: false,
            purpose: InputPurpose::Normal,
            cursor: CursorRect::default(),
            is_x11,
            app_name: app_name.into(),
        },
    );
    id
}

/// Destroys a client input context, clearing focus/panel ownership if active.
pub fn destroy_ic(ctrl: &mut DaemonController, ic: IcId) -> Vec<ControllerEffect> {
    let mut effects = focus_out(ctrl, ic);
    ctrl.ics.remove(&ic);
    if ctrl.focused_ic == Some(ic) {
        ctrl.focused_ic = None;
    }
    if ctrl.panel_owner_ic == Some(ic) {
        clear_panel_owner(ctrl, &mut effects);
    }
    effects
}

/// Marks `ic` as focused.
pub fn focus_in(ctrl: &mut DaemonController, ic: IcId) -> Vec<ControllerEffect> {
    if !ctrl.ics.contains_key(&ic) {
        return Vec::new();
    }
    let mut effects = Vec::new();
    if let Some(prev) = ctrl.focused_ic.filter(|&p| p != ic) {
        effects.extend(focus_out(ctrl, prev));
    }
    if let Some(rec) = ctrl.ics.get_mut(&ic) {
        rec.focused = true;
    }
    ctrl.focused_ic = Some(ic);
    if ctrl.panel_owner_ic.is_some_and(|o| o != ic) {
        clear_panel_owner(ctrl, &mut effects);
    }
    effects
}

/// Marks `ic` unfocused, clears any active composition or voice session owned
/// by it, and hides its panel so stale preedit never leaks across windows.
pub fn focus_out(ctrl: &mut DaemonController, ic: IcId) -> Vec<ControllerEffect> {
    let mut effects = Vec::new();
    let Some(rec) = ctrl.ics.get_mut(&ic) else {
        return effects;
    };
    rec.focused = false;
    let frontend = rec.frontend;
    let was_focused = ctrl.focused_ic == Some(ic);
    let was_panel_owner = ctrl.panel_owner_ic == Some(ic);
    if was_focused {
        ctrl.focused_ic = None;
        ctrl.consumed_key_ids.clear();
    }
    let has_active_state = !ctrl.engine.session.raw.is_empty()
        || !ctrl.engine.session.staged.is_empty()
        || ctrl.engine.host.panel_visible
        || ctrl.engine.host.delete_mode
        || ctrl.engine.host.pin_mode
        || voice::phase(&ctrl.engine.voice) != 0;
    if (was_focused || was_panel_owner) && has_active_state {
        let actions = host_panel::reset(&mut ctrl.engine);
        apply_actions(ctrl, Some(ic), actions, &mut effects);
    }
    if was_panel_owner {
        if ctrl.panel_owner_ic == Some(ic) {
            clear_panel_owner(ctrl, &mut effects);
        } else if !effects.contains(&ControllerEffect::HideCui) {
            effects.push(ControllerEffect::HideCui);
        }
        effects.push(ControllerEffect::ClearInlinePreedit { ic, frontend });
    }
    effects
}

/// Updates the client's caret rectangle; repaints CUI if `ic` owns the panel.
pub fn set_cursor_rect(
    ctrl: &mut DaemonController,
    ic: IcId,
    rect: CursorRect,
) -> Vec<ControllerEffect> {
    let changed = ctrl.ics.get_mut(&ic).is_some_and(|rec| {
        if rec.cursor != rect {
            rec.cursor = rect;
            true
        } else {
            false
        }
    });
    if changed && ctrl.panel_owner_ic == Some(ic) && ctrl.engine.host.panel_visible {
        vec![ControllerEffect::PresentCui { ic }]
    } else {
        Vec::new()
    }
}

/// Updates client input purpose; immediately resets & hides on Password/Pin.
pub fn set_purpose(
    ctrl: &mut DaemonController,
    ic: IcId,
    purpose: InputPurpose,
) -> Vec<ControllerEffect> {
    let Some(rec) = ctrl.ics.get_mut(&ic) else {
        return Vec::new();
    };
    rec.purpose = purpose;
    if matches!(purpose, InputPurpose::Password | InputPurpose::Pin) {
        reset_ic(ctrl, ic)
    } else {
        Vec::new()
    }
}

/// Resets active composition for `ic`.
pub fn reset_ic(ctrl: &mut DaemonController, ic: IcId) -> Vec<ControllerEffect> {
    ctrl.consumed_key_ids.clear();
    let actions = host_panel::reset(&mut ctrl.engine);
    let mut effects = Vec::new();
    apply_actions(ctrl, Some(ic), actions, &mut effects);
    effects
}

/// Routes a single key event for `ic` and returns consume status + effects.
pub fn handle_key(
    ctrl: &mut DaemonController,
    ic: IcId,
    keysym: u32,
    mods: u32,
    key_id: u32,
    is_release: bool,
    is_repeat: bool,
) -> KeyOutcome {
    if !ctrl.ics.contains_key(&ic) || is_sensitive_ic(ctrl, ic) {
        return KeyOutcome {
            consumed: false,
            filter_only: false,
            effects: Vec::new(),
        };
    }
    ctrl.focused_ic = Some(ic);
    if let Some(rec) = ctrl.ics.get_mut(&ic) {
        rec.focused = true;
    }
    let actions =
        host_keys::handle_key_event(&mut ctrl.engine, keysym, mods, is_release, is_repeat);
    let (mut consumed, mut filter_only) = (false, false);
    if (actions & ACT_CONSUMED) != 0 {
        consumed = true;
        if is_release {
            ctrl.consumed_key_ids.remove(&key_id);
        } else if !is_repeat && keysym != XK_SHIFT_L && keysym != XK_SHIFT_R {
            ctrl.consumed_key_ids.insert(key_id);
        }
    } else if (actions & ACT_FILTER_ONLY) != 0 {
        filter_only = true;
        ctrl.consumed_key_ids.remove(&key_id);
    } else if is_release {
        consumed = ctrl.consumed_key_ids.remove(&key_id);
    } else {
        ctrl.consumed_key_ids.remove(&key_id);
    }
    let mut effects = Vec::new();
    apply_actions(ctrl, Some(ic), actions, &mut effects);
    KeyOutcome {
        consumed,
        filter_only,
        effects,
    }
}

/// Polls asynchronous voice / OpenCoder background worker completions.
pub fn poll_voice(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    run_host_action(ctrl, active_focused_ic(ctrl), host_panel::poll_voice)
}

/// Selects a candidate by 0-based page-local index.
pub fn select_candidate(
    ctrl: &mut DaemonController,
    page_local_index: u32,
) -> Vec<ControllerEffect> {
    let target = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl));
    let actions = host_panel::select_candidate(&mut ctrl.engine, page_local_index);
    let mut effects = Vec::new();
    apply_actions(ctrl, target, actions, &mut effects);
    effects
}

/// Navigates to the previous candidate page (used by D-Bus Fcitx `PrevPage`).
pub fn page_prev(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    if !engine_state::page_prev(&mut ctrl.engine) {
        return Vec::new();
    }
    let target = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl));
    let actions = ACT_UPDATE_UI | host_panel::refresh_panel(&mut ctrl.engine);
    let mut effects = Vec::new();
    apply_actions(ctrl, target, actions, &mut effects);
    effects
}

/// Navigates to the next candidate page (used by D-Bus Fcitx `NextPage`).
pub fn page_next(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    if !engine_state::page_next(&mut ctrl.engine) {
        return Vec::new();
    }
    let target = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl));
    let actions = ACT_UPDATE_UI | host_panel::refresh_panel(&mut ctrl.engine);
    let mut effects = Vec::new();
    apply_actions(ctrl, target, actions, &mut effects);
    effects
}

/// Handles pointer hover over the CUI surface (logical card coordinates).
pub fn pointer_move(
    ctrl: &mut DaemonController,
    logical_x: f32,
    logical_y: f32,
) -> Vec<ControllerEffect> {
    if cui_bridge::pointer_move(&mut ctrl.engine, logical_x, logical_y) {
        if let Some(ic) = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl)) {
            return vec![ControllerEffect::PresentCui { ic }];
        }
    }
    Vec::new()
}

/// Handles pointer leaving the CUI surface.
pub fn pointer_leave(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    if cui_bridge::pointer_leave(&mut ctrl.engine) {
        if let Some(ic) = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl)) {
            return vec![ControllerEffect::PresentCui { ic }];
        }
    }
    Vec::new()
}

/// Handles primary button click on the CUI surface (logical coordinates).
pub fn pointer_click(
    ctrl: &mut DaemonController,
    logical_x: f32,
    logical_y: f32,
) -> Vec<ControllerEffect> {
    let target = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl));
    let actions = cui_bridge::pointer_click(&mut ctrl.engine, logical_x, logical_y);
    let mut effects = Vec::new();
    apply_actions(ctrl, target, actions, &mut effects);
    effects
}

/// Toggles Chinese/English input mode (tray click or `--toggle` CLI).
pub fn toggle_ascii_mode(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    let target = active_focused_ic(ctrl);
    let next = !engine_state::ascii_mode(&ctrl.engine);
    engine_state::set_ascii_mode(&mut ctrl.engine, next);
    let mut effects = Vec::new();
    if engine_state::take_commit(&mut ctrl.engine) {
        let text = ctrl.engine.commit_buf.to_string_lossy().into_owned();
        emit_commit(ctrl, target, text, &mut effects);
    }
    let actions = host_panel::refresh_panel(&mut ctrl.engine);
    apply_actions(ctrl, target, actions, &mut effects);
    effects
}

pub fn toggle_full_width(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    run_host_action(ctrl, active_focused_ic(ctrl), host_panel::toggle_full_width)
}

pub fn toggle_delete_mode(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    run_host_action(
        ctrl,
        active_focused_ic(ctrl),
        host_panel::toggle_delete_mode,
    )
}

pub fn toggle_pin_mode(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    run_host_action(ctrl, active_focused_ic(ctrl), host_panel::toggle_pin_mode)
}

pub fn clear_hint(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    let target = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl));
    run_host_action(ctrl, target, host_panel::clear_hint)
}

pub fn dismiss_voice_error(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    let target = ctrl.panel_owner_ic.or_else(|| active_focused_ic(ctrl));
    run_host_action(ctrl, target, host_panel::dismiss_voice_error)
}

/// Flushes dirty learned user dictionary snapshot to disk.
pub fn flush_userdb(ctrl: &mut DaemonController) -> i32 {
    if !ctrl.userdb_dirty {
        return 0;
    }
    ctrl.userdb_dirty = false;
    host_state::save_default_userdb(&ctrl.engine)
}

/// Hot-reloads `config.toml` + personal lexicon and re-syncs timers/tray.
pub fn reload_config(ctrl: &mut DaemonController) -> Vec<ControllerEffect> {
    let _ = config_store::reload_config(&mut ctrl.engine);
    cui_bridge::invalidate_cache(&mut ctrl.engine);
    let mut effects = Vec::new();
    sync_voice_poll_timer(ctrl, &mut effects);
    maybe_emit_tray(ctrl, &mut effects);
    effects
}
