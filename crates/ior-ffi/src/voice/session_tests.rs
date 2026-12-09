//! Session-level tests for [`super`]: start/finish/cancel state
//! walking, one-shot `take_text`, the polish toggle, and the disabled
//! runtime.

use super::*;
use crate::voice::settings::settings_from_config;
use ior_config::{AsrEngineMode, Config};

fn test_settings(capture_command: &str, endpoint: &str) -> VoiceSettings {
    let mut config = Config::default();
    config.voice.capture_command = capture_command.to_string();
    config.asr.endpoint = endpoint.to_string();
    config.asr.timeout_ms = 500;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.enabled = false;
    settings_from_config(&config)
}

#[test]
fn start_records_and_cancel_discards() {
    let mut runtime = new_runtime(test_settings("cat /dev/null", "http://127.0.0.1:1/x"));
    assert_eq!(start(&mut runtime, Some("光标前后"), 2), STATE_RECORDING);
    assert_eq!(cancel(&mut runtime), STATE_IDLE);
    assert_eq!(poll(&mut runtime), 0, "a cancelled session never commits");
    assert_eq!(answer_text(&runtime), "");
    assert_eq!(transcript_text(&runtime), "");
}

/// Endless slow capture: 3200 bytes of silence every 100 ms, so a
/// test can start, let the worker capture, then release.
fn slow_capture_script() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "ior-voice-slow-{}-{}.sh",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(
        &path,
        "#!/bin/sh\nwhile :; do\n  dd if=/dev/zero bs=3200 count=1 2>/dev/null\n  sleep 0.1\ndone\n",
    )
    .expect("write slow capture script");
    path
}

#[test]
fn finish_waits_for_the_final_and_hands_out_text_once() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let n = sock.read(&mut got).expect("read");
        assert!(String::from_utf8_lossy(&got[..n]).contains("/v1/audio/transcriptions"));
        let body = "最终转写";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(response.as_bytes());
    });
    let script = slow_capture_script();
    let mut runtime = new_runtime(test_settings(
        &format!("sh {}", script.display()),
        &format!("http://127.0.0.1:{port}/v1/audio/transcriptions"),
    ));
    assert_eq!(start(&mut runtime, None, 0), STATE_RECORDING);
    std::thread::sleep(std::time::Duration::from_millis(250));
    assert_eq!(finish(&mut runtime), STATE_FINALIZING);
    let mut ready = 0;
    for _ in 0..400 {
        ready = poll(&mut runtime);
        if ready != 0 || phase(&runtime) == STATE_ERROR {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    server.join().expect("server thread");
    let _ = std::fs::remove_file(&script);
    // The final ASR round won: poll reports the text exactly once and
    // the runtime is back to idle (ready to start the next recording).
    assert_eq!(ready, 1, "error: {}", last_error(&runtime));
    assert_eq!(phase(&runtime), STATE_IDLE);
    assert_eq!(take_text(&mut runtime), "最终转写");
    assert_eq!(poll(&mut runtime), 0, "the ready flag is one-shot");
}

#[test]
fn take_text_is_one_shot() {
    let mut runtime = new_runtime(test_settings("cat /dev/null", "http://127.0.0.1:1/x"));
    runtime.text_buf = to_cstring("只此一次");
    runtime.has_text = true;
    assert_eq!(take_text(&mut runtime), "只此一次");
    assert_eq!(
        take_text(&mut runtime),
        "",
        "a second call hands out nothing"
    );
    assert_eq!(poll(&mut runtime), 0, "the ready flag is spent");
}

#[test]
fn polish_reports_the_armed_value_while_finalizing() {
    let mut runtime = new_runtime(polish_settings());
    assert_eq!(start(&mut runtime, None, 0), STATE_RECORDING);
    assert_eq!(polish(&mut runtime), 1);
    assert_eq!(finish(&mut runtime), STATE_FINALIZING);
    assert_eq!(
        polish(&mut runtime),
        1,
        "outside recording the call is a no-op reporting the current flag"
    );
    assert_eq!(polish_armed(&runtime), 1, "and it does not toggle");
    cancel(&mut runtime);
}

#[test]
fn poll_ignores_live_answers_while_finalizing() {
    let mut runtime = new_runtime(polish_settings());
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    runtime.phase = STATE_FINALIZING;
    runtime.signals = Some(std::sync::Arc::clone(&signals));
    runtime.rx = Some(rx);
    signals.set_polish(true);
    tx.send(VoiceEvent::Answer {
        transcript: "原始".into(),
        answer: "迟到".into(),
    })
    .expect("send");
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(answer_text(&runtime), "", "the 整理中… preedit survives");
    assert_eq!(transcript_text(&runtime), "");
    runtime.rx = None; // the real worker is absent: nothing to reap
}

#[test]
fn poll_streams_the_final_polish_answer_while_finalizing() {
    let mut runtime = new_runtime(polish_settings());
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    runtime.phase = STATE_FINALIZING;
    runtime.signals = Some(std::sync::Arc::clone(&signals));
    runtime.rx = Some(rx);
    signals.set_polish(true);
    // A late live delta queued ahead of the final round is still dropped,
    // while the final round's own stream replaces the 整理中… preedit.
    tx.send(VoiceEvent::Answer {
        transcript: "迟到".into(),
        answer: "迟到".into(),
    })
    .expect("send");
    for step in ["你好", "你好，世界"] {
        tx.send(VoiceEvent::FinalAnswer {
            transcript: "你好 世界".into(),
            answer: step.into(),
        })
        .expect("send");
        assert_eq!(poll(&mut runtime), 0);
        assert_eq!(answer_text(&runtime), step);
    }
    assert_eq!(transcript_text(&runtime), "你好 世界");
    runtime.rx = None; // the real worker is absent: nothing to reap
}

#[test]
fn finalizing_event_transitions_auto_stopped_recording_and_drops_late_answers() {
    let mut runtime = new_runtime(polish_settings());
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    runtime.phase = STATE_RECORDING;
    runtime.signals = Some(std::sync::Arc::clone(&signals));
    runtime.rx = Some(rx);
    signals.set_polish(true);
    tx.send(VoiceEvent::Answer {
        transcript: "实时".into(),
        answer: "实时润色".into(),
    })
    .expect("send");
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(answer_text(&runtime), "实时润色");

    // Auto-stop (max_duration_ms) emits Finalizing without a user press:
    // phase becomes 2, live answer clears ("整理中…"), ctrl+1 is now a
    // no-op, late live Answers are ignored, and FinalAnswer streams in.
    tx.send(VoiceEvent::Finalizing).expect("send");
    tx.send(VoiceEvent::Answer {
        transcript: "迟到".into(),
        answer: "迟到".into(),
    })
    .expect("send");
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(phase(&runtime), STATE_FINALIZING);
    assert_eq!(answer_text(&runtime), "");
    assert_eq!(polish(&mut runtime), 1, "no-op once finalizing");
    tx.send(VoiceEvent::FinalAnswer {
        transcript: "完整原文".into(),
        answer: "最终润色".into(),
    })
    .expect("send");
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(answer_text(&runtime), "最终润色");
    assert_eq!(transcript_text(&runtime), "完整原文");
    runtime.rx = None;
}

#[test]
fn poll_ignores_the_final_polish_answer_once_disarmed() {
    let mut runtime = new_runtime(polish_settings());
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    // The worker may already run the final round while the runtime still
    // shows recording (max_duration_ms), so the user can still disarm.
    runtime.phase = STATE_RECORDING;
    runtime.signals = Some(std::sync::Arc::clone(&signals));
    runtime.rx = Some(rx);
    tx.send(VoiceEvent::FinalAnswer {
        transcript: "原始".into(),
        answer: "不该出现".into(),
    })
    .expect("send");
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(
        answer_text(&runtime),
        "",
        "unarmed: the model's text never shows"
    );
    assert_eq!(transcript_text(&runtime), "");
    runtime.rx = None;
}

#[test]
fn a_disconnected_worker_enters_the_error_state() {
    let mut runtime = new_runtime(polish_settings());
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    runtime.phase = STATE_RECORDING;
    runtime.signals = Some(std::sync::Arc::clone(&signals));
    runtime.rx = Some(rx);
    drop(tx); // the worker panicked: no Final, only a closed channel
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(phase(&runtime), STATE_ERROR);
    assert_eq!(last_error(&runtime), "voice worker exited unexpectedly");
    assert_eq!(answer_text(&runtime), "");
    assert!(runtime.signals.is_none(), "the session is torn down");
}

#[test]
fn reap_finished_releases_exited_zombies() {
    let mut runtime = new_runtime(test_settings("cat /dev/null", "http://127.0.0.1:1/x"));
    let exited = std::thread::spawn(|| ());
    while !exited.is_finished() {
        std::thread::yield_now();
    }
    runtime.zombies.push(exited);
    runtime.zombies.push(std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(200))
    }));
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(
        runtime.zombies.len(),
        1,
        "an exited handle is released, a live one is kept for Drop to join"
    );
}

#[test]
fn a_disabled_runtime_refuses_to_start() {
    let mut settings = test_settings("cat /dev/null", "http://127.0.0.1:1/x");
    settings.enabled = false;
    let mut runtime = new_runtime(settings);
    assert_eq!(start(&mut runtime, None, 0), STATE_IDLE);
    assert!(!last_error(&runtime).is_empty());
    assert_eq!(finish(&mut runtime), STATE_IDLE, "no session to finish");
}

/// Settings with the LLM enabled (closed local port): the polish
/// hotkey is live, no model is ever reached.
fn polish_settings() -> VoiceSettings {
    let mut config = Config::default();
    config.voice.capture_command = "cat /dev/null".to_string();
    config.asr.endpoint = "http://127.0.0.1:1/v1/audio/transcriptions".to_string();
    config.asr.timeout_ms = 500;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.endpoint = "http://127.0.0.1:1/v1/chat/completions".to_string();
    config.llm.timeout_ms = 500;
    settings_from_config(&config)
}

#[test]
fn polish_toggles_only_during_a_recording() {
    let mut runtime = new_runtime(polish_settings());
    assert_eq!(polish_hotkey(&runtime), (0x0031, ::voice::hotkey::MOD_CTRL));
    assert_eq!(polish(&mut runtime), 0, "idle: no-op");
    assert_eq!(polish_armed(&runtime), 0);
    assert_eq!(start(&mut runtime, None, 0), STATE_RECORDING);
    assert_eq!(polish_armed(&runtime), 0, "every recording starts unarmed");
    assert_eq!(polish(&mut runtime), 1, "ctrl+1 arms");
    assert_eq!(polish_armed(&runtime), 1);
    assert_eq!(polish(&mut runtime), 0, "ctrl+1 again disarms");
    assert_eq!(polish_armed(&runtime), 0);
    assert_eq!(finish(&mut runtime), STATE_FINALIZING);
    assert_eq!(polish(&mut runtime), 0, "finalizing: the key is forwarded");
    assert_eq!(cancel(&mut runtime), STATE_IDLE);
    assert_eq!(
        polish_armed(&runtime),
        0,
        "a cancelled session leaves nothing armed"
    );
}

#[test]
fn polish_is_inert_without_an_llm_client() {
    let mut runtime = new_runtime(test_settings("cat /dev/null", "http://127.0.0.1:1/x"));
    assert_eq!(polish_hotkey(&runtime), (0, 0), "llm.enabled = false");
    assert_eq!(start(&mut runtime, None, 0), STATE_RECORDING);
    assert_eq!(polish(&mut runtime), 0);
    assert_eq!(polish_armed(&runtime), 0);
    cancel(&mut runtime);
    let mut disabled = polish_settings();
    disabled.enabled = false;
    assert_eq!(
        polish_hotkey(&new_runtime(disabled)),
        (0, 0),
        "voice disabled"
    );
}

#[test]
fn live_answers_only_show_while_armed() {
    // A hand-wired runtime: the test plays the worker and pushes events
    // through the channel poll() drains.
    let mut runtime = new_runtime(polish_settings());
    let signals = std::sync::Arc::new(WorkerSignals::new());
    let (tx, rx) = mpsc::channel();
    runtime.phase = STATE_RECORDING;
    runtime.signals = Some(std::sync::Arc::clone(&signals));
    runtime.rx = Some(rx);
    tx.send(VoiceEvent::Answer {
        transcript: "原始".into(),
        answer: "stale stream".into(),
    })
    .expect("send");
    assert_eq!(poll(&mut runtime), 0);
    assert_eq!(transcript_text(&runtime), "原始");
    assert_eq!(
        answer_text(&runtime),
        "",
        "unarmed: the model's text is dropped"
    );
    signals.set_polish(true);
    tx.send(VoiceEvent::Answer {
        transcript: "原始".into(),
        answer: "润色".into(),
    })
    .expect("send");
    poll(&mut runtime);
    assert_eq!(answer_text(&runtime), "润色");
    assert_eq!(polish(&mut runtime), 0, "disarm drops the preview at once");
    assert_eq!(answer_text(&runtime), "");
    // A delta from a stream that started before disarming is dropped.
    tx.send(VoiceEvent::Answer {
        transcript: "原始".into(),
        answer: "late delta".into(),
    })
    .expect("send");
    poll(&mut runtime);
    assert_eq!(answer_text(&runtime), "");
    runtime.rx = None; // the real worker is absent: nothing to reap
}

#[test]
fn finish_outside_recording_is_a_noop() {
    let mut runtime = new_runtime(test_settings("cat /dev/null", "http://127.0.0.1:1/x"));
    assert_eq!(finish(&mut runtime), STATE_IDLE);
    assert_eq!(cancel(&mut runtime), STATE_IDLE);
}
