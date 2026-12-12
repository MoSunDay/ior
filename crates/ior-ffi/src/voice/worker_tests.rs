use super::*;
use crate::voice::settings::settings_from_config;
use ior_config::{AsrEngineMode, Config};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

/// A throwaway event sink for batch calls in tests.
fn sink() -> mpsc::Sender<VoiceEvent> {
    mpsc::channel().0
}

fn settings(capture_command: &str, endpoint: &str) -> VoiceSettings {
    let mut config = Config::default();
    config.voice.capture_command = capture_command.to_string();
    config.asr.endpoint = endpoint.to_string();
    config.asr.timeout_ms = 500;
    config.asr.model = "stub-model".to_string();
    config.voice.asr.engine = AsrEngineMode::Remote;
    config.llm.enabled = false;
    settings_from_config(&config)
}

fn fresh_signals() -> Arc<WorkerSignals> {
    Arc::new(WorkerSignals::new())
}

#[test]
fn transcripts_normalize_to_simplified_hanzi() {
    // whisper-small answered `language=zh` in traditional script.
    assert_eq!(
        simplify_transcript("今天天氣很好,我們一起去公園三步吧!"),
        "今天天气很好,我们一起去公园三步吧!"
    );
    assert_eq!(simplify_transcript("nihao 世界 ok"), "nihao 世界 ok");
}

#[test]
fn byte_cap_follows_rate_and_duration() {
    let mut s = settings("cat /dev/null", "http://127.0.0.1:1/x");
    s.sample_rate = 16_000;
    s.max_duration_ms = 1_000;
    assert_eq!(max_capture_bytes(&s), 32_000 + 8_192);
    s.max_duration_ms = 600_000;
    assert_eq!(max_capture_bytes(&s), 16_000 * 2 * 600 + 8_192);
}

#[test]
fn missing_recorder_is_a_clean_error() {
    let signals = fresh_signals();
    let err = batch(
        &settings("ior-voice-missing-recorder", "http://127.0.0.1:1/x"),
        &signals,
        "",
        &sink(),
    )
    .unwrap_err();
    assert!(err.contains("capture spawn"), "{err}");
}

#[test]
fn cancelled_runs_skip_the_upload() {
    // A local listener that must never see a connection.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let signals = fresh_signals();
    signals.cancel(); // cancelled before it starts
    let err = batch(
        &settings(
            &format!("cat /dev/null #{port}-never-used"),
            "http://127.0.0.1:1/x",
        ),
        &signals,
        "",
        &sink(),
    )
    .unwrap_err();
    assert_eq!(err, "cancelled");
    listener.set_nonblocking(true).expect("nonblocking");
    assert!(listener.accept().is_err(), "no request may be sent");
}

#[test]
fn batch_transcribes_through_the_chain() {
    let dir = std::env::temp_dir().join(format!("ior-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let wav_path = dir.join("stub.wav");
    // 0.1s of silence: enough for the empty-stream guard.
    let pcm = vec![0u8; 3_200];
    std::fs::write(&wav_path, capture::wav_bytes(&pcm, 16_000)).expect("wav");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let n = sock.read(&mut got).expect("read");
        let text = String::from_utf8_lossy(&got[..n]).to_string();
        assert!(text.contains("/v1/audio/transcriptions"), "{text}");
        assert!(text.contains("stub-model"), "{text}");
        let transcript = "今天天氣很好";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{transcript}",
            transcript.len()
        );
        sock.write_all(response.as_bytes()).expect("write");
    });
    let settings = settings(
        &format!("cat {}", wav_path.display()),
        &format!("http://127.0.0.1:{port}/v1/audio/transcriptions"),
    );
    let signals = fresh_signals();
    let text = batch(&settings, &signals, "system prompt", &sink()).unwrap();
    server.join().expect("server thread");
    assert_eq!(text, "今天天气很好", "t2s runs and llm is disabled");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn final_answer_falls_back_to_the_transcript_when_the_llm_fails() {
    let mut settings = settings("cat /dev/null", "http://127.0.0.1:1/x");
    settings.llm = Some(llm::ChatClient::new(
        "http://127.0.0.1:1/v1/chat/completions",
        "m",
        "IOR_LLM_NEVER_SET",
        300,
        64,
    ));
    assert_eq!(final_answer(&settings, "原始转写", "sys", true), "原始转写");
}

#[test]
fn unarmed_polish_never_contacts_the_model() {
    // A listening socket proves the negative: nothing ever connects.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let mut settings = settings("cat /dev/null", "http://127.0.0.1:1/x");
    settings.llm = Some(llm::ChatClient::new(
        format!("http://127.0.0.1:{port}/v1/chat/completions"),
        "m",
        "IOR_LLM_NEVER_SET",
        2_000,
        64,
    ));
    assert_eq!(
        final_answer(&settings, "原始转写", "sys", false),
        "原始转写"
    );
    listener.set_nonblocking(true).expect("nonblocking");
    assert!(listener.accept().is_err(), "unarmed: no request was made");
    listener.set_nonblocking(false).expect("blocking");
    // Control: armed, the same settings do reach the server.
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        // Drain the whole request (headers may arrive before the body).
        sock.set_read_timeout(Some(std::time::Duration::from_millis(100)))
            .expect("timeout");
        let mut got = vec![0u8; 65_536];
        while sock.read(&mut got).is_ok_and(|n| n > 0) {}
        let body = r#"{"choices":[{"message":{"content":"润色后的回答"}}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(response.as_bytes()).expect("write");
    });
    assert_eq!(
        final_answer(&settings, "原始转写", "sys", true),
        "润色后的回答"
    );
    server.join().expect("server thread");
}

#[test]
fn final_answer_uses_the_model_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let n = sock.read(&mut got).expect("read");
        let text = String::from_utf8_lossy(&got[..n]).to_string();
        assert!(
            text.contains(r#""role":"system","content":"sys""#),
            "{text}"
        );
        assert!(
            text.contains(r#""role":"user","content":"原始转写""#),
            "{text}"
        );
        let body = r#"{"choices":[{"message":{"content":"润色后的回答"}}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(response.as_bytes()).expect("write");
    });
    let mut settings = settings("cat /dev/null", "http://127.0.0.1:1/x");
    settings.llm = Some(llm::ChatClient::new(
        format!("http://127.0.0.1:{port}/v1/chat/completions"),
        "m",
        "IOR_LLM_NEVER_SET",
        2_000,
        64,
    ));
    assert_eq!(
        final_answer(&settings, "原始转写", "sys", true),
        "润色后的回答"
    );
    server.join().expect("server thread");
}

#[test]
fn disarming_mid_final_stream_commits_raw_transcript() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let _ = sock.read(&mut got);
        let chunk = "data: {\"choices\":[{\"delta\":{\"content\":\"半截润色\"}}]}\n\n";
        let head = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{chunk}\r\n",
            chunk.len()
        );
        let _ = sock.write_all(head.as_bytes());
        std::thread::sleep(std::time::Duration::from_millis(800));
    });
    let mut settings = settings("cat /dev/null", "http://127.0.0.1:1/x");
    settings.llm = Some(llm::ChatClient::new(
        format!("http://127.0.0.1:{port}/v1/chat/completions"),
        "m",
        "IOR_LLM_NEVER_SET",
        3_000,
        64,
    ));
    let signals = fresh_signals();
    signals.set_polish(true);
    let disarm = Arc::clone(&signals);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        disarm.set_polish(false);
    });
    let text = final_answer_stream(&settings, "原始转写", "sys", &sink(), &signals)
        .expect("fallback to raw");
    assert_eq!(text, "原始转写");
    let _ = server.join();
}

#[test]
fn final_answer_stream_skips_leading_whitespace_only_deltas() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let _ = sock.read(&mut got);
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\" \\n\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"。\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(response.as_bytes()).expect("write");
    });
    let mut settings = settings("cat /dev/null", "http://127.0.0.1:1/x");
    settings.llm = Some(llm::ChatClient::new(
        format!("http://127.0.0.1:{port}/v1/chat/completions"),
        "m",
        "IOR_LLM_NEVER_SET",
        2_000,
        64,
    ));
    let signals = fresh_signals();
    signals.set_polish(true);
    let (tx, rx) = std::sync::mpsc::channel();
    let text = final_answer_stream(&settings, "原始转写", "sys", &tx, &signals).expect("ok");
    assert_eq!(text, " \n你好。");
    let mut seen = Vec::new();
    while let Ok(VoiceEvent::FinalAnswer { answer, .. }) = rx.try_recv() {
        seen.push(answer);
    }
    assert_eq!(seen, vec![" \n你好", " \n你好。"]);
    server.join().expect("server thread");
}

#[test]
fn voice_lexicon_hot_reloads_from_disk_and_honors_toggle() {
    let dir = std::env::temp_dir().join(format!("ior-voice-lex-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");

    let mut engine =
        crate::engine_state::new_engine_with_dirs(Some(dir.clone()), Some(dir.clone()), None);
    assert!(
        engine.voice.settings.lexicon.is_none(),
        "empty lexicon starts with no voice snapshot"
    );

    // External CLI/UI write to lexicon.tsv -> sync_engine_lexicon updates voice snapshot live.
    std::fs::write(
        dir.join("lexicon.tsv"),
        "# ior-lexicon-v1\nOpencoder\topencoder\t欧鹏扣德\tAI\t\t200\tenabled,pinned,pinyin,voice_asr,voice_llm\n",
    )
    .expect("write lexicon");
    assert!(crate::lexicon_store::sync_engine_lexicon(&mut engine, true));
    let snap = engine
        .voice
        .settings
        .lexicon
        .as_ref()
        .expect("voice snapshot rebuilt after external write");
    assert_eq!(snap.hotwords, vec!["Opencoder".to_string()]);
    assert_eq!(
        crate::voice::lexicon_snapshot::postprocess_transcript(
            &engine.voice.settings,
            "打开欧鹏扣德",
            "final"
        ),
        "打开Opencoder"
    );

    // Disabling [voice].lexicon_correction skips deterministic replacement while keeping t2s.
    engine.voice.settings.lexicon_correction = false;
    assert_eq!(
        crate::voice::lexicon_snapshot::postprocess_transcript(
            &engine.voice.settings,
            "打開歐鵬扣德",
            "final"
        ),
        "打开欧鹏扣德"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn polish_request_injects_retrieved_lexicon_and_keeps_unrelated_prompt_clean() {
    use engine_core::annotator::build_annotator;
    use engine_core::config::FuzzyConfig;
    use engine_core::dict::Dictionary;
    use engine_core::lexicon::{self, default_scope, LexiconEntry};
    use std::sync::Mutex;

    let dict = Arc::new(
        Dictionary::from_tsv(
            "xian\t仙\t500\nmeng\t盟\t400\nwen\t问\t800\ndao\t道\t850\n\
             jin\t今\t850\ntian\t天\t900\nqi\t气\t800\nhen\t很\t900\nhao\t好\t950\n",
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
            aliases: vec!["先蒙问道".to_string()],
            tags: Vec::new(),
            description: "自研修仙手游项目".to_string(),
            priority: 200,
            pinned: true,
            always_llm: false,
            scope: default_scope(),
            enabled: true,
        },
    )
    .expect("upsert");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::<String>::new()));
    let captured_srv = Arc::clone(&captured);
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut got = vec![0u8; 65_536];
            let n = sock.read(&mut got).expect("read");
            captured_srv
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&got[..n]).into_owned());
            let body = r#"{"choices":[{"message":{"content":"润色完成。"}}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).expect("write");
        }
    });

    let mut s = settings("cat /dev/null", "http://127.0.0.1:1/x");
    s.lexicon =
        crate::voice::lexicon_snapshot::build_snapshot(&lex, dict, ann, FuzzyConfig::default());
    s.llm = Some(llm::ChatClient::new(
        format!("http://127.0.0.1:{port}/v1/chat/completions"),
        "m",
        "IOR_LLM_NEVER_SET",
        2_000,
        64,
    ));

    // 1. Relevant transcript -> injects lexicon hint + anti-hallucination rule.
    assert_eq!(
        final_answer(&s, "打开仙盟问道看看", llm::prompt::SYSTEM_PROMPT, true),
        "润色完成。"
    );
    // 2. Unrelated transcript -> zero lexicon injection.
    assert_eq!(
        final_answer(&s, "今天天气很好", llm::prompt::SYSTEM_PROMPT, true),
        "润色完成。"
    );
    server.join().expect("server");

    let reqs = captured.lock().unwrap();
    assert!(
        reqs[0].contains("仙盟问道") && reqs[0].contains("自研修仙手游项目"),
        "{}",
        reqs[0]
    );
    assert!(reqs[0].contains("严禁插入"), "{}", reqs[0]);
    assert!(
        !reqs[1].contains("用户个人词表"),
        "unrelated prompt must have zero bloat: {}",
        reqs[1]
    );

    // 3. Live PromptCache reuses identical rendered prompt across continuation rounds.
    let mut cache = None;
    let p1 = crate::voice::lexicon_snapshot::build_polish_system_prompt_cached(
        llm::prompt::SYSTEM_PROMPT,
        s.lexicon.as_deref(),
        "打开仙盟问道",
        24,
        1_200,
        &mut cache,
    );
    assert_eq!(cache.as_ref().unwrap().terms, vec!["仙盟问道".to_string()]);
    let p2 = crate::voice::lexicon_snapshot::build_polish_system_prompt_cached(
        llm::prompt::SYSTEM_PROMPT,
        s.lexicon.as_deref(),
        "打开仙盟问道查看今天的任务",
        24,
        1_200,
        &mut cache,
    );
    assert_eq!(p1, p2);
}
