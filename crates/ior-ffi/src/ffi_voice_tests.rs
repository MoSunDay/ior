use super::*;
use crate::engine_state;
use ::voice::hotkey::{KEY_GRAVE, MOD_CTRL};
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use std::ffi::CStr;

fn hermetic_engine() -> IorEngine {
    engine_state::new_engine_with(EngineConfig::default(), Dictionary::builtin())
}

fn text(ptr: *const c_char) -> String {
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn null_engine_is_safe() {
    assert_eq!(
        unsafe { ior_engine_voice_hotkey_keysym(std::ptr::null()) },
        0
    );
    assert_eq!(unsafe { ior_engine_voice_hotkey_mods(std::ptr::null()) }, 0);
    assert_eq!(
        text(unsafe { ior_engine_voice_hotkey_name(std::ptr::null()) }),
        ""
    );
    assert_eq!(unsafe { ior_engine_voice_state(std::ptr::null()) }, 0);
    assert_eq!(
        unsafe { ior_engine_voice_start(std::ptr::null_mut(), std::ptr::null(), 0) },
        0
    );
    assert_eq!(unsafe { ior_engine_voice_finish(std::ptr::null_mut()) }, 0);
    assert_eq!(unsafe { ior_engine_voice_cancel(std::ptr::null_mut()) }, 0);
    assert_eq!(unsafe { ior_engine_voice_poll(std::ptr::null_mut()) }, 0);
    assert_eq!(
        text(unsafe { ior_engine_voice_take_text(std::ptr::null_mut()) }),
        ""
    );
    assert_eq!(
        text(unsafe { ior_engine_voice_partial_text(std::ptr::null()) }),
        ""
    );
    assert_eq!(
        text(unsafe { ior_engine_voice_transcript_text(std::ptr::null()) }),
        ""
    );
    assert_eq!(
        text(unsafe { ior_engine_voice_last_error(std::ptr::null()) }),
        ""
    );
}

#[test]
fn idle_engine_reports_empty_channels() {
    let mut engine = hermetic_engine();
    unsafe {
        assert_eq!(ior_engine_voice_state(&engine), voice::STATE_IDLE);
        assert_eq!(ior_engine_voice_poll(&mut engine), 0);
        assert_eq!(ior_engine_voice_finish(&mut engine), voice::STATE_IDLE);
        assert_eq!(ior_engine_voice_cancel(&mut engine), voice::STATE_IDLE);
        assert_eq!(text(ior_engine_voice_take_text(&mut engine)), "");
        assert_eq!(text(ior_engine_voice_partial_text(&engine)), "");
        assert_eq!(text(ior_engine_voice_transcript_text(&engine)), "");
        assert_eq!(text(ior_engine_voice_last_error(&engine)), "");
    }
}

#[test]
fn hotkey_uses_x11_grave_and_fcitx_ctrl_bit() {
    let engine = hermetic_engine();
    assert_eq!(
        unsafe { ior_engine_voice_hotkey_keysym(&engine) },
        KEY_GRAVE
    );
    assert_eq!(unsafe { ior_engine_voice_hotkey_mods(&engine) }, MOD_CTRL);
    assert_eq!(
        text(unsafe { ior_engine_voice_hotkey_name(&engine) }),
        "ctrl+`"
    );
}

#[test]
fn start_finish_cancel_walk_the_session_states() {
    let mut engine = engine_state::new_engine();
    let state = unsafe { ior_engine_voice_start(&mut engine, std::ptr::null(), 0) };
    assert_eq!(state, voice::STATE_RECORDING);
    let state = unsafe { ior_engine_voice_cancel(&mut engine) };
    assert_eq!(state, voice::STATE_IDLE);
    assert_eq!(unsafe { ior_engine_voice_poll(&mut engine) }, 0);
    assert_eq!(text(unsafe { ior_engine_voice_take_text(&mut engine) }), "");
    assert_eq!(
        unsafe { ior_engine_voice_finish(&mut engine) },
        voice::STATE_IDLE
    );
}

fn hermetic_voice_engine() -> IorEngine {
    let mut config = ior_config::Config::default();
    config.voice.capture_command = "cat /dev/null".to_string();
    config.asr.endpoint = "http://127.0.0.1:1/v1/audio/transcriptions".to_string();
    config.asr.timeout_ms = 500;
    config.voice.asr.engine = ior_config::AsrEngineMode::Remote;
    config.llm.enabled = false;
    let settings = voice::settings::settings_from_config(&config);
    engine_state::new_engine_with_voice(
        EngineConfig::default(),
        Dictionary::builtin(),
        None,
        settings,
    )
}

#[test]
fn finish_moves_recording_to_finalizing() {
    let mut engine = hermetic_voice_engine();
    unsafe {
        assert_eq!(
            ior_engine_voice_start(&mut engine, std::ptr::null(), 0),
            voice::STATE_RECORDING
        );
        assert_eq!(
            ior_engine_voice_finish(&mut engine),
            voice::STATE_FINALIZING
        );
        assert_eq!(ior_engine_voice_state(&engine), voice::STATE_FINALIZING);
        assert_eq!(
            ior_engine_voice_start(&mut engine, std::ptr::null(), 0),
            voice::STATE_FINALIZING
        );
        for _ in 0..400 {
            let ready = ior_engine_voice_poll(&mut engine);
            if ready != 0 || ior_engine_voice_state(&engine) == voice::STATE_ERROR {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(ior_engine_voice_state(&engine), voice::STATE_ERROR);
        assert!(!text(ior_engine_voice_last_error(&engine)).is_empty());
        assert_eq!(ior_engine_voice_cancel(&mut engine), voice::STATE_IDLE);
        assert_eq!(text(ior_engine_voice_last_error(&engine)), "");
    }
}
