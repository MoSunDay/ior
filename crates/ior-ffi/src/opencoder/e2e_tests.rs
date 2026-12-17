//! Hermetic end-to-end session, context, focus-survival, Enter/Esc, and
//! Ctrl+K cancellation tests for the OpenCoder voice-control runtime.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use engine_core::dict::Dictionary;
use voice::hotkey::MOD_CTRL;

use super::tests::{temp_dir, write_exec_script};
use crate::engine_state;
use crate::host_keys;
use crate::host_panel;
use crate::keysym::{XK_ESCAPE, XK_RETURN};
use crate::opencoder::{self, STATE_IDLE, STATE_LISTENING};
use crate::voice as ior_voice;

pub(super) fn pcm_tone(sample_rate: u32, duration_ms: u32, amp: i16) -> Vec<u8> {
    let n = (u64::from(sample_rate) * u64::from(duration_ms) / 1_000) as usize;
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let s = if i % 2 == 0 { amp } else { -amp };
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

pub(super) fn spawn_stub_asr(replies: Vec<String>) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub asr");
    let addr = listener.local_addr().expect("addr");
    let handle = std::thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            let mut expected = None;
            let mut header_end = None;
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                if header_end.is_none() {
                    if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let hdr = String::from_utf8_lossy(&req[..pos]);
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    expected = v.trim().parse::<usize>().ok();
                                }
                            }
                        }
                    }
                }
                if let (Some(he), Some(cl)) = (header_end, expected) {
                    if req.len() >= he + cl {
                        break;
                    }
                }
            }
            let body = format!("{{\"text\":\"{reply}\"}}");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}/v1/audio/transcriptions"), handle)
}

pub(super) fn hermetic_oc_engine(
    asr_url: String,
    stub_oc: &std::path::Path,
    workdir: &std::path::Path,
) -> engine_state::IorEngine {
    let mut cfg = ior_config::Config::default();
    cfg.voice.live = false;
    cfg.voice.capture_command = "auto".to_string();
    cfg.voice.asr.engine = ior_config::AsrEngineMode::Remote;
    cfg.asr.endpoint = asr_url;
    cfg.asr.model = "stub-asr".to_string();
    cfg.asr.timeout_ms = 5_000;
    cfg.llm.enabled = false;
    cfg.opencoder.command = stub_oc.to_string_lossy().into_owned();
    cfg.opencoder.workdir = workdir.to_string_lossy().into_owned();
    cfg.opencoder.silence_ms = 400;
    cfg.opencoder.min_speech_ms = 200;
    cfg.opencoder.vad_threshold = 400;
    cfg.opencoder.notify = false;
    cfg.opencoder.duplex = false;
    cfg.tts.enabled = false;
    let mut engine = engine_state::new_engine_with_user_config(cfg, Dictionary::builtin(), None);
    ior_voice::set_host_capture(&mut engine.voice, true);
    opencoder::set_host_capture(&mut engine.opencoder, true);
    engine
}

pub(super) fn wait_until<F>(engine: &mut engine_state::IorEngine, pred: F)
where
    F: Fn(&engine_state::IorEngine) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let _ = host_panel::poll_voice(engine);
        if pred(engine) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "timed out: phase={} open={} speaking={} turns={} sid={:?} err={:?}",
        opencoder::phase(&engine.opencoder),
        opencoder::is_session_open(&engine.opencoder),
        opencoder::is_speaking(&engine.opencoder),
        opencoder::turn_count(&engine.opencoder),
        opencoder::session_id(&engine.opencoder),
        opencoder::last_error(&engine.opencoder),
    );
}

#[test]
fn end_to_end_ctrl_k_session_context_focus_survival_enter_esc_and_reset() {
    let dir = temp_dir("e2e");
    let log_file = dir.join("invocations.log");
    let stub_oc = write_exec_script(
        &dir,
        "stub-opencoder.sh",
        &format!(
            "#!/bin/sh\n\
             LOG='{}'\n\
             SID=''\n\
             PF=''\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -s) SID=\"$2\"; shift 2 ;;\n\
                 --prompt-file) PF=\"$2\"; shift 2 ;;\n\
                 --) shift; break ;;\n\
                 *) shift ;;\n\
               esac\n\
             done\n\
             UI_TAG='MISSING'\n\
             if [ -n \"$PF\" ] && [ -f \"$PF\" ] && grep -q '实时图形桌面 UI' \"$PF\"; then\n\
               UI_TAG='UI_OK'\n\
             fi\n\
             PROMPT=$(printf '%s' \"$*\" | tr '\\n' ' ')\n\
             printf 'SID=%s|UI=%s|PROMPT=%s\\n' \"$SID\" \"$UI_TAG\" \"$PROMPT\" >> \"$LOG\"\n\
             if [ -z \"$SID\" ]; then\n\
               COUNT=$(wc -l < \"$LOG\" | tr -d ' ')\n\
               SID=\"SESS_$COUNT\"\n\
             fi\n\
             printf '[session %s]\\n' \"$SID\" >&2\n\
             printf 'DONE:%s\\n' \"$SID\"\n",
            log_file.display()
        ),
    );
    let (asr_url, asr_handle) = spawn_stub_asr(vec![
        "打开终端".to_string(),
        "查一下磁盘".to_string(),
        "重新开始".to_string(),
    ]);
    let mut engine = hermetic_oc_engine(asr_url, &stub_oc, &dir);

    // 1. Ctrl+K press activates OpenCoder continuous mode.
    let act = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, false, false);
    assert_ne!(act & crate::host_state::ACT_CONSUMED, 0);
    assert_ne!(act & crate::host_state::ACT_CAPTURE_START, 0);
    let _ = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, true, false);
    assert_eq!(opencoder::phase(&engine.opencoder), STATE_LISTENING);

    // 2. Turn 1 via VAD silence endpointing.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 1
            && opencoder::phase(&e.opencoder) == STATE_LISTENING
    });
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_1");
    assert_eq!(opencoder::command_text(&engine.opencoder), "打开终端");
    assert_eq!(opencoder::output_text(&engine.opencoder), "DONE:SESS_1");

    // 3. Focus loss (reset) MUST keep the OpenCoder session & context alive.
    let _ = host_panel::reset(&mut engine);
    assert!(opencoder::is_session_open(&engine.opencoder));
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_1");

    // 4. Turn 2 via manual Enter flush while speaking (continues SAME session).
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 260, 3_000)
    ));
    wait_until(&mut engine, |e| opencoder::is_speaking(&e.opencoder));
    let enter_act = host_keys::handle_key_event(&mut engine, XK_RETURN, 0, false, false);
    assert_ne!(enter_act & crate::host_state::ACT_CONSUMED, 0);
    let _ = host_keys::handle_key_event(&mut engine, XK_RETURN, 0, true, false);
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 2
            && opencoder::phase(&e.opencoder) == STATE_LISTENING
    });
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_1");
    assert_eq!(opencoder::command_text(&engine.opencoder), "查一下磁盘");

    // 5. Esc mid-speech cancels only current utterance, preserving session context.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 240, 3_000)
    ));
    wait_until(&mut engine, |e| opencoder::is_speaking(&e.opencoder));
    let esc_act = host_keys::handle_key_event(&mut engine, XK_ESCAPE, 0, false, false);
    assert_ne!(esc_act & crate::host_state::ACT_CONSUMED, 0);
    assert!(opencoder::is_session_open(&engine.opencoder));
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_1");
    assert_eq!(opencoder::turn_count(&engine.opencoder), 2);

    // 6. Second Ctrl+K exits session and resets context cleanly to idle.
    std::thread::sleep(Duration::from_millis(60));
    let exit_act = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, false, false);
    assert_ne!(exit_act & crate::host_state::ACT_CAPTURE_STOP, 0);
    let _ = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, true, false);
    assert_eq!(opencoder::phase(&engine.opencoder), STATE_IDLE);
    assert!(!opencoder::is_session_open(&engine.opencoder));
    assert_eq!(opencoder::session_id(&engine.opencoder), "");

    // 7. Re-activating Ctrl+K starts a fresh session (no stale SESS_1).
    std::thread::sleep(Duration::from_millis(60));
    let _ = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, false, false);
    let _ = host_keys::handle_key_event(&mut engine, b'k' as u32, MOD_CTRL, true, false);
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 1
            && opencoder::phase(&e.opencoder) == STATE_LISTENING
    });
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_3");

    let _ = opencoder::stop(&mut engine.opencoder);
    asr_handle.join().expect("stub asr");

    let logged = fs::read_to_string(&log_file).expect("read log");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 3, "{logged}");
    assert!(
        lines[0].starts_with("SID=|UI=UI_OK|PROMPT=打开终端"),
        "turn 1 fresh with startup UI prompt: {}",
        lines[0]
    );
    assert!(
        lines[1].starts_with("SID=SESS_1|UI=UI_OK|PROMPT=查一下磁盘"),
        "turn 2 resumes SESS_1 with UI prompt: {}",
        lines[1]
    );
    assert!(
        lines[2].starts_with("SID=|UI=UI_OK|PROMPT=重新开始"),
        "new session fresh with startup UI prompt: {}",
        lines[2]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn esc_aborts_running_turn_keeping_session_and_ctrl_k_kills_immediately() {
    let dir = temp_dir("cancel");
    let stub_oc = write_exec_script(
        &dir,
        "stub-oc-cancel.sh",
        "#!/bin/sh\n\
         SID=''\n\
         while [ $# -gt 0 ]; do\n\
           case \"$1\" in\n\
             -s) SID=\"$2\"; shift 2 ;;\n\
             --) shift; break ;;\n\
             *) shift ;;\n\
           esac\n\
         done\n\
         PROMPT=\"$*\"\n\
         case \"$PROMPT\" in\n\
           *慢任务*)\n\
             printf '[session %s]\\n' \"${SID:-SESS_KEEP}\" >&2\n\
             sleep 30\n\
             ;;\n\
           *)\n\
             printf '[session %s]\\n' \"${SID:-SESS_KEEP}\" >&2\n\
             printf 'OK:%s\\n' \"${SID:-NEW}\"\n\
             ;;\n\
         esac\n",
    );
    let (asr_url, asr_handle) = spawn_stub_asr(vec![
        "第一步".to_string(),
        "慢任务一".to_string(),
        "第三步".to_string(),
        "慢任务二".to_string(),
    ]);
    let mut engine = hermetic_oc_engine(asr_url, &stub_oc, &dir);

    assert_eq!(
        opencoder::start(&mut engine.opencoder, &engine.voice.settings),
        STATE_LISTENING
    );
    // Turn 1 establishes SESS_KEEP.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 1
            && opencoder::phase(&e.opencoder) == STATE_LISTENING
    });
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_KEEP");

    // Turn 2 starts a 30s slow command; Esc cancels ONLY turn 2, keeping SESS_KEEP.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == opencoder::STATE_RUNNING
    });
    let _ = host_keys::handle_key_event(&mut engine, XK_ESCAPE, 0, false, false);
    assert!(opencoder::is_session_open(&engine.opencoder));
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_KEEP");

    // Turn 3 continues the SAME session after Esc.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 3
            && opencoder::phase(&e.opencoder) == STATE_LISTENING
    });
    assert_eq!(opencoder::output_text(&engine.opencoder), "OK:SESS_KEEP");

    // Turn 4 starts another 30s slow command; Ctrl+K kills it and exits to IDLE promptly.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == opencoder::STATE_RUNNING
    });
    let t0 = Instant::now();
    let _ = opencoder::stop(&mut engine.opencoder);
    assert_eq!(opencoder::phase(&engine.opencoder), STATE_IDLE);
    drop(engine);
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "Ctrl+K stop + Drop must terminate running opencoder promptly"
    );
    asr_handle.join().expect("stub asr");
    let _ = fs::remove_dir_all(&dir);
}
