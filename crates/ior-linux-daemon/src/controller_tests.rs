//! Unit tests for `cli` and `controller` (zero disk I/O, zero OS display deps).

use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;
use ior_engine::keysym::{XK_BACKSPACE, XK_ESCAPE, XK_SHIFT_L};

use crate::cli::{self, CliCommand};
use crate::controller::{
    self, ControllerEffect, CursorRect, DaemonController, FrontendKind, InputPurpose, TimerKind,
    USERDB_SAVE_DELAY_MS, VOICE_POLL_INTERVAL_MS,
};

fn test_controller() -> DaemonController {
    let tsv = "ni'hao\t你好\t1000\nni'hao\t逆号\t100\nxian\t现\t900\nxian\t先\t800\n";
    let dict = Dictionary::from_tsv(tsv).expect("valid test dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    controller::new_controller(engine)
}

#[test]
fn cli_parses_defaults_and_overrides() {
    let cmd = cli::parse_args(["--replace", "--xim-name=fcitx", "--no-tray"]).unwrap();
    match cmd {
        CliCommand::Run(cfg) => {
            assert!(cfg.replace);
            assert_eq!(cfg.xim_name, "fcitx");
            assert!(cfg.enable_dbus_fcitx);
            assert!(cfg.enable_dbus_ibus);
            assert!(cfg.enable_xim);
            assert!(!cfg.enable_tray);
        }
        other => panic!("expected Run, got {other:?}"),
    }

    let no_dbus = cli::parse_args(["--no-dbus-compat", "--no-xim"]).unwrap();
    match no_dbus {
        CliCommand::Run(cfg) => {
            assert!(!cfg.enable_dbus_fcitx);
            assert!(!cfg.enable_dbus_ibus);
            assert!(!cfg.enable_xim);
        }
        other => panic!("expected Run, got {other:?}"),
    }

    assert_eq!(cli::parse_args(["--doctor"]).unwrap(), CliCommand::Doctor);
    assert_eq!(cli::parse_args(["--status"]).unwrap(), CliCommand::Status);
    assert_eq!(cli::parse_args(["--reload"]).unwrap(), CliCommand::Reload);
    assert_eq!(cli::parse_args(["--toggle"]).unwrap(), CliCommand::Toggle);
    assert_eq!(cli::parse_args(["-V"]).unwrap(), CliCommand::Version);
    assert_eq!(cli::parse_args(["-h"]).unwrap(), CliCommand::Help);
    assert!(cli::parse_args(["--unknown-flag"]).is_err());
    assert!(cli::parse_args(["--xim-name", "bad name!"]).is_err());
    assert!(cli::parse_args(["--status", "--reload"]).is_err());
}

#[test]
fn compose_commit_orders_commit_before_hide_and_suppresses_orphan_release() {
    let mut ctrl = test_controller();
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    controller::focus_in(&mut ctrl, ic);

    for (idx, ch) in "nihao".bytes().enumerate() {
        let key_id = 10 + idx as u32;
        let down = controller::handle_key(&mut ctrl, ic, u32::from(ch), 0, key_id, false, false);
        assert!(down.consumed);
        assert!(down
            .effects
            .iter()
            .any(|e| matches!(e, ControllerEffect::PresentCui { ic: id } if *id == ic)));
        // Matching key-up must also be consumed so clients never see orphaned releases.
        let up = controller::handle_key(&mut ctrl, ic, u32::from(ch), 0, key_id, true, false);
        assert!(up.consumed);
    }

    // Space commits first candidate ("你好") strictly before hiding CUI and schedules userdb save.
    let space = controller::handle_key(&mut ctrl, ic, b' ' as u32, 0, 57, false, false);
    assert!(space.consumed);
    let commit_idx = space.effects.iter().position(|e| {
        matches!(
            e,
            ControllerEffect::CommitText {
                ic: id,
                frontend: FrontendKind::WaylandV1,
                text,
            } if *id == ic && text == "你好"
        )
    });
    let hide_idx = space
        .effects
        .iter()
        .position(|e| matches!(e, ControllerEffect::HideCui));
    assert!(
        commit_idx.is_some(),
        "missing CommitText: {:?}",
        space.effects
    );
    assert!(hide_idx.is_some(), "missing HideCui: {:?}", space.effects);
    assert!(commit_idx.unwrap() < hide_idx.unwrap());
    assert!(space.effects.contains(&ControllerEffect::ArmTimer {
        kind: TimerKind::UserdbSave,
        delay_ms: USERDB_SAVE_DELAY_MS,
    }));
    assert!(ctrl.userdb_dirty);

    // Matching Space release is consumed; a second stray release is not.
    assert!(controller::handle_key(&mut ctrl, ic, b' ' as u32, 0, 57, true, false).consumed);
    assert!(!controller::handle_key(&mut ctrl, ic, b' ' as u32, 0, 57, true, false).consumed);
}

#[test]
fn password_and_pin_purposes_bypass_ime_completely() {
    let mut ctrl = test_controller();
    let ic = controller::register_ic(&mut ctrl, FrontendKind::DbusFcitx, true, "wechat");
    controller::focus_in(&mut ctrl, ic);

    let r = controller::handle_key(&mut ctrl, ic, b'n' as u32, 0, 49, false, false);
    assert!(r.consumed);
    assert_eq!(ctrl.panel_owner_ic, Some(ic));

    // Switching to Password must immediately clear composition & hide CUI.
    let effects = controller::set_purpose(&mut ctrl, ic, InputPurpose::Password);
    assert!(effects.contains(&ControllerEffect::HideCui));
    assert_eq!(ctrl.panel_owner_ic, None);

    // Subsequent keys must pass straight through untouched.
    let pass = controller::handle_key(&mut ctrl, ic, b'a' as u32, 0, 30, false, false);
    assert!(!pass.consumed);
    assert!(pass.effects.is_empty());

    // Pin purpose behaves identically.
    controller::set_purpose(&mut ctrl, ic, InputPurpose::Pin);
    assert!(!controller::handle_key(&mut ctrl, ic, b'1' as u32, 0, 2, false, false).consumed);
}

#[test]
fn single_tap_shift_toggles_ascii_and_emits_tray_update() {
    let mut ctrl = test_controller();
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV2, false, "kitty");
    controller::focus_in(&mut ctrl, ic);
    assert!(!controller::tray_snapshot(&ctrl).ascii_mode);

    let down = controller::handle_key(&mut ctrl, ic, XK_SHIFT_L, 0, 42, false, false);
    assert!(down.consumed);
    let up = controller::handle_key(&mut ctrl, ic, XK_SHIFT_L, 0, 42, true, false);
    assert!(up.consumed);
    assert!(controller::tray_snapshot(&ctrl).ascii_mode);
    assert!(up.effects.iter().any(|e| matches!(
        e,
        ControllerEffect::UpdateTray(s) if s.ascii_mode
    )));
    assert!(up.effects.iter().any(|e| matches!(
        e,
        ControllerEffect::ArmTimer {
            kind: TimerKind::HintClear,
            ..
        }
    )));

    // Clear transient hint hides the hint panel.
    let cleared = controller::clear_hint(&mut ctrl);
    assert!(cleared.contains(&ControllerEffect::HideCui));
}

#[test]
fn cursor_rect_and_focus_out_and_destroy_keep_panel_state_clean() {
    let mut ctrl = test_controller();
    let ic1 = controller::register_ic(&mut ctrl, FrontendKind::DbusFcitx, true, "wechat");
    let ic2 = controller::register_ic(&mut ctrl, FrontendKind::Xim, true, "xterm");
    controller::focus_in(&mut ctrl, ic1);

    controller::handle_key(&mut ctrl, ic1, b'x' as u32, 0, 45, false, false);
    assert_eq!(ctrl.panel_owner_ic, Some(ic1));

    let rect = CursorRect {
        x: 320,
        y: 440,
        width: 2,
        height: 22,
        scale_factor: 1.5,
    };
    assert!(controller::has_valid_cursor_rect(rect));
    let moved = controller::set_cursor_rect(&mut ctrl, ic1, rect);
    assert_eq!(moved, vec![ControllerEffect::PresentCui { ic: ic1 }]);

    // Identical cursor rect is a no-op (prevents redundant repaints).
    assert!(controller::set_cursor_rect(&mut ctrl, ic1, rect).is_empty());

    // Switching focus to ic2 hides ic1's panel cleanly.
    let sw = controller::focus_in(&mut ctrl, ic2);
    assert!(sw.contains(&ControllerEffect::HideCui));
    assert_eq!(ctrl.focused_ic, Some(ic2));
    assert_eq!(ctrl.panel_owner_ic, None);

    // Destroy cleans up map entry.
    controller::destroy_ic(&mut ctrl, ic2);
    assert!(!ctrl.ics.contains_key(&ic2));
    assert_eq!(ctrl.focused_ic, None);
}

#[test]
fn tray_toggles_and_candidate_selection_and_esc_cancel() {
    let mut ctrl = test_controller();
    let ic = controller::register_ic(&mut ctrl, FrontendKind::DbusIbus, false, "glfw");
    controller::focus_in(&mut ctrl, ic);

    let fw = controller::toggle_full_width(&mut ctrl);
    assert!(controller::tray_snapshot(&ctrl).full_width);
    assert!(fw
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.full_width)));
    controller::toggle_full_width(&mut ctrl);

    for ch in "xian".bytes() {
        controller::handle_key(&mut ctrl, ic, u32::from(ch), 0, u32::from(ch), false, false);
    }
    // Select second candidate ("先") directly via candidate index.
    let sel = controller::select_candidate(&mut ctrl, 1);
    assert!(sel.iter().any(|e| matches!(
        e,
        ControllerEffect::CommitText { text, .. } if text == "先"
    )));

    // Backspace + Escape clean preedit.
    controller::handle_key(&mut ctrl, ic, b'n' as u32, 0, 49, false, false);
    controller::handle_key(&mut ctrl, ic, b'i' as u32, 0, 23, false, false);
    assert!(controller::handle_key(&mut ctrl, ic, XK_BACKSPACE, 0, 14, false, false).consumed);
    let esc = controller::handle_key(&mut ctrl, ic, XK_ESCAPE, 0, 1, false, false);
    assert!(esc.consumed);
    assert!(esc.effects.contains(&ControllerEffect::HideCui));
}

#[test]
fn toggle_ascii_cli_and_delete_pin_modes_emit_tray_updates() {
    let mut ctrl = test_controller();
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    controller::focus_in(&mut ctrl, ic);

    let toggled = controller::toggle_ascii_mode(&mut ctrl);
    assert!(controller::tray_snapshot(&ctrl).ascii_mode);
    assert!(toggled
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.ascii_mode)));
    controller::toggle_ascii_mode(&mut ctrl);
    assert!(!controller::tray_snapshot(&ctrl).ascii_mode);

    let del = controller::toggle_delete_mode(&mut ctrl);
    assert!(controller::tray_snapshot(&ctrl).delete_mode);
    assert!(del
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.delete_mode)));

    let pin = controller::toggle_pin_mode(&mut ctrl);
    assert!(controller::tray_snapshot(&ctrl).pin_mode);
    assert!(pin
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.pin_mode)));
}

#[test]
fn voice_hotkey_arms_and_disarms_voice_poll_timer_dynamically() {
    let mut cfg = ior_config::Config::default();
    cfg.voice.capture_command = "auto".to_string();
    cfg.voice.live = false;
    cfg.voice.asr.engine = ior_config::AsrEngineMode::Remote;
    cfg.asr.endpoint = "http://127.0.0.1:1/v1/audio/transcriptions".to_string();
    cfg.asr.model = "stub".to_string();
    let engine = engine_state::new_engine_with_voice(
        EngineConfig::default(),
        Dictionary::builtin(),
        None,
        ior_engine::voice::settings::settings_from_config(&cfg),
    );
    let mut ctrl = controller::new_controller(engine);
    ior_engine::voice::set_host_capture(&mut ctrl.engine.voice, true);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "m0-xconsoler");
    controller::focus_in(&mut ctrl, ic);

    // Pressing Ctrl+` starts recording and must immediately arm VoicePoll without needing reload.
    let start = controller::handle_key(
        &mut ctrl,
        ic,
        voice::hotkey::KEY_GRAVE,
        voice::hotkey::MOD_CTRL,
        41,
        false,
        false,
    );
    assert!(start.consumed);
    assert!(
        start.effects.contains(&ControllerEffect::ArmTimer {
            kind: TimerKind::VoicePoll,
            delay_ms: VOICE_POLL_INTERVAL_MS,
        }),
        "expected ArmTimer(VoicePoll), got {:?}",
        start.effects
    );
    assert!(ctrl.voice_poll_armed);

    // Cancelling via Escape returns voice to idle and disarms VoicePoll (zero idle wakeups).
    let cancel = controller::handle_key(&mut ctrl, ic, XK_ESCAPE, 0, 1, false, false);
    assert!(cancel.consumed);
    assert!(
        cancel.effects.contains(&ControllerEffect::DisarmTimer {
            kind: TimerKind::VoicePoll,
        }),
        "expected DisarmTimer(VoicePoll), got {:?}",
        cancel.effects
    );
    assert!(!ctrl.voice_poll_armed);
}

#[test]
fn focus_out_resets_preedit_and_disarms_active_voice_poll() {
    let mut cfg = ior_config::Config::default();
    cfg.voice.capture_command = "auto".to_string();
    cfg.voice.live = false;
    cfg.voice.asr.engine = ior_config::AsrEngineMode::Remote;
    cfg.asr.endpoint = "http://127.0.0.1:1/v1/audio/transcriptions".to_string();
    cfg.asr.model = "stub".to_string();
    let tsv = "ni'hao\t你好\t1000\n";
    let dict = Dictionary::from_tsv(tsv).expect("dict");
    let engine = engine_state::new_engine_with_voice(
        EngineConfig::default(),
        dict,
        None,
        ior_engine::voice::settings::settings_from_config(&cfg),
    );
    let mut ctrl = controller::new_controller(engine);
    ior_engine::voice::set_host_capture(&mut ctrl.engine.voice, true);
    let ic1 = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    let ic2 = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "firefox");
    controller::focus_in(&mut ctrl, ic1);

    // 1) Compose partial pinyin on ic1, then focus_out -> preedit must be cleared,
    //    so focusing ic2 never leaks ic1's stale composition.
    controller::handle_key(&mut ctrl, ic1, b'n' as u32, 0, 49, false, false);
    controller::handle_key(&mut ctrl, ic1, b'i' as u32, 0, 23, false, false);
    assert_eq!(ctrl.panel_owner_ic, Some(ic1));
    assert!(!ctrl.engine.session.raw.is_empty());

    let out = controller::focus_out(&mut ctrl, ic1);
    assert!(out.contains(&ControllerEffect::HideCui));
    assert!(ctrl.engine.session.raw.is_empty());
    assert_eq!(ctrl.panel_owner_ic, None);

    // 2) Active voice recording on ic2 must also be reset & VoicePoll disarmed on focus_out.
    controller::focus_in(&mut ctrl, ic2);
    let start = controller::handle_key(
        &mut ctrl,
        ic2,
        voice::hotkey::KEY_GRAVE,
        voice::hotkey::MOD_CTRL,
        41,
        false,
        false,
    );
    assert!(start.consumed);
    assert!(ctrl.voice_poll_armed);

    let out2 = controller::focus_out(&mut ctrl, ic2);
    assert!(out2.contains(&ControllerEffect::HideCui));
    assert!(out2.contains(&ControllerEffect::DisarmTimer {
        kind: TimerKind::VoicePoll,
    }));
    assert!(!ctrl.voice_poll_armed);
}

#[test]
fn page_next_and_page_prev_navigate_multi_page_candidates() {
    let mut tsv = String::new();
    for i in 0..12 {
        tsv.push_str(&format!("ni\t字{i}\t{}\n", 1000 - i * 10));
    }
    let dict = Dictionary::from_tsv(&tsv).expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::DbusFcitx, true, "wechat");
    controller::focus_in(&mut ctrl, ic);

    controller::handle_key(&mut ctrl, ic, b'n' as u32, 0, 49, false, false);
    controller::handle_key(&mut ctrl, ic, b'i' as u32, 0, 23, false, false);
    assert_eq!(ctrl.engine.session.page, 0);

    let next = controller::page_next(&mut ctrl);
    assert!(next.contains(&ControllerEffect::PresentCui { ic }));
    assert_eq!(ctrl.engine.session.page, 1);

    let prev = controller::page_prev(&mut ctrl);
    assert!(prev.contains(&ControllerEffect::PresentCui { ic }));
    assert_eq!(ctrl.engine.session.page, 0);
}
