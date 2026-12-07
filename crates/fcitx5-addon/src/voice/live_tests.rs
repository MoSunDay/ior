use super::*;
use crate::voice::settings::settings_from_config;
use ior_config::{AsrEngineMode, Config};
use std::io::{Read, Write};

#[test]
fn trailing_pcm_caps_to_the_window_on_sample_boundaries() {
    let rate: u32 = 16_000;
    let window: usize = 30 * usize::try_from(rate).expect("rate fits usize") * 2;
    // Tagged bytes expose the start offset: odd lengths drop the
    // dangling byte and start on a sample boundary (offset 2, not 3).
    let pcm: Vec<u8> = (0..window + 3).map(|i| (i % 251) as u8).collect();
    assert_eq!(trailing_pcm(&pcm, rate), &pcm[2..window + 2]);
    assert_eq!(trailing_pcm(&pcm[..window], rate), &pcm[..window]);
    assert_eq!(trailing_pcm(&pcm[..7], rate), &pcm[..6]);
    assert_eq!(trailing_pcm(&pcm[..1], rate), b"");
}

#[test]
fn partial_timeout_is_bounded() {
    assert_eq!(partial_timeout_ms(5_000, 2_000), 5_000);
    assert_eq!(partial_timeout_ms(60_000, 2_000), 6_000);
    assert_eq!(partial_timeout_ms(60_000, 100), 2_000);
}

#[test]
fn final_prompt_survives_only_inside_the_live_window() {
    let rate = 16_000u32;
    let window = 30 * usize::try_from(rate).expect("rate fits usize") * 2;
    let transcript = "尾部假设";
    let inside = vec![0u8; window];
    assert_eq!(final_prompt(transcript, &inside, rate, 200), transcript);
    // Past the window the live transcript no longer covers the
    // recording, so the final request goes without it.
    let outside = vec![0u8; window + usize::try_from(rate).expect("rate fits usize") * 2];
    assert_eq!(final_prompt(transcript, &outside, rate, 200), "");
    // A canonical WAV header is container, not audio.
    let wav = capture::wav_bytes(&inside, rate);
    assert_eq!(final_prompt(transcript, &wav, rate, 200), transcript);
    // Short recordings keep the transcript tail as before.
    let short = vec![0u8; 2 * usize::try_from(rate).expect("rate fits usize") * 2];
    assert_eq!(final_prompt("你好世界", &short, rate, 2), "世界");
}

/// Reads one HTTP request: `(Content-Length, prompt field present)`.
fn read_request(sock: &mut std::net::TcpStream) -> Option<(usize, bool)> {
    const PROMPT_FIELD: &[u8] = b"name=\"prompt\"";
    let mut data = Vec::new();
    let mut chunk = [0u8; 65_536];
    loop {
        let n = sock.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&chunk[..n]);
        let Some(header_end) = data.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&data[..header_end]).to_string();
        let content_length = head
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .next()?;
        let body_start = header_end + 4;
        let body_end = body_start.saturating_add(content_length);
        if data.len() < body_end {
            continue;
        }
        let body = &data[body_start..body_end];
        return Some((
            content_length,
            body.windows(PROMPT_FIELD.len())
                .any(|window| window == PROMPT_FIELD),
        ));
    }
}

#[test]
fn long_recording_final_request_omits_the_live_prompt() {
    use std::sync::Mutex;
    let rate = 16_000u32;
    let window = 30 * usize::try_from(rate).expect("rate fits usize") * 2;
    let dir = std::env::temp_dir().join(format!("ior-live-long-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    // 31 s: clearly past the 30 s live window.
    let wav = capture::wav_bytes(
        &vec![0u8; window + usize::try_from(rate).expect("rate fits usize") * 2],
        rate,
    );
    let path = dir.join("long.wav");
    std::fs::write(&path, &wav).expect("write wav");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(Mutex::new(Vec::<(usize, bool)>::new()));
    let seen = Arc::clone(&requests);
    let done = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&done);
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).expect("nonblocking");
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut sock, _)) => {
                    let _ = sock.set_nonblocking(false);
                    let Some((len, has_prompt)) = read_request(&mut sock) else {
                        continue;
                    };
                    seen.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((len, has_prompt));
                    let body = "实时部分";
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(response.as_bytes());
                }
                Err(ref err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let mut config = Config::default();
    config.voice.capture_command = format!("cat {}", path.display());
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
    let _ = run(&settings, &signals, "sys", &tx);
    while rx.try_recv().is_ok() {}
    std::thread::sleep(std::time::Duration::from_millis(300));
    done.store(true, Ordering::SeqCst);
    server.join().expect("server thread");

    let requests = requests.lock().unwrap_or_else(|e| e.into_inner());
    let (final_len, final_has_prompt) = requests
        .iter()
        .max_by_key(|(len, _)| *len)
        .copied()
        .expect("at least the final request");
    assert!(
        !final_has_prompt,
        "the >30 s final request must omit prompt: {requests:?}"
    );
    assert!(
        requests.iter().any(|(len, _)| *len < final_len),
        "live rounds were served too: {requests:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
