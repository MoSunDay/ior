//! Display buffers and pure event-transition reducers for [`super::OpencoderRuntime`].

use std::ffi::CString;

use super::signals::OcEvent;
use super::{
    STATE_ERROR, STATE_IDLE, STATE_LISTENING, STATE_RUNNING, STATE_SPEAKING, STATE_TRANSCRIBING,
};

/// C-string display snapshot owned by [`super::OpencoderRuntime`].
pub struct OcView {
    pub phase: u32,
    pub session_open: bool,
    pub speaking: bool,
    pub duplex_enabled: bool,
    pub tts_playing: bool,
    pub turn_count: u32,
    pub queued_count: u32,
    pub barge_in_count: u32,
    pub session_id: CString,
    pub live_transcript: CString,
    pub command: CString,
    pub output: CString,
    pub progress: CString,
    pub tts_text: CString,
    pub aec_mode: CString,
    pub last_error: CString,
}

pub fn new_view() -> OcView {
    OcView {
        phase: STATE_IDLE,
        session_open: false,
        speaking: false,
        duplex_enabled: false,
        tts_playing: false,
        turn_count: 0,
        queued_count: 0,
        barge_in_count: 0,
        session_id: empty_cstring(),
        live_transcript: empty_cstring(),
        command: empty_cstring(),
        output: empty_cstring(),
        progress: empty_cstring(),
        tts_text: empty_cstring(),
        aec_mode: empty_cstring(),
        last_error: empty_cstring(),
    }
}

pub fn clear_view(view: &mut OcView) {
    view.speaking = false;
    view.duplex_enabled = false;
    view.tts_playing = false;
    view.turn_count = 0;
    view.queued_count = 0;
    view.barge_in_count = 0;
    view.session_id = empty_cstring();
    view.live_transcript = empty_cstring();
    view.command = empty_cstring();
    view.output = empty_cstring();
    view.progress = empty_cstring();
    view.tts_text = empty_cstring();
    view.aec_mode = empty_cstring();
    view.last_error = empty_cstring();
}

/// Applies one non-fatal worker event to `view`; returns `true` if UI changed.
pub fn apply_event(view: &mut OcView, ev: OcEvent) -> bool {
    match ev {
        OcEvent::AecReady(mode) => {
            view.aec_mode = to_cstring(&mode);
            true
        }
        OcEvent::Speaking(flag) => {
            let prev = view.speaking;
            view.speaking = flag;
            if flag {
                view.live_transcript = empty_cstring();
                if view.phase == STATE_ERROR && view.session_open {
                    view.last_error = empty_cstring();
                    view.phase = STATE_LISTENING;
                }
            }
            prev != flag || flag
        }
        OcEvent::LiveTranscript(text) => {
            view.live_transcript = to_cstring(&text);
            true
        }
        OcEvent::QueuedChanged(n) => {
            let prev = view.queued_count;
            view.queued_count = n;
            prev != n
        }
        OcEvent::Transcribing { queued } => {
            view.queued_count = queued;
            view.last_error = empty_cstring();
            view.phase = STATE_TRANSCRIBING;
            true
        }
        OcEvent::Running {
            turn,
            command,
            queued,
        } => {
            view.turn_count = turn;
            view.queued_count = queued;
            view.command = to_cstring(&command);
            view.live_transcript = empty_cstring();
            view.output = empty_cstring();
            view.progress = empty_cstring();
            view.tts_text = empty_cstring();
            view.tts_playing = false;
            view.last_error = empty_cstring();
            view.phase = STATE_RUNNING;
            true
        }
        OcEvent::Steering { command } => {
            view.output = empty_cstring();
            view.tts_text = empty_cstring();
            view.tts_playing = false;
            view.progress = to_cstring(&format!("强制补充(steer)：{command}"));
            view.last_error = empty_cstring();
            view.phase = STATE_RUNNING;
            true
        }
        OcEvent::RunProgress(prog) => {
            view.progress = to_cstring(&prog);
            true
        }
        OcEvent::RunOutput(text) => {
            view.output = to_cstring(&text);
            true
        }
        OcEvent::TtsSpeaking { active, text } => {
            let prev_playing = view.tts_playing;
            view.tts_playing = active;
            if active {
                view.tts_text = to_cstring(&text);
                if view.phase == STATE_LISTENING {
                    view.phase = STATE_SPEAKING;
                }
                true
            } else {
                view.tts_text = empty_cstring();
                if view.phase == STATE_SPEAKING {
                    view.phase = STATE_LISTENING;
                }
                prev_playing || view.phase == STATE_LISTENING
            }
        }
        OcEvent::BargeIn { count } => {
            view.barge_in_count = count;
            view.tts_playing = false;
            view.tts_text = empty_cstring();
            if view.phase == STATE_SPEAKING {
                view.phase = STATE_LISTENING;
            }
            true
        }
        OcEvent::TurnDone {
            turn,
            session_id,
            command,
            reply,
        } => {
            view.turn_count = turn;
            if !session_id.is_empty() {
                view.session_id = to_cstring(&session_id);
            }
            view.command = to_cstring(&command);
            view.output = to_cstring(&reply);
            view.progress = empty_cstring();
            view.last_error = empty_cstring();
            view.phase = if view.tts_playing {
                STATE_SPEAKING
            } else {
                STATE_LISTENING
            };
            true
        }
        OcEvent::TurnCancelled => {
            view.progress = empty_cstring();
            view.tts_playing = false;
            view.tts_text = empty_cstring();
            view.last_error = empty_cstring();
            view.output = to_cstring("已中断当前指令，继续监听…");
            view.phase = STATE_LISTENING;
            true
        }
        OcEvent::TurnError {
            turn,
            command,
            error,
        } => {
            view.turn_count = turn;
            if !command.is_empty() {
                view.command = to_cstring(&command);
            }
            view.progress = empty_cstring();
            view.tts_playing = false;
            view.tts_text = empty_cstring();
            view.last_error = to_cstring(&error);
            view.phase = STATE_ERROR;
            true
        }
        OcEvent::IdleListening => {
            if view.session_open {
                view.phase = if view.tts_playing {
                    STATE_SPEAKING
                } else {
                    STATE_LISTENING
                };
                return true;
            }
            false
        }
        OcEvent::FatalError(_) => false,
    }
}

pub fn to_cstring(text: &str) -> CString {
    CString::new(text).unwrap_or_else(|_| {
        let cleaned: String = text.chars().filter(|c| *c != '\0').collect();
        CString::new(cleaned).expect("NUL bytes removed")
    })
}

pub fn empty_cstring() -> CString {
    CString::new("").expect("empty CString")
}

pub fn session_id(view: &OcView) -> &str {
    view.session_id.to_str().unwrap_or("")
}

pub fn live_transcript(view: &OcView) -> &str {
    view.live_transcript.to_str().unwrap_or("")
}

pub fn command_text(view: &OcView) -> &str {
    view.command.to_str().unwrap_or("")
}

pub fn output_text(view: &OcView) -> &str {
    let out = view.output.to_str().unwrap_or("");
    if !out.is_empty() {
        out
    } else {
        view.progress.to_str().unwrap_or("")
    }
}

pub fn tts_text(view: &OcView) -> &str {
    view.tts_text.to_str().unwrap_or("")
}

pub fn aec_mode(view: &OcView) -> &str {
    view.aec_mode.to_str().unwrap_or("")
}

pub fn last_error(view: &OcView) -> &str {
    view.last_error.to_str().unwrap_or("")
}

/// Applies a fatal error transition to `view` (closes session, keeps message).
pub fn mark_fatal_error(view: &mut OcView, msg: &str) {
    view.session_open = false;
    view.speaking = false;
    view.tts_playing = false;
    view.queued_count = 0;
    view.tts_text = empty_cstring();
    view.last_error = to_cstring(msg);
    view.phase = STATE_ERROR;
}

/// Resets in-progress turn buffers on `Esc` while keeping `session_id` & session open.
pub fn reset_turn_view(view: &mut OcView) {
    view.speaking = false;
    view.tts_playing = false;
    view.queued_count = 0;
    view.live_transcript = empty_cstring();
    view.progress = empty_cstring();
    view.tts_text = empty_cstring();
    view.last_error = empty_cstring();
    view.phase = STATE_LISTENING;
}
