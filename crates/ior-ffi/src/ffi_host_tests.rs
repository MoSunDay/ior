use super::*;
use crate::ffi::{ior_engine_candidate_count, ior_engine_free};
use crate::host_state::{
    ACT_COMMIT, ACT_CONSUMED, ACT_HINT_TIMER, ACT_SAVE_USERDB, ACT_UPDATE_UI, ACT_WIDTH_CHANGED,
};
use crate::keysym::XK_SHIFT_L;
use std::ffi::CString;

fn text(ptr: *const c_char) -> String {
    assert!(!ptr.is_null());
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn host_ffi_null_safety() {
    unsafe {
        assert_eq!(ior_host_load_default_userdb(std::ptr::null_mut()), -1);
        assert_eq!(ior_host_save_default_userdb(std::ptr::null()), -1);
        assert_eq!(ior_host_key_event(std::ptr::null_mut(), 0x61, 0, 0, 0), 0);
        assert_eq!(ior_host_select_candidate(std::ptr::null_mut(), 0), 0);
        assert_eq!(ior_host_toggle_full_width(std::ptr::null_mut()), 0);
        assert_eq!(ior_host_toggle_delete_mode(std::ptr::null_mut()), 0);
        assert_eq!(ior_host_reset(std::ptr::null_mut()), 0);
        assert_eq!(ior_host_poll_voice(std::ptr::null_mut()), 0);
        assert_eq!(ior_host_clear_hint(std::ptr::null_mut()), 0);
        assert_eq!(ior_host_dismiss_voice_error(std::ptr::null_mut()), 0);
        assert_eq!(text(ior_host_take_commit(std::ptr::null_mut())), "");
        assert_eq!(text(ior_host_panel_preedit(std::ptr::null())), "");
        assert_eq!(text(ior_host_panel_aux(std::ptr::null())), "");
        assert_eq!(ior_host_panel_visible(std::ptr::null()), 0);
        assert_eq!(ior_host_panel_candidates_visible(std::ptr::null()), 0);
        assert_eq!(ior_host_hint_duration_ms(std::ptr::null()), 0);
        assert_eq!(ior_host_delete_mode(std::ptr::null()), 0);
        ior_host_voice_set_host_capture(std::ptr::null_mut(), 1);
        assert_eq!(ior_host_voice_uses_host_capture(std::ptr::null()), 0);
        assert_eq!(
            ior_host_voice_push_pcm(std::ptr::null(), std::ptr::null(), 0),
            0
        );
        ior_host_voice_host_capture_eof(std::ptr::null(), std::ptr::null());
        assert_eq!(ior_host_voice_sample_rate(std::ptr::null()), 16_000);
    }
}

#[test]
fn new_with_dirs_loads_config_and_persists_default_userdb() {
    let dir = std::env::temp_dir().join(format!("ior-ffi-dirs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join("config.toml"),
        "[engine]\npage_size = 6\n[voice]\nsample_rate = 16000\n",
    )
    .expect("write config");
    let c_dir = CString::new(dir.to_string_lossy().as_bytes()).expect("cstr");

    unsafe {
        let engine = ior_engine_new_with_dirs(c_dir.as_ptr(), c_dir.as_ptr(), std::ptr::null());
        assert!(!engine.is_null());
        assert_eq!(
            ior_host_load_default_userdb(engine),
            1,
            "cold start missing userdb"
        );
        assert_eq!(ior_host_voice_sample_rate(engine), 16_000);

        // Type `ni` and select first candidate -> commits and learns.
        assert_ne!(
            ior_host_key_event(engine, b'n' as u32, 0, 0, 0) & ACT_CONSUMED,
            0
        );
        assert_ne!(
            ior_host_key_event(engine, b'i' as u32, 0, 0, 0) & ACT_CONSUMED,
            0
        );
        assert_eq!(ior_host_panel_visible(engine), 1);
        assert_eq!(ior_host_panel_candidates_visible(engine), 1);
        assert!(ior_engine_candidate_count(engine) >= 1);

        let sel = ior_host_select_candidate(engine, 0);
        assert_ne!(sel & (ACT_COMMIT | ACT_SAVE_USERDB), 0);
        assert!(!text(ior_host_take_commit(engine)).is_empty());
        assert_eq!(text(ior_host_take_commit(engine)), "", "one-shot commit");
        assert_eq!(ior_host_save_default_userdb(engine), 0);
        assert!(dir.join("userdb.tsv").is_file());

        // Shift tap + full-width toggle round-trip through FFI.
        ior_host_key_event(engine, XK_SHIFT_L, 0, 0, 0);
        let sh = ior_host_key_event(engine, XK_SHIFT_L, 0, 1, 0);
        assert_ne!(sh & (ACT_CONSUMED | ACT_HINT_TIMER | ACT_UPDATE_UI), 0);
        assert_eq!(text(ior_host_panel_aux(engine)), "English");
        assert_eq!(ior_host_hint_duration_ms(engine), 1_000);
        assert_ne!(ior_host_clear_hint(engine) & ACT_UPDATE_UI, 0);

        let w = ior_host_toggle_full_width(engine);
        assert_ne!(w & ACT_WIDTH_CHANGED, 0);
        assert_eq!(text(ior_host_panel_aux(engine)), "Full-width");

        ior_engine_free(engine);

        // Second engine reloads persisted userdb.
        let engine2 = ior_engine_new_with_dirs(c_dir.as_ptr(), c_dir.as_ptr(), std::ptr::null());
        assert_eq!(ior_host_load_default_userdb(engine2), 0);
        ior_engine_free(engine2);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
