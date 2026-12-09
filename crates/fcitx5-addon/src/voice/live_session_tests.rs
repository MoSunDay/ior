//! Live sessions end to end against a trickle capture stub and HTTP
//! stubs: the answer stream and the final round, polish gating per live
//! round, and the one-round-in-flight gate.

use super::*;
use crate::voice::settings::settings_from_config;
use ior_config::{AsrEngineMode, Config};
use std::io::{Read, Write};
use std::path::PathBuf;

/// Capture stub that keeps trickling PCM so live rounds have audio.
fn slow_capture_script() -> PathBuf {
    // One directory per call: the tests sharing this helper run in
    // parallel, and a shared path would let one test's cleanup delete
    // another test's script before its recorder starts.
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ior-live-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let script = dir.join("trickle.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\nwhile :; do\n  dd if=/dev/zero bs=3200 count=1 2>/dev/null\n  \
             sleep 0.05\ndone\n",
    )
    .expect("write script");
    script
}

#[test]
fn live_rounds_send_answers_and_the_final_wins() {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    let script = slow_capture_script();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(AtomicUsize::new(0));
    let stopped = Arc::new(AtomicBool::new(false));
    let server = {
        let served = Arc::clone(&served);
        let stopped = Arc::clone(&stopped);
        std::thread::spawn(move || loop {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut got = vec![0u8; 65_536];
            let n = sock.read(&mut got).expect("read request");
            let text = String::from_utf8_lossy(&got[..n]).to_string();
            assert!(text.contains("/v1/audio/transcriptions"), "{text}");
            // Requests before the stop flag are live rounds (the read
            // loop is still running); the first one after it is the
            // final ASR round.
            let count = served.fetch_add(1, Ordering::SeqCst) + 1;
            let transcript = if stopped.load(Ordering::SeqCst) && count >= 3 {
                "最终全文"
            } else {
                "实时部分"
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{transcript}",
                transcript.len()
            );
            let _ = sock.write_all(response.as_bytes());
            if transcript == "最终全文" {
                break;
            }
        })
    };

    let mut config = Config::default();
    config.voice.capture_command = format!("sh {}", script.display());
    config.voice.live = true;
    config.voice.live_interval_ms = 500;
    config.voice.max_duration_ms = 60_000;
    config.asr.endpoint = format!("http://127.0.0.1:{port}/v1/audio/transcriptions");
    config.asr.timeout_ms = 2_000;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.enabled = false;
    let settings = settings_from_config(&config);
    let signals = Arc::new(WorkerSignals::new());
    let (tx, rx) = std::sync::mpsc::channel();

    // Release the hotkey right after the second live round was served:
    // at least two answers exist and no live round is still in flight.
    let stop = Arc::clone(&signals);
    std::thread::spawn(move || {
        while served.load(Ordering::SeqCst) < 2 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        stopped.store(true, Ordering::SeqCst);
        stop.stop_recording();
    });
    let final_text = run(&settings, &signals, "sys", &tx).expect("final transcript");

    let mut answers = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let VoiceEvent::Answer { transcript, answer } = event {
            answers.push((transcript, answer));
        }
    }
    assert_eq!(final_text, "最终全文");
    assert!(
        answers.iter().any(|(text, _)| text == "实时部分"),
        "a live answer arrived before release: {answers:?}"
    );
    assert!(
        answers.iter().all(|(_, answer)| answer.is_empty()),
        "llm disabled => no live answer: {answers:?}"
    );
    server.join().expect("server thread");
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn armed_polish_asks_the_model_per_live_round_until_disarmed() {
    use std::sync::atomic::AtomicUsize;
    let script = slow_capture_script();
    let asr = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let llm = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let asr_port = asr.local_addr().unwrap().port();
    let llm_port = llm.local_addr().unwrap().port();
    let asr_served = Arc::new(AtomicUsize::new(0));
    let llm_served = Arc::new(AtomicUsize::new(0));
    let stub = |listener: std::net::TcpListener, body: &'static str, served: Arc<AtomicUsize>| {
        std::thread::spawn(move || {
            while let Ok((mut sock, _)) = listener.accept() {
                let mut got = vec![0u8; 65_536];
                let _ = sock.read(&mut got);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(response.as_bytes());
                served.fetch_add(1, Ordering::SeqCst);
            }
        });
    };
    // Both stubs serve until their listener is dropped with the test.
    stub(asr, "实时部分", Arc::clone(&asr_served));
    stub(
        llm,
        "data: {\"choices\":[{\"delta\":{\"content\":\"润色\"}}]}\n\ndata: [DONE]\n\n",
        Arc::clone(&llm_served),
    );

    let mut config = Config::default();
    config.voice.capture_command = format!("sh {}", script.display());
    config.voice.live = true;
    config.voice.live_interval_ms = 300;
    config.voice.max_duration_ms = 60_000;
    config.asr.endpoint = format!("http://127.0.0.1:{asr_port}/v1/audio/transcriptions");
    config.asr.timeout_ms = 2_000;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.endpoint = format!("http://127.0.0.1:{llm_port}/v1/chat/completions");
    config.llm.timeout_ms = 2_000;
    let settings = settings_from_config(&config);
    let signals = Arc::new(WorkerSignals::new());
    signals.set_polish(true); // ctrl+1 pressed before the first live round
    let (tx, rx) = std::sync::mpsc::channel();

    // Disarm right after the first polished answer; let two more ASR
    // rounds run unarmed, then press the hotkey again.
    let stop = Arc::clone(&signals);
    let controller = {
        let llm_served = Arc::clone(&llm_served);
        let asr_served = Arc::clone(&asr_served);
        std::thread::spawn(move || {
            while llm_served.load(Ordering::SeqCst) < 1 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            stop.set_polish(false);
            let at_disarm = asr_served.load(Ordering::SeqCst);
            while asr_served.load(Ordering::SeqCst) < at_disarm + 2 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            stop.stop_recording();
        })
    };
    let final_text = run(&settings, &signals, "sys", &tx).expect("final transcript");
    controller.join().expect("controller");
    let mut answers = Vec::new();
    while let Ok(VoiceEvent::Answer { transcript, answer }) = rx.try_recv() {
        answers.push((transcript, answer));
    }
    assert_eq!(
        llm_served.load(Ordering::SeqCst),
        1,
        "no model call once disarmed"
    );
    assert!(
        answers.iter().any(|(_, answer)| answer == "润色"),
        "the armed round was polished: {answers:?}"
    );
    let disarmed = answers
        .iter()
        .filter(|(_, answer)| answer.is_empty())
        .count();
    assert!(
        disarmed >= 2,
        "unarmed rounds carry the raw transcript only: {answers:?}"
    );
    assert!(
        answers.iter().all(|(text, _)| text == "实时部分"),
        "{answers:?}"
    );
    assert_eq!(final_text, "实时部分", "the final round stays unpolished");
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn busy_gate_keeps_at_most_one_live_round_in_flight() {
    use std::sync::atomic::AtomicUsize;
    let script = slow_capture_script();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let inflight = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let inflight_server = Arc::clone(&inflight);
    let peak_server = Arc::clone(&peak);
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = listener.accept() {
            let now = inflight_server.fetch_add(1, Ordering::Relaxed) + 1;
            peak_server.fetch_max(now, Ordering::Relaxed);
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            std::thread::sleep(std::time::Duration::from_millis(400));
            let body = "实时";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(response.as_bytes());
            inflight_server.fetch_sub(1, Ordering::Relaxed);
        }
    });

    let mut config = Config::default();
    config.voice.capture_command = format!("sh {}", script.display());
    config.voice.live = true;
    config.voice.live_interval_ms = 100;
    config.voice.max_duration_ms = 60_000;
    config.asr.endpoint = format!("http://127.0.0.1:{port}/v1/audio/transcriptions");
    config.asr.timeout_ms = 2_000;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.enabled = false;
    let settings = settings_from_config(&config);
    let signals = Arc::new(WorkerSignals::new());
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = Arc::clone(&signals);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        stop.stop_recording();
    });
    let _ = run(&settings, &signals, "sys", &tx);
    while rx.try_recv().is_ok() {}
    assert_eq!(
        peak.load(Ordering::Relaxed),
        1,
        "one in-flight live round max"
    );
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn failed_live_asr_round_never_calls_the_model() {
    use std::sync::atomic::AtomicUsize;
    let script = slow_capture_script();
    let asr = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let llm = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let asr_port = asr.local_addr().unwrap().port();
    let llm_port = llm.local_addr().unwrap().port();
    let llm_served = Arc::new(AtomicUsize::new(0));
    let llm_counter = Arc::clone(&llm_served);
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = asr.accept() {
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            let _ =
                sock.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n");
        }
    });
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = llm.accept() {
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            let body =
                "data: {\"choices\":[{\"delta\":{\"content\":\"润色\"}}]}\n\ndata: [DONE]\n\n";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(response.as_bytes());
            llm_counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let mut config = Config::default();
    config.voice.capture_command = format!("sh {}", script.display());
    config.voice.live = true;
    config.voice.live_interval_ms = 200;
    config.voice.max_duration_ms = 60_000;
    config.asr.endpoint = format!("http://127.0.0.1:{asr_port}/v1/audio/transcriptions");
    config.asr.timeout_ms = 1_000;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.endpoint = format!("http://127.0.0.1:{llm_port}/v1/chat/completions");
    config.llm.timeout_ms = 1_000;
    let settings = settings_from_config(&config);
    let signals = Arc::new(WorkerSignals::new());
    signals.set_polish(true); // armed: a failed ASR round still must not polish
    let (tx, _rx) = std::sync::mpsc::channel();
    let stop = Arc::clone(&signals);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        stop.stop_recording();
    });
    let _ = run(&settings, &signals, "sys", &tx);
    assert_eq!(
        llm_served.load(Ordering::SeqCst),
        0,
        "no live round may reach the model when its ASR failed"
    );
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn stopping_mid_live_asr_skips_the_live_llm_call() {
    use std::sync::atomic::AtomicUsize;
    let script = slow_capture_script();
    let asr = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let llm = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let asr_port = asr.local_addr().unwrap().port();
    let llm_port = llm.local_addr().unwrap().port();
    let asr_hits = Arc::new(AtomicUsize::new(0));
    let llm_hits = Arc::new(AtomicUsize::new(0));
    let asr_counter = Arc::clone(&asr_hits);
    let llm_counter = Arc::clone(&llm_hits);
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = asr.accept() {
            let n = asr_counter.fetch_add(1, Ordering::SeqCst) + 1;
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            // Delay the first (live) ASR slightly so the session cancels
            // while that request is in flight; live LLM must never run.
            if n == 1 {
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            let body = "实时转写";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(response.as_bytes());
        }
    });
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = llm.accept() {
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            let body =
                "data: {\"choices\":[{\"delta\":{\"content\":\"润色\"}}]}\n\ndata: [DONE]\n\n";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(response.as_bytes());
            llm_counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let mut config = Config::default();
    config.voice.capture_command = format!("sh {}", script.display());
    config.voice.live = true;
    config.voice.live_interval_ms = 200;
    config.voice.max_duration_ms = 60_000;
    config.asr.endpoint = format!("http://127.0.0.1:{asr_port}/v1/audio/transcriptions");
    config.asr.timeout_ms = 2_000;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.endpoint = format!("http://127.0.0.1:{llm_port}/v1/chat/completions");
    config.llm.timeout_ms = 2_000;
    let settings = settings_from_config(&config);
    let signals = Arc::new(WorkerSignals::new());
    signals.set_polish(true);
    let (tx, _rx) = std::sync::mpsc::channel();
    let cancel = Arc::clone(&signals);
    let asr_seen = Arc::clone(&asr_hits);
    std::thread::spawn(move || {
        while asr_seen.load(Ordering::SeqCst) < 1 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        cancel.cancel();
    });
    let err = run(&settings, &signals, "sys", &tx).unwrap_err();
    assert_eq!(err, "cancelled");
    assert_eq!(
        llm_hits.load(Ordering::SeqCst),
        0,
        "an in-flight live round stopped/cancelled mid-ASR must never call the LLM"
    );
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}
