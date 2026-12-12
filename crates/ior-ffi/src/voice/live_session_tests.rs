//! Live sessions end to end: answer stream + final round, busy gate,
//! and host-pushed PCM stream parity.

use super::*;
use crate::voice::settings::settings_from_config;
use ior_config::{AsrEngineMode, Config};
use std::io::{Read, Write};
use std::path::PathBuf;
use voice::pcm_stream;

pub(super) fn slow_capture_script() -> PathBuf {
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
    assert!(answers.iter().any(|(text, _)| text == "实时部分"));
    assert!(answers.iter().all(|(_, answer)| answer.is_empty()));
    server.join().expect("server thread");
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn host_pcm_stream_drives_live_and_final_identically() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let served_srv = Arc::clone(&served);
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = listener.accept() {
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            let n = served_srv.fetch_add(1, Ordering::SeqCst) + 1;
            let body = if n == 1 {
                "实时流"
            } else {
                "原生麦克风全文"
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });

    let mut config = Config::default();
    config.voice.live = true;
    config.voice.live_interval_ms = 200;
    config.asr.endpoint = format!("http://127.0.0.1:{port}/v1/audio/transcriptions");
    config.asr.timeout_ms = 2_000;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.enabled = false;
    let settings = settings_from_config(&config);
    let signals = Arc::new(WorkerSignals::new());
    let (tx, rx) = std::sync::mpsc::channel();
    let (feed, reader) = pcm_stream::channel();

    let pusher = {
        let served = Arc::clone(&served);
        std::thread::spawn(move || {
            for _ in 0..8 {
                let _ = pcm_stream::push(&feed, &[0u8; 6400]);
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            while served.load(Ordering::SeqCst) < 1 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            pcm_stream::close(&feed);
        })
    };
    let final_text =
        run_with_reader(&settings, &signals, "sys", &tx, Some(reader)).expect("host pcm final");
    pusher.join().expect("pusher");
    assert_eq!(final_text, "原生麦克风全文");
    let mut saw_live = false;
    while let Ok(ev) = rx.try_recv() {
        if let VoiceEvent::Answer { transcript, .. } = ev {
            if transcript == "实时流" {
                saw_live = true;
            }
        }
    }
    assert!(saw_live, "host PCM stream must emit live preview events");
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
    assert_eq!(peak.load(Ordering::Relaxed), 1);
    let _ = std::fs::remove_dir_all(script.parent().expect("parent"));
}

#[test]
fn live_and_final_rounds_apply_consistent_lexicon_correction_and_fun_asr_hotwords() {
    use engine_core::annotator::build_annotator;
    use engine_core::config::FuzzyConfig;
    use engine_core::dict::Dictionary;
    use engine_core::lexicon::{self, default_scope, LexiconEntry};
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;
    use voice::pcm_stream;

    let dict = Arc::new(
        Dictionary::from_tsv(
            "xian\t仙\t500\nmeng\t盟\t400\nmen\t门\t700\nwen\t问\t800\ndao\t道\t850\n\
             da\t打\t800\nkai\t开\t900\nda'kai\t打开\t3500\n",
        )
        .expect("dict"),
    );
    let ann = Arc::new(build_annotator(&dict));
    let mut lex = lexicon::new();
    lexicon::upsert(
        &mut lex,
        LexiconEntry {
            term: "仙盟问道".to_string(),
            pinyins: vec!["xian'meng'wen'dao".to_string()],
            aliases: Vec::new(),
            tags: Vec::new(),
            description: String::new(),
            priority: 200,
            pinned: true,
            always_llm: false,
            scope: default_scope(),
            enabled: true,
        },
    )
    .expect("upsert 1");
    lexicon::upsert(
        &mut lex,
        LexiconEntry {
            term: "Opencoder".to_string(),
            pinyins: vec!["opencoder".to_string()],
            aliases: vec!["欧鹏扣德".to_string()],
            tags: Vec::new(),
            description: String::new(),
            priority: 250,
            pinned: true,
            always_llm: false,
            scope: default_scope(),
            enabled: true,
        },
    )
    .expect("upsert 2");
    let snap =
        crate::voice::lexicon_snapshot::build_snapshot(&lex, dict, ann, FuzzyConfig::default());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let served_srv = Arc::clone(&served);
    let bodies_srv = Arc::clone(&bodies);
    std::thread::spawn(move || {
        while let Ok((mut sock, _)) = listener.accept() {
            let mut got = vec![0u8; 65_536];
            let n = sock.read(&mut got).unwrap_or(0);
            bodies_srv
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&got[..n]).into_owned());
            let idx = served_srv.fetch_add(1, Ordering::SeqCst);
            let reply = if idx == 0 {
                "打开《仙门问道》"
            } else {
                "用欧鹏扣德打开《仙门问道》"
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });

    let mut config = Config::default();
    config.voice.live = true;
    config.voice.live_interval_ms = 50;
    config.voice.max_duration_ms = 10_000;
    config.asr.endpoint = format!("http://127.0.0.1:{port}/v1/audio/transcriptions");
    config.asr.model = "Fun-ASR-Nano-2512-vllm".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.enabled = false;
    let mut settings = settings_from_config(&config);
    settings.lexicon = snap;

    let signals = Arc::new(WorkerSignals::new());
    let (tx, rx) = std::sync::mpsc::channel();
    let (feed, reader) = pcm_stream::channel();
    let pusher = {
        let served = Arc::clone(&served);
        std::thread::spawn(move || {
            assert!(pcm_stream::push(&feed, &[0u8; 3200]));
            while served.load(Ordering::SeqCst) < 1 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            pcm_stream::close(&feed);
        })
    };
    let final_text = run_with_reader(&settings, &signals, "sys", &tx, Some(reader)).expect("final");
    pusher.join().expect("pusher");

    assert_eq!(final_text, "用Opencoder打开《仙盟问道》");
    let mut saw_corrected_live = false;
    while let Ok(ev) = rx.try_recv() {
        if let VoiceEvent::Answer { transcript, .. } = ev {
            if transcript == "打开《仙盟问道》" {
                saw_corrected_live = true;
            }
        }
    }
    assert!(
        saw_corrected_live,
        "live preview must already display corrected personal lexicon term"
    );

    let reqs = bodies.lock().unwrap();
    assert!(
        reqs.len() >= 2,
        "expected live + final requests, got {}",
        reqs.len()
    );
    for req in reqs.iter() {
        assert!(
            req.contains("name=\"hotwords\"\r\n\r\nOpencoder 仙盟问道\r\n"),
            "Fun-ASR must receive hotwords in both live and final rounds: {req}"
        );
    }
}
