//! Voice-input C ABI (ABI v3). Mirrors the declarations in
//! `cpp/ioraddon.h`; see that header and [`crate::ffi`] for the shared
//! contract (null tolerance, string lifetimes, single-thread use).
//!
//! ```c
//! uint32_t ior_engine_voice_hotkey_keysym(const IorEngineC*);
//! uint32_t ior_engine_voice_hotkey_mods(const IorEngineC*);
//! const char* ior_engine_voice_hotkey_name(const IorEngineC*);
//! uint32_t ior_engine_voice_state(const IorEngineC*);
//! uint32_t ior_engine_voice_start(IorEngineC*, const char* surrounding, uint32_t cursor);
//! uint32_t ior_engine_voice_finish(IorEngineC*);
//! uint32_t ior_engine_voice_cancel(IorEngineC*);
//! uint32_t ior_engine_voice_poll(IorEngineC*);
//! const char* ior_engine_voice_partial_text(const IorEngineC*);
//! const char* ior_engine_voice_transcript_text(const IorEngineC*);
//! const char* ior_engine_voice_take_text(IorEngineC*);
//! const char* ior_engine_voice_last_error(const IorEngineC*);
//! ```
//!
//! The hotkey is a toggle: one press starts a recording, the next press
//! finishes it. `hotkey_*` return the parsed `voice.hotkey` (`(0, 0)`
//! keysym/mods when voice input is disabled or the hotkey spec is dead
//! — a keysym of 0 never matches a real key). State codes: 0 idle,
//! 1 recording, 2 finalizing, 3 error. `start` is the first press:
//! idle -> recording (capture + live transcript/answer preview); a
//! press while recording/finalizing is a no-op here (the C++ shell
//! routes the second press to `finish` and a press while finalizing to
//! `cancel`), a press in the error state dismisses it and starts fresh.
//! `surrounding`/`cursor` are ignored (kept for ABI compatibility):
//! cursor context no longer enters the prompt.
//! `finish` is the second press: recording -> finalizing, then the
//! worker's one final ASR round — polished by the LLM only when
//! `ior_engine_voice_polish` armed it — leaves the text for
//! `take_text`. `cancel` (Escape, focus loss) aborts the session
//! without committing. `poll` returns 1 exactly once per finished
//! session, then `take_text` hands out the text one-shot (a second call
//! returns ""; UTF-8, NUL-terminated, valid until the next `ior_*`
//! call). While recording,
//! `partial_text` is the current best answer (empty unless polish is
//! armed; the panel preedit) and
//! `transcript_text` the raw transcript (the aux line); both are
//! display-only and are replaced wholesale on every live round.

use std::ffi::c_char;

use crate::engine_state::IorEngine;
use crate::voice;

/// Permanently valid empty C string (null engines, no transcript).
static EMPTY_NUL: &[u8] = b"\0";

pub(crate) fn as_ref<'a>(ptr: *const IorEngine) -> Option<&'a IorEngine> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: callers pass null or a live pointer from ior_engine_new,
        // same contract as crate::ffi.
        Some(unsafe { &*ptr })
    }
}

pub(crate) fn as_mut<'a>(ptr: *mut IorEngine) -> Option<&'a mut IorEngine> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: same as as_ref plus exclusive access, guaranteed by the
        // single-threaded fcitx5 main loop.
        Some(unsafe { &mut *ptr })
    }
}

pub(crate) fn empty_ptr() -> *const c_char {
    EMPTY_NUL.as_ptr().cast()
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_hotkey_keysym(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::hotkey(&e.voice).0)
}

/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_hotkey_mods(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::hotkey(&e.voice).1)
}

/// Configured hotkey as text (e.g. `ctrl+\``) for UI hints.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_hotkey_name(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => engine.voice.settings.hotkey_label.as_ptr(),
        None => empty_ptr(),
    }
}

/// Current state: 0 idle, 1 recording, 2 finalizing, 3 error.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_state(engine: *const IorEngine) -> u32 {
    as_ref(engine).map_or(0, |e| voice::phase(&e.voice))
}

/// First hotkey press: starts capture and one recording session.
/// `surrounding`/`cursor` are ignored (ABI compatibility). Returns the
/// new state.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`;
/// `surrounding` is not read.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_start(
    engine: *mut IorEngine,
    surrounding: *const c_char,
    cursor: u32,
) -> u32 {
    let _ = surrounding; // ignored: no cursor context in the prompt
    as_mut(engine).map_or(voice::STATE_IDLE, |e| {
        voice::start(&mut e.voice, None, cursor)
    })
}

/// Second hotkey press: stops capture and starts the final ASR round
/// (polished only when armed). No-op outside recording. Returns the new
/// state.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_finish(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(voice::STATE_IDLE, |e| voice::finish(&mut e.voice))
}

/// Escape / focus loss: aborts the session, nothing is committed.
/// Returns the new state (also dismisses a stale error).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_cancel(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(voice::STATE_IDLE, |e| voice::cancel(&mut e.voice))
}

/// 1 when a session's final text is ready (then call `take_text`), else 0.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_poll(engine: *mut IorEngine) -> u32 {
    as_mut(engine).map_or(0, |e| voice::poll(&mut e.voice))
}

/// Takes the finished text, one-shot: the first call after `poll`
/// returned 1 hands it out, later calls return "" until the next final
/// result (never null).
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_take_text(engine: *mut IorEngine) -> *const c_char {
    match as_mut(engine) {
        Some(engine) => voice::take_text(&mut engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// Current best answer, the panel preedit ("" when none; never null).
/// Display-only — the committed text comes from `take_text` after `poll`.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_partial_text(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::answer_text(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// Current raw transcript, the panel aux line ("" when none; never null).
/// Display-only.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_transcript_text(
    engine: *const IorEngine,
) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::transcript_text(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

/// Last failure summary ("" when none; never null). Non-empty exactly
/// while the state is 3, plus a disabled-runtime start attempt (recorded
/// without entering the error state). Valid until the next `ior_*`
/// call, like every returned string.
///
/// # Safety
///
/// `engine` must be null or a live pointer from `ior_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ior_engine_voice_last_error(engine: *const IorEngine) -> *const c_char {
    match as_ref(engine) {
        Some(engine) => voice::last_error(&engine.voice).as_ptr().cast(),
        None => empty_ptr(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_state;
    use ::voice::hotkey::{KEY_GRAVE, MOD_CTRL};
    use engine_core::config::EngineConfig;
    use engine_core::dict::Dictionary;
    use std::ffi::CStr;

    /// Host-config-independent engine: tests must not read the developer's
    /// `~/.config/fcitx5/ior/config.toml`.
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
        // SAFETY: every function documents null tolerance.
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
        // SAFETY: engine comes from new_engine_with (same thread).
        unsafe {
            assert_eq!(ior_engine_voice_state(&engine), voice::STATE_IDLE);
            assert_eq!(ior_engine_voice_poll(&mut engine), 0);
            assert_eq!(ior_engine_voice_finish(&mut engine), voice::STATE_IDLE);
            assert_eq!(
                ior_engine_voice_cancel(&mut engine),
                voice::STATE_IDLE,
                "cancel outside a session only clears stale errors"
            );
            assert_eq!(text(ior_engine_voice_take_text(&mut engine)), "");
            assert_eq!(text(ior_engine_voice_partial_text(&engine)), "");
            assert_eq!(text(ior_engine_voice_transcript_text(&engine)), "");
            assert_eq!(text(ior_engine_voice_last_error(&engine)), "");
        }
    }

    #[test]
    fn hotkey_uses_x11_grave_and_fcitx_ctrl_bit() {
        let engine = hermetic_engine();
        // SAFETY: engine comes from new_engine_with (same thread).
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
        // SAFETY: engine comes from new_engine (same thread).
        let state = unsafe { ior_engine_voice_start(&mut engine, std::ptr::null(), 0) };
        assert_eq!(state, voice::STATE_RECORDING);
        let state = unsafe { ior_engine_voice_cancel(&mut engine) };
        assert_eq!(state, voice::STATE_IDLE);
        assert_eq!(unsafe { ior_engine_voice_poll(&mut engine) }, 0);
        assert_eq!(text(unsafe { ior_engine_voice_take_text(&mut engine) }), "");
        assert_eq!(
            unsafe { ior_engine_voice_finish(&mut engine) },
            voice::STATE_IDLE,
            "a late release after cancel must not finalize anything"
        );
    }

    /// Engine whose voice runtime cannot touch the network or a real
    /// recorder: `cat /dev/null` captures nothing and the remote ASR
    /// endpoint is a closed local port.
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
        // SAFETY: engine comes from new_engine_with_voice (same thread).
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
            // A press while finalizing is swallowed by the C++ shell; the
            // engine-side no-op keeps the pending result intact.
            assert_eq!(
                ior_engine_voice_start(&mut engine, std::ptr::null(), 0),
                voice::STATE_FINALIZING
            );
            // Let the worker settle (no audio -> error), then drain.
            let mut ready;
            for _ in 0..400 {
                ready = ior_engine_voice_poll(&mut engine);
                if ready != 0 || ior_engine_voice_state(&engine) == voice::STATE_ERROR {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(
                ior_engine_voice_state(&engine),
                voice::STATE_ERROR,
                "cat /dev/null captures nothing; the session must fail loudly"
            );
            assert!(!text(ior_engine_voice_last_error(&engine)).is_empty());
            assert_eq!(
                ior_engine_voice_cancel(&mut engine),
                voice::STATE_IDLE,
                "cancel also clears a settled session"
            );
            assert_eq!(text(ior_engine_voice_last_error(&engine)), "");
        }
    }
}
