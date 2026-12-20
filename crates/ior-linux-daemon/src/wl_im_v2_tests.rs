//! Unit tests for `wl_im_v2` and `wl_vkey` (`input-method-v2` double-buffering,
//! `wl_display_sync` atomic serial-race retry, password/PIN bypass, and virtual
//! keyboard orphan key-release suppression).

use std::ptr;

use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;

use crate::controller;
use crate::controller_types::{ControllerEffect, FrontendKind, InputPurpose};
use crate::wl_im_proto::{
    self, CONTENT_HINT_HIDDEN_TEXT, CONTENT_PURPOSE_PASSWORD, CONTENT_PURPOSE_V3_PIN,
};
use crate::wl_im_v2::{self, ImV2Event, InFlightCommit, SyncDoneAction, MAX_COMMIT_RETRIES};
use crate::wl_proto::{WL_KEYBOARD_KEY_STATE_PRESSED, WL_KEYBOARD_KEY_STATE_RELEASED};
use crate::wl_vkey;

#[test]
fn im_v2_double_buffered_done_advances_serial_and_tracks_purpose() {
    let mut st = wl_im_v2::new_im_v2();
    assert!(!st.active);
    assert_eq!(st.serial, 0);
    assert!(wl_im_v2::im_v2_proxy(&st).is_null());

    // Staging pending activate + PIN purpose has no effect until `done`.
    st.pending.active = true;
    st.pending.purpose = wl_im_proto::content_type_v2_to_purpose(0, CONTENT_PURPOSE_V3_PIN);
    assert!(!st.active);
    assert_eq!(st.purpose, InputPurpose::Normal);

    wl_im_v2::apply_done(&mut st);
    assert!(st.active);
    assert_eq!(st.serial, 1);
    assert_eq!(st.purpose, InputPurpose::Pin);
    assert_eq!(
        wl_im_v2::drain_events(&mut st),
        vec![
            ImV2Event::Activated,
            ImV2Event::PurposeChanged(InputPurpose::Pin),
        ]
    );

    // Subsequent done while active changes purpose back to Normal and bumps serial.
    st.pending.purpose = InputPurpose::Normal;
    wl_im_v2::apply_done(&mut st);
    assert_eq!(st.serial, 2);
    assert_eq!(st.purpose, InputPurpose::Normal);
    assert_eq!(
        wl_im_v2::drain_events(&mut st),
        vec![
            ImV2Event::PurposeChanged(InputPurpose::Normal),
            ImV2Event::StateCommitted { serial: 2 },
        ]
    );

    // Deactivate + done clears active, held_key, commit_queue, and emits events.
    st.commit_queue.push_back("stale".to_string());
    st.pending.active = false;
    wl_im_v2::apply_done(&mut st);
    assert!(!st.active);
    assert_eq!(st.serial, 3);
    assert!(st.commit_queue.is_empty());
    assert_eq!(
        wl_im_v2::drain_events(&mut st),
        vec![ImV2Event::DisarmRepeatTimer, ImV2Event::Deactivated]
    );
}

#[test]
fn im_v2_sync_serial_race_retries_up_to_limit_without_duplicates() {
    let mut st = wl_im_v2::new_im_v2();
    st.pending.active = true;
    wl_im_v2::apply_done(&mut st); // serial = 1
    let _ = wl_im_v2::drain_events(&mut st);

    // Same serial -> compositor accepted commit; move on to queued chunk or Idle.
    let ok_done = InFlightCommit {
        sync_cb: ptr::null_mut(),
        chunk: "你好".to_string(),
        serial_at_send: 1,
        retries: 0,
        retry_eligible: true,
    };
    assert_eq!(
        wl_im_v2::evaluate_sync_done(&mut st, ok_done),
        SyncDoneAction::Idle
    );

    // Compositor sent `done` before our sync returned -> serial advanced to 2 -> retry!
    wl_im_v2::apply_done(&mut st); // serial = 2
    let raced = InFlightCommit {
        sync_cb: ptr::null_mut(),
        chunk: "世界".to_string(),
        serial_at_send: 1,
        retries: 0,
        retry_eligible: true,
    };
    assert_eq!(
        wl_im_v2::evaluate_sync_done(&mut st, raced),
        SyncDoneAction::Retry {
            chunk: "世界".to_string(),
            next_retries: 1,
        }
    );

    // Flush error (retry_eligible = false) must NEVER retry to prevent duplicates.
    let flush_split = InFlightCommit {
        sync_cb: ptr::null_mut(),
        chunk: "世界".to_string(),
        serial_at_send: 1,
        retries: 0,
        retry_eligible: false,
    };
    assert_eq!(
        wl_im_v2::evaluate_sync_done(&mut st, flush_split),
        SyncDoneAction::Idle
    );

    // Hit MAX_COMMIT_RETRIES (3) -> stop retrying and dispatch next queued chunk.
    st.commit_queue.push_back("下一段".to_string());
    let exhausted = InFlightCommit {
        sync_cb: ptr::null_mut(),
        chunk: "世界".to_string(),
        serial_at_send: 1,
        retries: MAX_COMMIT_RETRIES,
        retry_eligible: true,
    };
    assert_eq!(
        wl_im_v2::evaluate_sync_done(&mut st, exhausted),
        SyncDoneAction::DispatchNext
    );
}

#[test]
fn im_v2_utf8_chunking_preserves_multibyte_boundaries() {
    let text = "你好世界测试"; // 6 CJK chars * 3 bytes = 18 bytes
    let (a, b) = wl_im_v2::split_utf8_chunk(text, 7);
    assert_eq!(a, "你好");
    assert_eq!(b, "世界测试");
    // Limit smaller than a single 3-byte codepoint still makes forward progress.
    let (c, d) = wl_im_v2::split_utf8_chunk("你a", 2);
    assert_eq!(c, "你");
    assert_eq!(d, "a");
}

#[test]
fn im_v2_password_bypass_and_vkey_orphan_release_filter() {
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("valid dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV2, false, "kitty");
    let _ = controller::focus_in(&mut ctrl, ic);

    let mut st = wl_im_v2::new_im_v2();
    st.pending.active = true;
    st.pending.purpose =
        wl_im_proto::content_type_v2_to_purpose(CONTENT_HINT_HIDDEN_TEXT, CONTENT_PURPOSE_PASSWORD);
    wl_im_v2::apply_done(&mut st);
    let _ = controller::set_purpose(&mut ctrl, ic, st.purpose);
    let _ = wl_im_v2::drain_events(&mut st);

    wl_im_v2::handle_grab_key(
        &mut st,
        5,
        300,
        30,
        WL_KEYBOARD_KEY_STATE_PRESSED,
        3_000_000,
    );
    let key_ev = wl_im_v2::drain_events(&mut st)
        .into_iter()
        .find(|e| matches!(e, ImV2Event::Key { .. }))
        .expect("key event");
    if let ImV2Event::Key {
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

    // Virtual keyboard orphan key-release suppression:
    let mut vk = wl_vkey::new_virtual_keyboard();
    assert!(!wl_vkey::send_key(&mut vk, 100, 30, false)); // unbound is safe noop
    assert!(!wl_vkey::send_modifiers(&vk, 1, 0, 0, 0));

    // Consumed keycode 30 ('a') press -> matching release must be suppressed once.
    wl_vkey::record_consumed_press(&mut vk, 30);
    assert!(!wl_vkey::should_forward_key(&mut vk, 30, true));
    // Subsequent unconsumed press/release for keycode 30 passes through normally.
    assert!(wl_vkey::should_forward_key(&mut vk, 30, false));
    assert!(wl_vkey::should_forward_key(&mut vk, 30, true));
    // Unrelated keycode 31 release is unaffected.
    wl_vkey::record_consumed_press(&mut vk, 30);
    assert!(wl_vkey::should_forward_key(&mut vk, 31, true));
    wl_vkey::clear_suppressed(&mut vk);
    assert!(wl_vkey::should_forward_key(&mut vk, 30, true));

    // Release event on grab_key disarms held repeat cleanly.
    wl_im_v2::handle_grab_key(
        &mut st,
        6,
        350,
        30,
        WL_KEYBOARD_KEY_STATE_RELEASED,
        3_050_000,
    );
    assert!(st.held_key.is_none());
}
