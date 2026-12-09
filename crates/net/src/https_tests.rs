//! Hermetic tests for [`crate::https`]: curl config escaping, interim header
//! skipping, Bearer auth via stdin pipe, streaming SSE with early stop,
//! cancellation, deadline enforcement and truncation detection.

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[test]
fn curl_config_escapes_values_and_rejects_control_chars() {
    let headers = vec![(
        "Authorization".to_string(),
        "Bearer sk-\"a\"\\b".to_string(),
    )];
    let req = CurlRequest {
        method: Method::Post,
        url: "https://api.example.com/v1/chat/completions".to_string(),
        content_type: Some("application/json"),
        headers: &headers,
        body: b"{}",
        timeout_ms: 5_000,
    };
    let cfg = build_curl_config(&req, Some(Path::new("/tmp/body.bin"))).expect("cfg");
    assert!(cfg.contains("url = \"https://api.example.com/v1/chat/completions\"\n"));
    assert!(cfg.contains("header = \"Expect:\"\n"));
    assert!(cfg.contains("header = \"Content-Type: application/json\"\n"));
    assert!(cfg.contains("header = \"Authorization: Bearer sk-\\\"a\\\"\\\\b\"\n"));
    assert!(cfg.contains("data-binary = \"@/tmp/body.bin\"\n"));

    let bad_headers = vec![(
        "Authorization".to_string(),
        "Bearer a\r\nEvil: 1".to_string(),
    )];
    let bad = CurlRequest {
        headers: &bad_headers,
        ..req
    };
    assert!(build_curl_config(&bad, None).is_err());
}

#[test]
fn parse_curl_headers_handles_http2_and_skips_1xx_blocks() {
    let h2 = b"HTTP/2 200 \r\ncontent-type: text/plain\r\n\r\nhello";
    let (status, off) = parse_curl_headers(h2).unwrap().unwrap();
    assert_eq!(status, 200);
    assert_eq!(&h2[off..], b"hello");

    let with_100 =
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 201 Created\r\nContent-Length: 2\r\n\r\nok";
    let (status, off) = parse_curl_headers(with_100).unwrap().unwrap();
    assert_eq!(status, 201);
    assert_eq!(&with_100[off..], b"ok");

    assert_eq!(parse_curl_headers(b"HTTP/1.1 200 OK\r\n").unwrap(), None);
}

#[test]
fn curl_get_and_post_send_bearer_header_over_stdin_config() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        // 1. GET with Bearer header
        let (mut sock, _) = listener.accept().expect("accept get");
        let mut buf = vec![0u8; 4096];
        let n = sock.read(&mut buf).expect("read get");
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(text.starts_with("GET /v1/models HTTP/1.1"), "{text}");
        assert!(text.contains("Authorization: Bearer sk-get"), "{text}");
        let body = r#"{"data":[{"id":"whisper-1"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(resp.as_bytes()).expect("write get");

        // 2. POST with binary body + Content-Type + Bearer header
        let (mut sock, _) = listener.accept().expect("accept post");
        let mut req_bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = sock.read(&mut chunk).expect("read post");
            if n == 0 {
                break;
            }
            req_bytes.extend_from_slice(&chunk[..n]);
            if req_bytes.windows(11).any(|w| w == b"payload-123") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&req_bytes);
        assert!(
            text.starts_with("POST /v1/chat/completions HTTP/1.1"),
            "{text}"
        );
        assert!(text.contains("Authorization: Bearer sk-post"), "{text}");
        assert!(text.contains("Content-Type: application/json"), "{text}");
        let resp = "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndone";
        sock.write_all(resp.as_bytes()).expect("write post");
    });

    let get_url = Url {
        https: false,
        host: "127.0.0.1".into(),
        port,
        path: "/v1/models".into(),
    };
    let get_resp = get(
        &get_url,
        &[("Authorization".into(), "Bearer sk-get".into())],
        2_000,
    )
    .expect("curl get");
    assert_eq!(get_resp.status, 200);
    assert!(get_resp.body.contains("whisper-1"));

    let post_req = Post {
        url: Url {
            https: false,
            host: "127.0.0.1".into(),
            port,
            path: "/v1/chat/completions".into(),
        },
        content_type: "application/json".into(),
        headers: vec![("Authorization".into(), "Bearer sk-post".into())],
        body: b"{\"text\":\"payload-123\"}".to_vec(),
        timeout_ms: 2_000,
    };
    let post_resp = post_until(&post_req, &mut || false).expect("curl post");
    assert_eq!(post_resp.status, 200);
    assert_eq!(post_resp.body, "done");
    server.join().expect("server");
}

#[test]
fn curl_stream_delivers_chunks_and_stops_when_callback_returns_false() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf);
        let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        sock.write_all(head.as_bytes()).expect("head");
        sock.write_all(b"e\r\ndata: [DONE]\n\n\r\n").expect("chunk");
        // Keep connection open: callback returning false must end the request.
        std::thread::sleep(Duration::from_millis(1_500));
    });

    let req = Post {
        url: Url {
            https: false,
            host: "127.0.0.1".into(),
            port,
            path: "/v1/chat/completions".into(),
        },
        content_type: "application/json".into(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        timeout_ms: 5_000,
    };
    let started = Instant::now();
    let mut seen = String::new();
    let resp = post_stream_until(
        &req,
        &mut |chunk| {
            seen.push_str(&String::from_utf8_lossy(chunk));
            !seen.contains("[DONE]")
        },
        &mut || false,
    )
    .expect("stream stop");
    assert_eq!(resp.status, 200);
    assert!(seen.contains("[DONE]"), "{seen}");
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "callback false must stop without waiting for server close"
    );
    server.join().expect("server");
}

#[test]
fn curl_honors_should_stop_and_reports_truncation() {
    // 1. should_stop interrupts a stalled POST promptly.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf);
        std::thread::sleep(Duration::from_millis(1_500));
    });
    let stop = Arc::new(AtomicBool::new(false));
    let trigger = Arc::clone(&stop);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        trigger.store(true, Ordering::Relaxed);
    });
    let req = Post {
        url: Url {
            https: false,
            host: "127.0.0.1".into(),
            port,
            path: "/v1/audio/transcriptions".into(),
        },
        content_type: "audio/wav".into(),
        headers: Vec::new(),
        body: b"RIFF".to_vec(),
        timeout_ms: 5_000,
    };
    let started = Instant::now();
    let err = post_until(&req, &mut || stop.load(Ordering::Relaxed)).unwrap_err();
    assert!(err.contains("stopped"), "{err}");
    assert!(started.elapsed() < Duration::from_millis(900));
    server.join().expect("server");

    // 2. Truncated Content-Length body fails via non-zero curl exit.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf);
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort")
            .expect("write");
    });
    let req = Post {
        url: Url {
            https: false,
            host: "127.0.0.1".into(),
            port,
            path: "/v1/chat/completions".into(),
        },
        content_type: "application/json".into(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        timeout_ms: 2_000,
    };
    let err = post_until(&req, &mut || false).unwrap_err();
    assert!(err.contains("http curl:"), "{err}");
    server.join().expect("server");
}

#[test]
fn curl_post_preserves_binary_payload_byte_for_byte() {
    let payload: Vec<u8> = vec![
        b'R', b'I', b'F', b'F', 0x00, 0x01, b'\r', b'\n', 0xFF, 0xFE, 0x00, b'X',
    ];
    let expected = payload.clone();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = sock.read(&mut buf).expect("read");
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                if raw.len() >= pos + 4 + expected.len() {
                    assert_eq!(&raw[pos + 4..pos + 4 + expected.len()], expected.as_slice());
                    break;
                }
            }
        }
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("write");
    });
    let req = Post {
        url: Url {
            https: false,
            host: "127.0.0.1".into(),
            port,
            path: "/v1/audio/transcriptions".into(),
        },
        content_type: "application/octet-stream".into(),
        headers: Vec::new(),
        body: payload,
        timeout_ms: 2_000,
    };
    let resp = post_until(&req, &mut || false).expect("binary post");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.body, "ok");
    server.join().expect("server");
}
