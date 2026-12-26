//! End-to-end simulation tests for `wl_session` + `wl_session_route` + `controller`.
//!
//! Covers registry v1/v2 negotiation & fallback, `nihao + Space -> 你好`,
//! `xian + 2 -> 先`, single-tap `Shift` ASCII toggle, password/PIN bypass,
//! voice hotkey toggle + Esc cancel, Backspace/Esc cancel, repeat ticks, and
//! zero orphan key-release guarantees across both v1 and v2 frontends.

use ::voice::hotkey::{KEY_GRAVE, MOD_CTRL, MOD_SHIFT};
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_config::Config;
use ior_engine::engine_state;
use ior_engine::keysym::{XK_BACKSPACE, XK_ESCAPE, XK_SHIFT_L};
use ior_engine::voice::{self, settings};

use crate::controller;
use crate::controller_types::{ControllerEffect, DaemonController, InputPurpose};
use crate::repeat_guard;
use crate::wl_im_v1::{self, ImV1Event};
use crate::wl_im_v2::{self, ImV2Event};
use crate::wl_proto::{WL_KEYBOARD_KEY_STATE_PRESSED, WL_KEYBOARD_KEY_STATE_RELEASED};
use crate::wl_session::{self, SessionOut, WlImMode, WlSession};
use crate::wl_session_route;

fn test_controller() -> DaemonController {
    let tsv = "ni'hao\t你好\t1000\nni'hao\t逆号\t100\nxian\t现\t900\nxian\t先\t800\n";
    let dict = Dictionary::from_tsv(tsv).expect("valid test dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    controller::new_controller(engine)
}

fn push_v1_tap(
    sess: &mut WlSession,
    ctrl: &mut DaemonController,
    keycode: u32,
    sym: u32,
    mods: u32,
) -> Vec<SessionOut> {
    let mut all = Vec::new();
    for is_release in [false, true] {
        sess.im_v1.events.push_back(ImV1Event::Key {
            serial: 1,
            time: 100,
            keycode,
            sym,
            mods,
            is_release,
            is_repeat: false,
        });
        all.extend(wl_session_route::pump_im_events(sess, ctrl));
    }
    all
}

fn push_v2_tap(
    sess: &mut WlSession,
    ctrl: &mut DaemonController,
    keycode: u32,
    sym: u32,
    mods: u32,
) -> Vec<SessionOut> {
    let mut all = Vec::new();
    for is_release in [false, true] {
        sess.im_v2.events.push_back(ImV2Event::Key {
            serial: 1,
            time: 200,
            keycode,
            sym,
            mods,
            is_release,
            is_repeat: false,
        });
        all.extend(wl_session_route::pump_im_events(sess, ctrl));
    }
    all
}

#[test]
fn registry_negotiates_v2_first_with_v1_fallback_and_output_metrics() {
    assert_eq!(
        wl_session::negotiate_im_mode(true, true, true),
        WlImMode::V2
    );
    assert_eq!(
        wl_session::negotiate_im_mode(true, true, false),
        WlImMode::V1
    );
    assert_eq!(
        wl_session::negotiate_im_mode(false, true, true),
        WlImMode::V1
    );
    assert_eq!(
        wl_session::negotiate_im_mode(false, false, true),
        WlImMode::None
    );

    let mut sess = wl_session::new_mock_session(WlImMode::V2);
    assert_eq!(wl_session::primary_output_metrics(&sess), (1440, 960, 2));
    assert_eq!(wl_session::output_exact_scale(&sess.outputs[0]), 0.0);
    // Once zxdg_output_v1::logical_size arrives (2880x1920 @ 1.5x -> 1920x1280),
    // exact fractional scale and logical dimensions match 1.5x (normal and rotated).
    sess.outputs[0].logical_width = 1920;
    sess.outputs[0].logical_height = 1280;
    assert!((wl_session::output_exact_scale(&sess.outputs[0]) - 1.5).abs() < 1e-4);
    assert_eq!(wl_session::primary_output_metrics(&sess), (1920, 1280, 2));
    sess.outputs[0].logical_width = 1280;
    sess.outputs[0].logical_height = 1920;
    assert!((wl_session::output_exact_scale(&sess.outputs[0]) - 1.5).abs() < 1e-4);
    sess.globals.im_v1_name = Some(7);
    let mut ctrl = test_controller();
    sess.im_v2.events.push_back(ImV2Event::Activated);
    let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
    assert!(sess.active_ic.is_some());

    // Compositor sends `unavailable` on v2 -> automatically falls back to v1!
    sess.im_v2.events.push_back(ImV2Event::Unavailable);
    let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
    assert_eq!(sess.mode, WlImMode::V1);
    assert!(sess.active_ic.is_none());
}

#[test]
fn wl_v1_e2e_compose_candidate_shift_password_voice_and_cancel() {
    let mut ctrl = test_controller();
    let mut cfg = Config::default();
    cfg.voice.enabled = true;
    cfg.voice.hotkey = "ctrl+grave".to_string();
    let mut vs = settings::settings_from_config_with(&cfg, |_| Err("offline".into()));
    vs.asr.clear();
    voice::reload_settings(&mut ctrl.engine.voice, vs);

    let mut sess = wl_session::new_mock_session(WlImMode::V1);
    sess.im_v1.events.push_back(ImV1Event::Activated);
    let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);

    // 1) `nihao + Space -> 你好` with ZERO forwarded keys or orphan releases.
    let mut outs = Vec::new();
    for (idx, ch) in "nihao".bytes().enumerate() {
        outs.extend(push_v1_tap(
            &mut sess,
            &mut ctrl,
            10 + idx as u32,
            u32::from(ch),
            0,
        ));
    }
    outs.extend(push_v1_tap(&mut sess, &mut ctrl, 57, b' ' as u32, 0));
    assert!(outs.contains(&SessionOut::Committed("你好".to_string())));
    assert!(outs
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));

    // 2) `xian + 2 -> 先` (2nd candidate selection) with zero orphan releases.
    let mut cand_outs = Vec::new();
    for (idx, ch) in "xian".bytes().enumerate() {
        cand_outs.extend(push_v1_tap(
            &mut sess,
            &mut ctrl,
            20 + idx as u32,
            u32::from(ch),
            0,
        ));
    }
    cand_outs.extend(push_v1_tap(&mut sess, &mut ctrl, 3, b'2' as u32, 0));
    assert!(cand_outs.contains(&SessionOut::Committed("先".to_string())));
    assert!(cand_outs
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));

    // 3) Backspace & Esc cancel clear composition without leaking releases.
    let mut cancel_outs = Vec::new();
    cancel_outs.extend(push_v1_tap(&mut sess, &mut ctrl, 49, b'n' as u32, 0));
    cancel_outs.extend(push_v1_tap(&mut sess, &mut ctrl, 23, b'i' as u32, 0));
    cancel_outs.extend(push_v1_tap(&mut sess, &mut ctrl, 14, XK_BACKSPACE, 0));
    cancel_outs.extend(push_v1_tap(&mut sess, &mut ctrl, 1, XK_ESCAPE, 0));
    assert!(cancel_outs
        .iter()
        .any(|o| matches!(o, SessionOut::Effect(ControllerEffect::HideCui))));
    assert!(cancel_outs
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));

    // 4) Single-tap Shift toggles to ASCII mode so subsequent 'a' forwards both press & release.
    let _ = push_v1_tap(&mut sess, &mut ctrl, 42, XK_SHIFT_L, 0);
    assert!(engine_state::ascii_mode(&ctrl.engine));
    let ascii_a = push_v1_tap(&mut sess, &mut ctrl, 30, b'a' as u32, 0);
    assert_eq!(
        ascii_a,
        vec![
            SessionOut::ForwardedKey {
                keycode: 30,
                sym: b'a' as u32,
                is_release: false
            },
            SessionOut::ForwardedKey {
                keycode: 30,
                sym: b'a' as u32,
                is_release: true
            },
        ]
    );
    // Toggle back to Chinese mode.
    let _ = push_v1_tap(&mut sess, &mut ctrl, 42, XK_SHIFT_L, 0);
    assert!(!engine_state::ascii_mode(&ctrl.engine));

    // 5) Voice hotkey (Ctrl+grave) activates voice pipeline (consumed, zero orphan release)
    //    and Esc cancels back to IDLE cleanly.
    let hk_outs = push_v1_tap(&mut sess, &mut ctrl, 41, KEY_GRAVE, MOD_CTRL);
    assert!(hk_outs
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));
    assert_ne!(voice::phase(&ctrl.engine.voice), voice::STATE_IDLE);
    let esc_voice = push_v1_tap(&mut sess, &mut ctrl, 1, XK_ESCAPE, 0);
    assert!(esc_voice
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));
    assert_eq!(voice::phase(&ctrl.engine.voice), voice::STATE_IDLE);

    // 6) Password content_type bypasses IME completely and forwards press & release.
    sess.im_v1
        .events
        .push_back(ImV1Event::PurposeChanged(InputPurpose::Password));
    let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
    let pw_outs = push_v1_tap(&mut sess, &mut ctrl, 30, b'a' as u32, 0);
    assert_eq!(pw_outs.len(), 2);
    assert!(matches!(
        pw_outs[0],
        SessionOut::ForwardedKey {
            keycode: 30,
            is_release: false,
            ..
        }
    ));
    assert!(matches!(
        pw_outs[1],
        SessionOut::ForwardedKey {
            keycode: 30,
            is_release: true,
            ..
        }
    ));
}

#[test]
fn wl_v2_e2e_compose_zero_orphan_release_and_repeat_timer() {
    let mut ctrl = test_controller();
    let mut sess = wl_session::new_mock_session(WlImMode::V2);
    sess.im_v2.pending.active = true;
    wl_im_v2::apply_done(&mut sess.im_v2);
    let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);

    // `nihao + Space -> 你好` on v2 with zero leaked releases and clean vkey filter.
    let mut outs = Vec::new();
    for (idx, ch) in "nihao".bytes().enumerate() {
        outs.extend(push_v2_tap(
            &mut sess,
            &mut ctrl,
            10 + idx as u32,
            u32::from(ch),
            0,
        ));
    }
    outs.extend(push_v2_tap(&mut sess, &mut ctrl, 57, b' ' as u32, 0));
    assert!(outs.contains(&SessionOut::Committed("你好".to_string())));
    assert!(outs
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));
    assert!(sess.vkey.suppressed_keys.is_empty());

    // Switch to ASCII mode and verify software repeat forwards repeated 'a' via vkey.
    let _ = push_v2_tap(&mut sess, &mut ctrl, 42, XK_SHIFT_L, 0);
    wl_im_v2::handle_grab_key(
        &mut sess.im_v2,
        10,
        100,
        30,
        WL_KEYBOARD_KEY_STATE_PRESSED,
        1_000_000,
    );
    let down_outs = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
    assert!(down_outs.contains(&SessionOut::ArmRepeatMs(400)));

    repeat_guard::record_repeat_heartbeat(&mut sess.im_v2.repeat_guard, 1_050_000);
    // Premature repeat (< 100ms after press) is dropped by repeat_guard.
    let early = wl_session_route::on_repeat_timer(&mut sess, &mut ctrl, 1_080_000, false);
    assert!(early
        .iter()
        .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));

    // After 100ms threshold with steady heartbeats, repeat forwards via vkey.
    repeat_guard::record_repeat_heartbeat(&mut sess.im_v2.repeat_guard, 1_100_000);
    let rep_outs = wl_session_route::on_repeat_timer(&mut sess, &mut ctrl, 1_140_000, false);
    assert!(rep_outs.contains(&SessionOut::ForwardedKey {
        keycode: 30,
        sym: b'a' as u32,
        is_release: false,
    }));
    assert!(rep_outs.contains(&SessionOut::ArmRepeatMs(40)));

    // Release disarms repeat timer cleanly.
    wl_im_v2::handle_grab_key(
        &mut sess.im_v2,
        11,
        180,
        30,
        WL_KEYBOARD_KEY_STATE_RELEASED,
        1_100_000,
    );
    let up_outs = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
    assert!(up_outs.contains(&SessionOut::DisarmRepeat));
    let _ = wl_im_v1::repeat_period_ms(25);
}

#[test]
fn shift_combos_question_mark_and_uppercase_forward_without_toggling_ascii() {
    let mut ctrl = test_controller();
    let mut sess = wl_session::new_mock_session(WlImMode::V1);
    sess.im_v1.events.push_back(ImV1Event::Activated);
    let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);

    for (keycode, sym) in [(53u32, b'?' as u32), (2, b'!' as u32), (30, b'A' as u32)] {
        sess.im_v1.events.push_back(ImV1Event::Key {
            serial: 1,
            time: 100,
            keycode: 42,
            sym: XK_SHIFT_L,
            mods: 0,
            is_release: false,
            is_repeat: false,
        });
        let shift_down = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
        assert!(shift_down
            .iter()
            .all(|o| !matches!(o, SessionOut::ForwardedKey { .. })));

        let key_outs = push_v1_tap(&mut sess, &mut ctrl, keycode, sym, MOD_SHIFT);
        assert_eq!(
            key_outs,
            vec![
                SessionOut::ForwardedKey {
                    keycode,
                    sym,
                    is_release: false,
                },
                SessionOut::ForwardedKey {
                    keycode,
                    sym,
                    is_release: true,
                },
            ]
        );

        sess.im_v1.events.push_back(ImV1Event::Key {
            serial: 2,
            time: 110,
            keycode: 42,
            sym: XK_SHIFT_L,
            mods: MOD_SHIFT,
            is_release: true,
            is_repeat: false,
        });
        let _ = wl_session_route::pump_im_events(&mut sess, &mut ctrl);
        assert!(
            !engine_state::ascii_mode(&ctrl.engine),
            "Shift combo must not toggle Chinese/English mode"
        );
    }
}
