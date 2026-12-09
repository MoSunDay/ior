//! Live-session polish gating tests: armed/disarmed per live round,
//! failed ASR never triggering polish, and cancel mid-ASR skipping LLM.

use super::session_tests::slow_capture_script;
use super::*;
use crate::voice::settings::settings_from_config;
use ior_config::{AsrEngineMode, Config};
use std::io::{Read, Write};
use std::sync::atomic::AtomicUsize;

#[test]
fn armed_polish_asks_the_model_per_live_round_until_disarmed() {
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
    signals.set_polish(true);
    let (tx, rx) = std::sync::mpsc::channel();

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
            while asr_served.load(Ordering::SeqCst) < at_disarm + 3 {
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
    assert_eq!(llm_served.load(Ordering::SeqCst), 1);
    assert!(answers.iter().any(|(_, answer)| answer == "润色"));
    assert!(answers.iter().filter(|(_, a)| a.is_empty()).count() >= 2);
    assert!(answers.iter().all(|(text, _)| text == "实时部分"));
    assert_eq!(final_text, "实时部分");
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn failed_live_asr_round_never_calls_the_model() {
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
    signals.set_polish(true);
    let (tx, _rx) = std::sync::mpsc::channel();
    let stop = Arc::clone(&signals);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        stop.stop_recording();
    });
    let _ = run(&settings, &signals, "sys", &tx);
    assert_eq!(llm_served.load(Ordering::SeqCst), 0);
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn stopping_mid_live_asr_skips_the_live_llm_call() {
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
    assert_eq!(llm_hits.load(Ordering::SeqCst), 0);
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn live_polish_skips_unchanged_transcript_and_never_collapses_on_extension() {
    let script = slow_capture_script();
    let asr = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let llm = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let asr_port = asr.local_addr().unwrap().port();
    let llm_port = llm.local_addr().unwrap().port();
    let asr_served = Arc::new(AtomicUsize::new(0));
    let llm_served = Arc::new(AtomicUsize::new(0));
    let short_llm_calls = Arc::new(AtomicUsize::new(0));
    let asr_counter = Arc::clone(&asr_served);
    let llm_counter = Arc::clone(&llm_served);
    let short_llm_counter = Arc::clone(&short_llm_calls);

    // Round 1 & 2 return the same transcript (user paused); Round 3+ extends it.
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = asr.accept() {
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            let n = asr_counter.fetch_add(1, Ordering::SeqCst) + 1;
            let body = if n <= 2 {
                "今天天气很好"
            } else {
                "今天天气很好我们去公园"
            };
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
            let n = sock.read(&mut got).unwrap_or(0);
            let req = String::from_utf8_lossy(&got[..n]).to_string();
            let deltas: &[&str] = if req.contains("我们去公园") {
                &["今", "天天气很好", "，我们", "去公园。"]
            } else {
                short_llm_counter.fetch_add(1, Ordering::SeqCst);
                &["今", "天天气很好。"]
            };
            let mut body = String::new();
            for delta in deltas {
                body.push_str(&format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{delta}\"}}}}]}}\n\n"
                ));
            }
            body.push_str("data: [DONE]\n\n");
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                 Content-Length: {}\r\n\r\n{body}",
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
    let (tx, rx) = std::sync::mpsc::channel();

    let stop = Arc::clone(&signals);
    let asr_watch = Arc::clone(&asr_served);
    let llm_watch = Arc::clone(&llm_served);
    let controller = std::thread::spawn(move || {
        while asr_watch.load(Ordering::SeqCst) < 2 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        while llm_watch.load(Ordering::SeqCst) < 2 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
        stop.stop_recording();
    });
    let final_text = run(&settings, &signals, "sys", &tx).expect("final text");
    controller.join().expect("controller");

    let mut live_answers = Vec::new();
    while let Ok(VoiceEvent::Answer { answer, .. }) = rx.try_recv() {
        if !answer.is_empty() {
            live_answers.push(answer);
        }
    }
    assert_eq!(final_text, "今天天气很好，我们去公园。");
    assert_eq!(
        short_llm_calls.load(Ordering::SeqCst),
        1,
        "unchanged round-2 transcript must skip redundant live LLM call"
    );
    assert_eq!(
        live_answers.first().map(String::as_str),
        Some("今"),
        "round 1 streams from first token: {live_answers:?}"
    );
    let first_full = live_answers
        .iter()
        .position(|a| a == "今天天气很好。")
        .expect("round 1 reached full answer");
    let after = &live_answers[first_full + 1..];
    assert!(
        after.iter().all(|a| a.chars().count() >= 7),
        "later live rounds must never collapse back to short prefix: {live_answers:?}"
    );
    assert!(
        after.iter().any(|a| a == "今天天气很好，我们"),
        "new tail tokens still stream in real time: {live_answers:?}"
    );
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}
