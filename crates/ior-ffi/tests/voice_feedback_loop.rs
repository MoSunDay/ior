//! End-to-end integration test for the `05-4` voice correction feedback loop:
//! 1. Voice sessions persist ZERO audio or transcript history on disk;
//! 2. RAM-only `last_committed` helper clears immediately on focus loss;
//! 3. `ior_engine_lexicon_register_misheard` writes ONLY mode-`0600`
//!    `lexicon.tsv` and hot-reloads the voice snapshot with zero restart;
//! 4. The very next voice session deterministically corrects the misheard
//!    phrase AND injects the term + alias + description into LLM polish RAG.

use std::ffi::{c_char, CStr, CString};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ior_engine::ffi::ior_engine_free;
use ior_engine::ffi_host::{
    ior_engine_new_with_dirs, ior_host_reset, ior_host_voice_host_capture_eof,
    ior_host_voice_push_pcm, ior_host_voice_set_host_capture,
};
use ior_engine::ffi_voice::{
    ior_engine_lexicon_register_misheard, ior_engine_voice_clear_last_committed,
    ior_engine_voice_last_committed, ior_engine_voice_poll, ior_engine_voice_start,
    ior_engine_voice_take_text,
};
use ior_engine::ffi_voice_polish::ior_engine_voice_polish;

fn cstr(s: &str) -> CString {
    CString::new(s).expect("no interior NUL")
}

fn read_c(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn read_http_request(stream: &mut TcpStream) -> String {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&buf[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + content_len {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn spawn_asr_stub(replies: Vec<&'static str>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind asr");
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        for reply in replies {
            let (mut sock, _) = listener.accept().expect("accept asr");
            let _req = read_http_request(&mut sock);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply.len(),
                reply
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    (port, handle)
}

fn spawn_llm_stub(
    reply_text: &'static str,
    captured: Arc<Mutex<Vec<String>>>,
) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind llm");
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept llm");
        let req = read_http_request(&mut sock);
        captured.lock().unwrap().push(req);
        let sse = format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{}\"}}}}]}}\n\ndata: [DONE]\n\n",
            reply_text
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse.len(),
            sse
        );
        let _ = sock.write_all(resp.as_bytes());
    });
    (port, handle)
}

fn list_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read_dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

unsafe fn run_voice_round(
    engine: *mut ior_engine::engine_state::IorEngine,
    polish: bool,
) -> String {
    assert_eq!(ior_engine_voice_start(engine, ptr::null(), 0), 1);
    if polish {
        assert_eq!(ior_engine_voice_polish(engine), 1);
    }
    let pcm = vec![0u8; 3_200];
    assert_eq!(ior_host_voice_push_pcm(engine, pcm.as_ptr(), pcm.len()), 1);
    ior_host_voice_host_capture_eof(engine, ptr::null());
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ior_engine_voice_poll(engine) == 1 {
            return read_c(ior_engine_voice_take_text(engine));
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("voice round timed out waiting for final text");
}

#[test]
fn voice_misheard_feedback_loop_hot_reloads_and_preserves_zero_history_privacy() {
    let root: PathBuf =
        std::env::temp_dir().join(format!("ior-voice-feedback-loop-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let cfg_dir = root.join("cfg");
    let data_dir = root.join("data");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(&data_dir).unwrap();

    let (asr_port, asr_handle) = spawn_asr_stub(vec![
        "请帮我看看欧鹏扣德的调度状态",
        "请帮我看看欧鹏扣德的调度状态",
        "打开欧鹏扣德",
    ]);
    let llm_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let (llm_port, llm_handle) = spawn_llm_stub("打开 Opencoder。", Arc::clone(&llm_requests));

    fs::write(
        cfg_dir.join("config.toml"),
        format!(
            "[voice]\n\
             enabled = true\n\
             live = false\n\
             lexicon_correction = true\n\
             capture_command = \"auto\"\n\
             \n\
             [voice.asr]\n\
             engine = \"remote\"\n\
             \n\
             [asr]\n\
             endpoint = \"http://127.0.0.1:{asr_port}/v1/audio/transcriptions\"\n\
             model = \"stub-asr\"\n\
             timeout_ms = 2000\n\
             \n\
             [llm]\n\
             enabled = true\n\
             endpoint = \"http://127.0.0.1:{llm_port}/v1/chat/completions\"\n\
             model = \"stub-llm\"\n\
             timeout_ms = 2000\n"
        ),
    )
    .unwrap();

    unsafe {
        let engine = ior_engine_new_with_dirs(
            cstr(&cfg_dir.to_string_lossy()).as_ptr(),
            cstr(&data_dir.to_string_lossy()).as_ptr(),
            ptr::null(),
        );
        assert!(!engine.is_null());
        ior_host_voice_set_host_capture(engine, 1);

        // Round 1: before feedback, ASR misheard output passes through verbatim.
        let r1 = run_voice_round(engine, false);
        assert_eq!(r1, "请帮我看看欧鹏扣德的调度状态");
        // RAM-only last committed helper holds the sentence, zero files on disk.
        assert_eq!(
            read_c(ior_engine_voice_last_committed(engine)),
            "请帮我看看欧鹏扣德的调度状态"
        );
        assert!(
            list_files(&data_dir).is_empty(),
            "zero audio or transcript history may be written to disk"
        );
        // Focus loss clears RAM-only last committed buffer immediately.
        ior_host_reset(engine);
        assert_eq!(read_c(ior_engine_voice_last_committed(engine)), "");

        // Register user-confirmed misheard alias + semantic context -> live hot-reload.
        assert_eq!(
            ior_engine_lexicon_register_misheard(
                engine,
                cstr("Opencoder").as_ptr(),
                cstr("欧鹏扣德").as_ptr(),
                cstr("多节点 AI Agent 编排控制台").as_ptr(),
            ),
            0
        );
        assert_eq!(list_files(&data_dir), vec!["lexicon.tsv".to_string()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(data_dir.join("lexicon.tsv"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Round 2 (zero restart, no LLM): deterministic corrector fixes immediately.
        let r2 = run_voice_round(engine, false);
        assert_eq!(r2, "请帮我看看Opencoder的调度状态");

        // Round 3 (zero restart, LLM polish armed): RAG injects term + alias + description.
        let r3 = run_voice_round(engine, true);
        assert_eq!(r3, "打开 Opencoder。");
        assert_eq!(
            read_c(ior_engine_voice_last_committed(engine)),
            "打开 Opencoder。"
        );
        ior_engine_voice_clear_last_committed(engine);
        assert_eq!(read_c(ior_engine_voice_last_committed(engine)), "");

        ior_engine_free(engine);
    }

    asr_handle.join().expect("asr server");
    llm_handle.join().expect("llm server");

    let reqs = llm_requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].contains("Opencoder"), "{}", reqs[0]);
    assert!(reqs[0].contains("欧鹏扣德"), "{}", reqs[0]);
    assert!(
        reqs[0].contains("多节点 AI Agent 编排控制台"),
        "{}",
        reqs[0]
    );
    assert!(reqs[0].contains("打开Opencoder"), "{}", reqs[0]);

    // Privacy invariant holds after all three voice rounds: only lexicon.tsv & config.toml exist.
    assert_eq!(list_files(&data_dir), vec!["lexicon.tsv".to_string()]);
    assert_eq!(list_files(&cfg_dir), vec!["config.toml".to_string()]);
    let _ = fs::remove_dir_all(&root);
}
