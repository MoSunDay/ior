//! Unit tests for `wl_im_v1` (`zwp_input_method_v1` key grab, repeat, and inactive guards).

use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;

use crate::controller;
use crate::controller_types::{ControllerEffect, FrontendKind, InputPurpose};
use crate::repeat_guard;
use crate::wl_im_proto::{self, CONTENT_HINT_HIDDEN_TEXT, CONTENT_PURPOSE_PASSWORD};
use crate::wl_im_v1::{self, ImV1Event, MODIFIERS_MAP_V1};
use crate::wl_proto::{WL_KEYBOARD_KEY_STATE_PRESSED, WL_KEYBOARD_KEY_STATE_RELEASED};
use voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};

#[test]
fn im_v1_inactive_requests_are_safe_noops() {
    let st = wl_im_v1::new_im_v1();
    assert!(!st.active);
    assert!(!wl_im_v1::commit_string(&st, "你好"));
    assert!(!wl_im_v1::clear_preedit(&st));
    assert!(!wl_im_v1::forward_key(&st, 1, 10, 30, false));
    assert!(!wl_im_v1::send_modifiers_map(&st));
    assert!(!wl_im_v1::send_keysym(&st, 10, b'a' as u32, false, 0));
    assert_eq!(wl_im_v1::repeat_period_ms(0), 0);
    assert_eq!(wl_im_v1::repeat_period_ms(25), 40);
    assert_eq!(wl_im_v1::repeat_period_ms(200), 12); // clamped to 12ms floor
}

#[test]
fn im_v1_grab_key_arms_repeat_for_letters_and_skips_modifiers() {
    let mut st = wl_im_v1::new_im_v1();
    st.active = true;
    st.repeat_rate = 25;
    st.repeat_delay_ms = 350;

    // Pressing Shift (evdev 42) must NOT arm repeat timer.
    wl_im_v1::handle_grab_key(
        &mut st,
        1,
        100,
        42,
        WL_KEYBOARD_KEY_STATE_PRESSED,
        1_000_000,
    );
    assert!(st.held_key.is_none());
    let shift_evs = wl_im_v1::drain_events(&mut st);
    assert_eq!(shift_evs.len(), 1);
    assert!(matches!(
        shift_evs[0],
        ImV1Event::Key {
            keycode: 42,
            sym: 0xFFE1,
            is_release: false,
            is_repeat: false,
            ..
        }
    ));

    // Pressing 'a' (evdev 30) arms repeat timer at 350ms and emits Key event.
    wl_im_v1::handle_grab_key(
        &mut st,
        2,
        110,
        30,
        WL_KEYBOARD_KEY_STATE_PRESSED,
        1_010_000,
    );
    assert!(st.held_key.is_some());
    let a_evs = wl_im_v1::drain_events(&mut st);
    assert_eq!(a_evs.len(), 2);
    assert_eq!(a_evs[0], ImV1Event::ArmRepeatTimerMs(350));
    assert!(matches!(
        a_evs[1],
        ImV1Event::Key {
            keycode: 30,
            sym: 0x61,
            is_release: false,
            is_repeat: false,
            ..
        }
    ));

    // Repeat tick while pending I/O -> DropStale (no event emitted, reschedules).
    repeat_guard::record_repeat_heartbeat(&mut st.repeat_guard, 1_060_000);
    repeat_guard::record_repeat_heartbeat(&mut st.repeat_guard, 1_110_000);
    let (dropped, next_ms) = wl_im_v1::on_repeat_tick(&mut st, 1_150_000, true);
    assert!(dropped.is_none());
    assert!(next_ms.is_some());

    // After 30ms pending-IO grace with steady heartbeat -> Allow synthetic repeat!
    repeat_guard::record_repeat_heartbeat(&mut st.repeat_guard, 1_175_000);
    let (allowed, period) = wl_im_v1::on_repeat_tick(&mut st, 1_195_000, false);
    assert_eq!(period, Some(40));
    assert!(matches!(
        allowed,
        Some(ImV1Event::Key {
            keycode: 30,
            sym: 0x61,
            is_release: false,
            is_repeat: true,
            ..
        })
    ));

    // Releasing 'a' disarms repeat timer and emits release event.
    wl_im_v1::handle_grab_key(
        &mut st,
        3,
        200,
        30,
        WL_KEYBOARD_KEY_STATE_RELEASED,
        1_210_000,
    );
    assert!(st.held_key.is_none());
    let rel_evs = wl_im_v1::drain_events(&mut st);
    assert_eq!(rel_evs[0], ImV1Event::DisarmRepeatTimer);
    assert!(matches!(
        rel_evs[1],
        ImV1Event::Key {
            keycode: 30,
            is_release: true,
            is_repeat: false,
            ..
        }
    ));
}

#[test]
fn im_v1_modifiers_map_password_bypass_and_teardown() {
    let entries: Vec<&[u8]> = MODIFIERS_MAP_V1
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        entries,
        vec![
            &b"Shift"[..],
            &b"Lock"[..],
            &b"Control"[..],
            &b"Mod1"[..],
            &b"Mod2"[..],
            &b"Mod3"[..],
            &b"Mod4"[..],
            &b"Mod5"[..]
        ]
    );
    assert_eq!(1u32 << 0, MOD_SHIFT);
    assert_eq!(1u32 << 2, MOD_CTRL);
    assert_eq!(1u32 << 3, MOD_ALT);
    assert_eq!(1u32 << 6, MOD_SUPER);

    // Simulate v1 password content_type -> controller must bypass IME completely.
    let mut st = wl_im_v1::new_im_v1();
    st.active = true;
    st.purpose = wl_im_proto::content_type_v1_to_purpose(0, CONTENT_PURPOSE_PASSWORD);
    assert_eq!(st.purpose, InputPurpose::Password);
    assert_eq!(
        wl_im_proto::content_type_v1_to_purpose(CONTENT_HINT_HIDDEN_TEXT, 0),
        InputPurpose::Password
    );

    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("valid dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    let _ = controller::focus_in(&mut ctrl, ic);
    let _ = controller::set_purpose(&mut ctrl, ic, st.purpose);
    wl_im_v1::handle_grab_key(
        &mut st,
        10,
        500,
        30,
        WL_KEYBOARD_KEY_STATE_PRESSED,
        2_000_000,
    );
    let key_ev = wl_im_v1::drain_events(&mut st)
        .into_iter()
        .find(|e| matches!(e, ImV1Event::Key { .. }))
        .expect("key event");
    if let ImV1Event::Key {
        sym,
        mods,
        keycode,
        is_release,
        is_repeat,
        ..
    } = key_ev
    {
        let out = controller::handle_key(&mut ctrl, ic, sym, mods, keycode, is_release, is_repeat);
        assert!(!out.consumed);
        assert!(out
            .effects
            .iter()
            .all(|e| !matches!(e, ControllerEffect::CommitText { .. })));
    }

    // Teardown resets active, held_key, and purpose cleanly.
    wl_im_v1::teardown_context(&mut st);
    assert!(!st.active);
    assert!(st.held_key.is_none());
    assert_eq!(st.purpose, InputPurpose::Normal);
}
