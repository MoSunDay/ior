use super::*;
use std::ffi::{CStr, CString};

fn text(ptr: *const c_char) -> String {
    assert!(!ptr.is_null());
    // SAFETY: pointers come from engine CString buffers or static EMPTY_NUL.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn type_keys(engine: *mut IorEngine, keysyms: &[u32]) {
    for ks in keysyms {
        assert_eq!(unsafe { ior_engine_process_key(engine, *ks) }, 1);
    }
}

fn candidate_text(engine: *mut IorEngine, index: u32) -> String {
    text(unsafe { ior_engine_candidate(engine, index) })
}

const NIHAO: [u32; 5] = [0x6E, 0x69, 0x68, 0x61, 0x6F];

fn test_engine() -> *mut IorEngine {
    let engine = engine_state::new_engine_with(
        engine_core::config::EngineConfig::default(),
        engine_core::dict::Dictionary::builtin(),
    );
    Box::into_raw(Box::new(engine))
}

#[test]
fn abi_version_is_three() {
    assert_eq!(ior_engine_abi_version(), 3);
}

#[test]
fn full_flow_nihao() {
    let engine = test_engine();
    assert!(!engine.is_null());
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "");

    type_keys(engine, &NIHAO);
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "ni'hao");
    let count = unsafe { ior_engine_candidate_count(engine) };
    assert!((1..=10).contains(&count));
    assert_eq!(text(unsafe { ior_engine_candidate(engine, 0) }), "你好");

    assert_eq!(unsafe { ior_engine_process_key(engine, 0x20) }, 2);
    assert_eq!(text(unsafe { ior_engine_take_commit(engine) }), "你好");
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "");
    assert_eq!(text(unsafe { ior_engine_take_commit(engine) }), "");
    assert_eq!(unsafe { ior_engine_candidate_count(engine) }, 0);

    unsafe { ior_engine_free(engine) };
}

#[test]
fn partial_input_exposes_prefix_candidates() {
    let engine = test_engine();
    type_keys(engine, &[0x6E]);
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "n");
    assert!(unsafe { ior_engine_candidate_count(engine) } >= 1);
    unsafe { ior_engine_free(engine) };

    let engine = test_engine();
    type_keys(engine, &[0x6E, 0x69, 0x68]);
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "nih");
    assert!(unsafe { ior_engine_candidate_count(engine) } >= 1);
    assert_eq!(candidate_text(engine, 0), "你好");
    unsafe { ior_engine_free(engine) };
}

#[test]
fn digit_select_commits() {
    let engine = test_engine();
    type_keys(engine, &[0x6E, 0x69]);
    assert!(unsafe { ior_engine_candidate_count(engine) } >= 2);
    assert_eq!(unsafe { ior_engine_process_key(engine, 0x32) }, 2);
    let commit = text(unsafe { ior_engine_take_commit(engine) });
    assert!(!commit.is_empty());
    assert!(!commit.contains(char::REPLACEMENT_CHARACTER));
    unsafe { ior_engine_free(engine) };
}

#[test]
fn backspace_and_escape_edit() {
    let engine = test_engine();
    type_keys(engine, &NIHAO);
    assert_eq!(unsafe { ior_engine_process_key(engine, 0xFF08) }, 1);
    let after_bs = text(unsafe { ior_engine_preedit(engine) });
    assert!(after_bs.len() < "ni'hao".len());
    assert!(after_bs.starts_with("ni'ha"));

    assert_eq!(unsafe { ior_engine_process_key(engine, 0xFF1B) }, 1);
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "");
    unsafe { ior_engine_free(engine) };
}

#[test]
fn forward_and_unknown_keysyms() {
    let engine = test_engine();
    assert_eq!(unsafe { ior_engine_process_key(engine, 0x41) }, 0);
    assert_eq!(unsafe { ior_engine_process_key(engine, 0xFF51) }, 0);
    type_keys(engine, &NIHAO);
    assert_eq!(unsafe { ior_engine_process_key(engine, 0xFF51) }, 0);
    unsafe { ior_engine_free(engine) };
}

#[test]
fn shift_keysym_toggles_mode_and_commits_like_enter() {
    let engine = test_engine();
    type_keys(engine, &NIHAO);
    assert_eq!(unsafe { ior_engine_ascii_mode(engine) }, 0);
    assert_eq!(unsafe { ior_engine_process_key(engine, XK_SHIFT_L) }, 2);
    let raw: String = NIHAO.iter().map(|&k| k as u8 as char).collect();
    assert_eq!(text(unsafe { ior_engine_take_commit(engine) }), raw);
    assert_eq!(unsafe { ior_engine_ascii_mode(engine) }, 1);
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "");
    assert_eq!(unsafe { ior_engine_process_key(engine, 0x6E) }, 0);
    assert_eq!(unsafe { ior_engine_process_key(engine, 0x2C) }, 0);
    assert_eq!(unsafe { ior_engine_process_key(engine, XK_SHIFT_R) }, 1);
    assert_eq!(unsafe { ior_engine_ascii_mode(engine) }, 0);
    unsafe { ior_engine_free(engine) };
}

#[test]
fn select_leaves_no_stale_commit_for_the_next_toggle() {
    let engine = test_engine();
    type_keys(engine, &NIHAO);
    let picked = text(unsafe { ior_engine_select(engine, 0) });
    assert!(!picked.is_empty());
    assert_eq!(unsafe { ior_engine_process_key(engine, XK_SHIFT_L) }, 1);
    assert_eq!(text(unsafe { ior_engine_take_commit(engine) }), "");
    assert_eq!(unsafe { ior_engine_ascii_mode(engine) }, 1);
    unsafe { ior_engine_free(engine) };
}

#[test]
fn page_keysyms_and_page_info() {
    let engine = test_engine();
    assert_eq!(unsafe { ior_engine_page_info(engine) }, 0);
    assert_eq!(unsafe { ior_engine_page_next(engine) }, 0);
    type_keys(engine, &[0x73, 0x68, 0x69]);
    assert_eq!(unsafe { ior_engine_page_info(engine) }, (1 << 16) | 1);
    assert_eq!(unsafe { ior_engine_candidate_count(engine) }, 4);
    assert_eq!(unsafe { ior_engine_process_key(engine, XK_PAGE_DOWN) }, 1);
    assert_eq!(unsafe { ior_engine_page_info(engine) }, (1 << 16) | 1);
    assert_eq!(unsafe { ior_engine_process_key(engine, XK_PAGE_UP) }, 1);
    assert_eq!(unsafe { ior_engine_page_info(engine) }, (1 << 16) | 1);
    unsafe { ior_engine_free(engine) };
}

#[test]
fn select_commits_page_local_index() {
    let engine = test_engine();
    type_keys(engine, &[0x73, 0x68, 0x69]);
    let expected = candidate_text(engine, 1);
    assert_eq!(text(unsafe { ior_engine_select(engine, 1) }), expected);
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "");
    type_keys(engine, &[0x73, 0x68, 0x69]);
    assert_eq!(text(unsafe { ior_engine_select(engine, 9) }), "");
    assert_eq!(text(unsafe { ior_engine_preedit(engine) }), "shi");
    unsafe { ior_engine_free(engine) };
}

#[test]
fn set_ascii_mode_round_trip() {
    let engine = test_engine();
    type_keys(engine, &[0x6E, 0x69]);
    assert_eq!(unsafe { ior_engine_set_ascii_mode(engine, 1) }, 1);
    assert_eq!(text(unsafe { ior_engine_take_commit(engine) }), "ni");
    assert_eq!(unsafe { ior_engine_set_ascii_mode(engine, 1) }, 1);
    assert_eq!(text(unsafe { ior_engine_take_commit(engine) }), "");
    assert_eq!(unsafe { ior_engine_set_ascii_mode(engine, 0) }, 0);
    assert_eq!(unsafe { ior_engine_ascii_mode(engine) }, 0);
    unsafe { ior_engine_free(engine) };
}

#[test]
fn keypad_digits_map_to_ascii() {
    assert_eq!(keysym_to_char(0xFFB1), Some('1'));
    assert_eq!(keysym_to_char(0xFFB9), Some('9'));
    assert_eq!(keysym_to_char(0xFFB0), Some('0'));
    assert_eq!(keysym_to_char(0xFFBA), None);
    assert_eq!(keysym_to_char(0xFF0D), Some('\n'));
    assert_eq!(keysym_to_char(0xFF8D), Some('\n'));
    assert_eq!(keysym_to_char(0x30), Some('0'));
    assert_eq!(keysym_to_char(0x41), Some('A'));
    assert_eq!(keysym_to_char(0xFF52), None);
}

#[test]
fn null_engine_is_safe() {
    assert_eq!(
        unsafe { ior_engine_process_key(std::ptr::null_mut(), 0x6E) },
        -1
    );
    assert_eq!(text(unsafe { ior_engine_preedit(std::ptr::null()) }), "");
    assert_eq!(unsafe { ior_engine_candidate_count(std::ptr::null()) }, 0);
    assert!(unsafe { ior_engine_candidate(std::ptr::null(), 0) }.is_null());
    assert_eq!(
        text(unsafe { ior_engine_take_commit(std::ptr::null_mut()) }),
        ""
    );
    assert_eq!(unsafe { ior_engine_page_next(std::ptr::null_mut()) }, 0);
    assert_eq!(unsafe { ior_engine_page_prev(std::ptr::null_mut()) }, 0);
    assert_eq!(unsafe { ior_engine_page_info(std::ptr::null()) }, 0);
    assert_eq!(
        unsafe { ior_engine_page_key_direction(std::ptr::null(), 0xFF55) },
        0
    );
    assert_eq!(
        text(unsafe { ior_engine_select(std::ptr::null_mut(), 0) }),
        ""
    );
    assert_eq!(unsafe { ior_engine_ascii_mode(std::ptr::null()) }, 0);
    assert_eq!(
        unsafe { ior_engine_set_ascii_mode(std::ptr::null_mut(), 1) },
        0
    );
    let path = CString::new("/tmp/ior-null-path").expect("path");
    assert_eq!(
        unsafe { ior_engine_userdb_save(std::ptr::null_mut(), path.as_ptr()) },
        -1
    );
    assert_eq!(
        unsafe { ior_engine_userdb_load(std::ptr::null_mut(), path.as_ptr()) },
        -1
    );
    assert_eq!(
        unsafe { ior_engine_userdb_decay(std::ptr::null_mut(), 1, 1) },
        -1
    );
    unsafe { ior_engine_reset(std::ptr::null_mut()) };
    unsafe { ior_engine_free(std::ptr::null_mut()) };
}
