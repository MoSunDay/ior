//! Unit tests for Wayland protocol descriptor tables, XKB decoding, and repeat guard.

use std::ffi::CStr;

use voice::hotkey::{MOD_CTRL, MOD_SHIFT};

use crate::controller_types::InputPurpose;
use crate::repeat_guard::{self, RepeatDecision, WaylandRepeatGuard};
use crate::wl_im_proto::{
    self, CONTENT_HINT_HIDDEN_TEXT, CONTENT_PURPOSE_PASSWORD, CONTENT_PURPOSE_V3_PIN,
    ZWLR_LAYER_SHELL_V1_INTERFACE, ZWLR_LAYER_SURFACE_V1_INTERFACE,
    ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE,
    ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE, ZWP_INPUT_METHOD_V1_INTERFACE,
    ZWP_INPUT_METHOD_V2_INTERFACE, ZWP_INPUT_PANEL_SURFACE_V1_INTERFACE,
    ZWP_INPUT_PANEL_V1_INTERFACE, ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE,
    ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE, ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE,
    ZXDG_OUTPUT_MANAGER_V1_INTERFACE, ZXDG_OUTPUT_V1_INTERFACE,
};
use crate::wl_proto::{self, WlInterface};
use crate::xkb;

fn iface_name(iface: &WlInterface) -> &str {
    unsafe { CStr::from_ptr(iface.name).to_str().unwrap() }
}

fn method_sig(iface: &WlInterface, opcode: usize) -> (&str, &str) {
    assert!(opcode < iface.method_count as usize);
    unsafe {
        let m = &*iface.methods.add(opcode);
        (
            CStr::from_ptr(m.name).to_str().unwrap(),
            CStr::from_ptr(m.signature).to_str().unwrap(),
        )
    }
}

fn event_sig(iface: &WlInterface, opcode: usize) -> (&str, &str) {
    assert!(opcode < iface.event_count as usize);
    unsafe {
        let e = &*iface.events.add(opcode);
        (
            CStr::from_ptr(e.name).to_str().unwrap(),
            CStr::from_ptr(e.signature).to_str().unwrap(),
        )
    }
}

#[test]
fn wayland_im_v1_v2_and_overlay_interface_tables_match_wire_spec() {
    // input-method-unstable-v1 (Wayfire/Weston/KWin)
    assert_eq!(
        iface_name(&ZWP_INPUT_METHOD_V1_INTERFACE),
        "zwp_input_method_v1"
    );
    assert_eq!(ZWP_INPUT_METHOD_V1_INTERFACE.event_count, 2);
    assert_eq!(
        event_sig(&ZWP_INPUT_METHOD_V1_INTERFACE, 0),
        ("activate", "n")
    );
    assert_eq!(
        event_sig(&ZWP_INPUT_METHOD_V1_INTERFACE, 1),
        ("deactivate", "o")
    );

    assert_eq!(
        iface_name(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE),
        "zwp_input_method_context_v1"
    );
    assert_eq!(ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE.method_count, 14);
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 0),
        ("destroy", "")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 1),
        ("commit_string", "us")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 2),
        ("preedit_string", "uss")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 8),
        ("keysym", "uuuuu")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 9),
        ("grab_keyboard", "n")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 10),
        ("key", "uuuu")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 11),
        ("modifiers", "uuuuu")
    );
    assert_eq!(
        event_sig(&ZWP_INPUT_METHOD_CONTEXT_V1_INTERFACE, 4),
        ("commit_state", "u")
    );

    assert_eq!(
        iface_name(&ZWP_INPUT_PANEL_V1_INTERFACE),
        "zwp_input_panel_v1"
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_PANEL_V1_INTERFACE, 0),
        ("get_input_panel_surface", "no")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_PANEL_SURFACE_V1_INTERFACE, 1),
        ("set_overlay_panel", "")
    );

    // input-method-unstable-v2 (Sway/Hyprland/wlroots v2)
    assert_eq!(
        iface_name(&ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE),
        "zwp_input_method_manager_v2"
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE, 0),
        ("get_input_method", "on")
    );
    assert_eq!(ZWP_INPUT_METHOD_V2_INTERFACE.method_count, 7);
    assert_eq!(ZWP_INPUT_METHOD_V2_INTERFACE.event_count, 7);
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_V2_INTERFACE, 0),
        ("commit_string", "s")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_V2_INTERFACE, 3),
        ("commit", "u")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_V2_INTERFACE, 4),
        ("get_input_popup_surface", "no")
    );
    assert_eq!(
        method_sig(&ZWP_INPUT_METHOD_V2_INTERFACE, 5),
        ("grab_keyboard", "n")
    );
    assert_eq!(event_sig(&ZWP_INPUT_METHOD_V2_INTERFACE, 5), ("done", ""));
    assert_eq!(
        event_sig(&ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE, 0),
        ("text_input_rectangle", "iiii")
    );
    assert_eq!(
        event_sig(&ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE, 1),
        ("key", "uuuu")
    );

    // virtual-keyboard-v1 & layer-shell-v1
    assert_eq!(
        method_sig(&ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE, 0),
        ("create_virtual_keyboard", "on")
    );
    assert_eq!(
        method_sig(&ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE, 1),
        ("key", "uuu")
    );
    assert_eq!(
        method_sig(&ZWLR_LAYER_SHELL_V1_INTERFACE, 0),
        ("get_layer_surface", "no?ous")
    );
    assert_eq!(
        method_sig(&ZWLR_LAYER_SURFACE_V1_INTERFACE, 6),
        ("ack_configure", "u")
    );
    assert_eq!(
        iface_name(&ZXDG_OUTPUT_MANAGER_V1_INTERFACE),
        "zxdg_output_manager_v1"
    );
    assert_eq!(
        method_sig(&ZXDG_OUTPUT_MANAGER_V1_INTERFACE, 1),
        ("get_xdg_output", "no")
    );
    assert_eq!(iface_name(&ZXDG_OUTPUT_V1_INTERFACE), "zxdg_output_v1");
    assert_eq!(
        event_sig(&ZXDG_OUTPUT_V1_INTERFACE, 1),
        ("logical_size", "ii")
    );
    assert!((wl_proto::wl_fixed_to_f32(256 * 12 + 128) - 12.5).abs() < 1e-4);
}

#[test]
fn content_type_purpose_mapping_distinguishes_v1_date_from_v3_pin() {
    assert_eq!(
        wl_im_proto::content_type_v1_to_purpose(0, CONTENT_PURPOSE_PASSWORD),
        InputPurpose::Password
    );
    assert_eq!(
        wl_im_proto::content_type_v1_to_purpose(CONTENT_HINT_HIDDEN_TEXT, 0),
        InputPurpose::Password
    );
    // In v1, purpose 9 is `date` (must stay Normal).
    assert_eq!(
        wl_im_proto::content_type_v1_to_purpose(0, 9),
        InputPurpose::Normal
    );
    // In v2/v3, purpose 9 is `pin`.
    assert_eq!(
        wl_im_proto::content_type_v2_to_purpose(0, CONTENT_PURPOSE_V3_PIN),
        InputPurpose::Pin
    );
    assert_eq!(
        wl_im_proto::content_type_v2_to_purpose(0, CONTENT_PURPOSE_PASSWORD),
        InputPurpose::Password
    );
}

#[test]
fn xkb_us_keymap_decodes_keysyms_modifiers_and_repeats() {
    let mut rt = xkb::new_us_xkb().expect("libxkbcommon US keymap");
    assert!(!xkb::keymap_bytes(&rt).is_empty());

    // evdev 30 = KEY_A, 28 = KEY_ENTER, 1 = KEY_ESC, 42 = KEY_LEFTSHIFT, 37 = KEY_K
    let (sym_a, mods_a) = xkb::key_to_sym_and_mods(&rt, 30);
    assert_eq!(sym_a, b'a' as u32);
    assert_eq!(mods_a, 0);
    assert!(xkb::key_repeats(&rt, 30));
    assert!(!xkb::key_repeats(&rt, 42)); // Shift must not auto-repeat

    // Shift depressed -> 'A' + MOD_SHIFT
    let shift_bit = xkb::xkb_mod_bit(&rt, MOD_SHIFT);
    assert_ne!(shift_bit, 0);
    xkb::update_mask(&mut rt, shift_bit, 0, 0, 0);
    let (sym_upper_a, mods_upper) = xkb::key_to_sym_and_mods(&rt, 30);
    assert_eq!(sym_upper_a, b'A' as u32);
    assert_eq!(mods_upper, MOD_SHIFT);

    // Ctrl depressed -> 'k' + MOD_CTRL
    let ctrl_bit = xkb::xkb_mod_bit(&rt, MOD_CTRL);
    xkb::update_mask(&mut rt, ctrl_bit, 0, 0, 0);
    let (sym_k, mods_ctrl) = xkb::key_to_sym_and_mods(&rt, 37);
    assert_eq!(sym_k, b'k' as u32);
    assert_eq!(mods_ctrl, MOD_CTRL);

    // Reload from serialized keymap bytes roundtrip
    let km = xkb::keymap_bytes(&rt).to_vec();
    xkb::load_keymap_from_bytes(&mut rt, &km).expect("reload from bytes");
    let (sym_enter, _) = xkb::key_to_sym_and_mods(&rt, 28);
    assert_eq!(sym_enter, 0xFF0D);
    let (sym_esc, _) = xkb::key_to_sym_and_mods(&rt, 1);
    assert_eq!(sym_esc, 0xFF1B);
}

#[test]
fn repeat_guard_drops_pending_io_and_post_stall_and_catchup_storms() {
    let mut g = WaylandRepeatGuard::default();
    repeat_guard::record_key_press_start(&mut g, 30, 1_000_000);
    repeat_guard::record_key_press_end(&mut g, 30, 1_005_000);

    // Too soon after press (< 100ms) -> DropStale
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_050_000, false),
        RepeatDecision::DropStale
    );
    // Healthy 50ms heartbeats keep stall detector clear while holding key.
    repeat_guard::record_repeat_heartbeat(&mut g, 1_055_000);
    repeat_guard::record_repeat_heartbeat(&mut g, 1_105_000);
    repeat_guard::record_repeat_heartbeat(&mut g, 1_155_000);
    // Pending socket I/O -> DropStale + 30ms grace
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_200_000, true),
        RepeatDecision::DropStale
    );
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_215_000, false),
        RepeatDecision::DropStale
    );
    // After grace + heartbeat, normal repeat is allowed; sub-12ms storm dropped
    repeat_guard::record_repeat_heartbeat(&mut g, 1_240_000);
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_260_000, false),
        RepeatDecision::Allow
    );
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_265_000, false),
        RepeatDecision::DropStale
    );
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_285_000, false),
        RepeatDecision::Allow
    );
    // Main-loop stall >= 150ms triggers 80ms post-stall grace
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_500_000, false),
        RepeatDecision::DropStale
    );
    assert_eq!(
        repeat_guard::evaluate_wayland_repeat(&mut g, 30, 1_590_000, false),
        RepeatDecision::Allow
    );
    assert!(repeat_guard::record_key_release(&mut g, 30));
    assert!(!g.active);
}
