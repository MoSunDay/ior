//! Tests for [`crate::http`]: URL/request parsing, response decoding,
//! chunked/body-encoder streaming, truncation detection, the overall deadline
//! and `should_stop` cancellation against local stub servers.

use super::*;

#[test]
fn get_hits_the_target_and_reads_the_response() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let n = sock.read(&mut got).expect("read");
        let text = String::from_utf8_lossy(&got[..n]).to_string();
        assert!(
            text.starts_with("GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:"),
            "{text}"
        );
        assert!(text.contains("Connection: close"));
        let body = r#"{"object":"list","data":[{"id":"m"}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(response.as_bytes()).expect("write");
    });
    let url = parse_url(&format!("http://127.0.0.1:{port}/v1/models")).unwrap();
    let response = get(&url, &[], 2_000).expect("get");
    assert_eq!(response.status, 200);
    assert!(response.body.contains("\"id\":\"m\""));
    server.join().expect("server thread");
}

#[test]
fn parses_urls_with_and_without_ports() {
    assert_eq!(
        parse_url("http://node02:8000/v1/audio/transcriptions").unwrap(),
        Url {
            https: false,
            host: "node02".into(),
            port: 8000,
            path: "/v1/audio/transcriptions".into()
        }
    );
    assert_eq!(
        parse_url("http://10.0.0.2/asr").unwrap(),
        Url {
            https: false,
            host: "10.0.0.2".into(),
            port: 80,
            path: "/asr".into()
        }
    );
    let https_default = parse_url("https://api.openai.com/v1/chat/completions").unwrap();
    assert_eq!(
        https_default,
        Url {
            https: true,
            host: "api.openai.com".into(),
            port: 443,
            path: "/v1/chat/completions".into()
        }
    );
    assert_eq!(
        https_default.to_url_string(),
        "https://api.openai.com/v1/chat/completions"
    );
    let https_custom = parse_url("https://node02:8443/v1/models").unwrap();
    assert_eq!(https_custom.port, 8443);
    assert_eq!(
        https_custom.to_url_string(),
        "https://node02:8443/v1/models"
    );
    assert_eq!(
        parse_url("http://node02").unwrap().path,
        "/",
        "missing path defaults to /"
    );
    assert!(parse_url("ftp://node02:8000/v1").is_err());
    assert!(parse_url("node02:8000").is_err());
    assert!(parse_url("http://node02:notaport/").is_err());
    assert!(parse_url("http://:8000/").is_err());
    assert!(parse_url("https://").is_err());
    assert!(parse_url("https://api.example.com/v1\n").is_err());
}

#[test]
fn builds_a_well_formed_post_request() {
    let url = parse_url("http://node02:8000/v1/audio/transcriptions").unwrap();
    let headers = vec![("Authorization".to_string(), "Bearer k".to_string())];
    let request = build_request_bytes(&url, "audio/wav", &headers, b"RIFF");
    let text = String::from_utf8(request.clone()).unwrap();
    assert!(text.starts_with(
        "POST /v1/audio/transcriptions HTTP/1.1\r\nHost: node02:8000\r\n\
         Content-Type: audio/wav\r\nContent-Length: 4\r\nConnection: close\r\n\
         Authorization: Bearer k\r\n\r\n"
    ));
    assert_eq!(&request[request.len() - 4..], b"RIFF");
}

#[test]
fn parses_content_length_and_chunked_responses() {
    let direct = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello!!";
    assert_eq!(
        parse_response(direct).unwrap(),
        Response {
            status: 200,
            body: "hello".into()
        }
    );

    let chunked = b"HTTP/1.1 201 Created\r\nTransfer-Encoding: chunked\r\n\r\n\
                   3\r\nabc\r\n5\r\n def!\r\n0\r\n\r\n";
    assert_eq!(
        parse_response(chunked).unwrap(),
        Response {
            status: 201,
            body: "abc def!".into()
        }
    );
}

#[test]
fn partial_responses_error_until_complete() {
    let partial = b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nshort";
    assert!(parse_response(partial).is_err());
    assert!(parse_response(b"HTTP/1.1 200 OK\r\n").is_err());
    assert!(parse_response(b"garbage\r\n\r\n").is_err());
}

#[test]
fn post_to_a_refused_port_fails_fast_with_context() {
    // Port 1 on loopback: connection refused -> Err, not a panic.
    let req = Post {
        url: parse_url("http://127.0.0.1:1/v1/audio/transcriptions").unwrap(),
        content_type: "audio/wav".into(),
        headers: Vec::new(),
        body: Vec::new(),
        timeout_ms: 500,
    };
    let err = post(&req).unwrap_err();
    assert!(err.contains("connect"), "unexpected error: {err}");
}

#[test]
fn body_decoder_streams_chunked_data_across_arbitrary_splits() {
    let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
    let mut decoder = BodyDecoder::new(true, None);
    let mut body = Vec::new();
    let mut seen = Vec::new();
    {
        let mut on_body = |chunk: &[u8]| {
            seen.push(String::from_utf8_lossy(chunk).to_string());
            true
        };
        // One byte at a time: the state machine must not assume a whole
        // chunk-size line or chunk arrives together. Feeding the last
        // byte of the terminating 0-chunk closes the body.
        for byte in raw {
            if !decoder.feed(&[*byte], &mut on_body, &mut body) {
                break;
            }
        }
        assert!(decoder.is_complete());
        // Further feeds are ignored after the terminating 0-chunk.
        assert!(!decoder.feed(b"garbage", &mut on_body, &mut body));
    }
    assert_eq!(String::from_utf8_lossy(&body), "hello world");
    let joined: String = seen.concat();
    assert_eq!(joined, "hello world");
    assert!(decoder.is_complete());
}

#[test]
fn body_decoder_stops_when_the_callback_says_so() {
    let mut decoder = BodyDecoder::new(true, None);
    let mut body = Vec::new();
    let mut calls = 0;
    let mut on_body = |_chunk: &[u8]| {
        calls += 1;
        false
    };
    assert!(!decoder.feed(b"3\r\nabc\r\n", &mut on_body, &mut body));
    assert_eq!(calls, 1);
    assert!(decoder.is_complete());
}

#[test]
fn body_decoder_handles_content_length_and_eof_bodies() {
    let mut decoder = BodyDecoder::new(false, Some(5));
    let mut body = Vec::new();
    let mut on_body = |_: &[u8]| true;
    assert!(decoder.feed(b"ab", &mut on_body, &mut body));
    assert!(!decoder.feed(b"cde", &mut on_body, &mut body));
    assert_eq!(body, b"abcde");

    let mut decoder = BodyDecoder::new(false, None);
    let mut body = Vec::new();
    assert!(decoder.feed(b"eof", &mut on_body, &mut body));
    assert_eq!(body, b"eof");
}

#[test]
fn post_stream_reads_chunked_sse_and_can_stop_early() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        sock.write_all(head.as_bytes()).expect("write");
        sock.write_all(b"9\r\ndata: a\n\n\r\n").expect("write");
        std::thread::sleep(Duration::from_millis(100));
        sock.write_all(b"9\r\ndata: b\n\n\r\n0\r\n\r\n")
            .expect("write");
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/chat/completions")).unwrap(),
        content_type: "application/json".into(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        timeout_ms: 2_000,
    };
    let mut seen = Vec::new();
    let response = post_stream(&req, &mut |chunk| {
        seen.push(String::from_utf8_lossy(chunk).to_string());
        true
    })
    .expect("stream");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, "data: a\n\ndata: b\n\n");
    assert_eq!(
        seen,
        vec!["data: a\n\n".to_string(), "data: b\n\n".to_string()]
    );
    server.join().expect("server thread");
}

#[test]
fn post_stream_reports_a_truncated_chunked_body() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        // One chunk, then the connection closes: no terminating
        // 0-chunk. The body is truncated, not complete.
        sock.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n")
            .expect("write");
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/chat/completions")).unwrap(),
        content_type: "application/json".into(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        timeout_ms: 2_000,
    };
    let err = post_stream(&req, &mut |_| true).unwrap_err();
    assert!(err.contains("mid-chunked-body"), "{err}");
    server.join().expect("server thread");
}

#[test]
fn post_stream_reports_a_truncated_content_length_body() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort")
            .expect("write");
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")).unwrap(),
        content_type: "audio/wav".into(),
        headers: Vec::new(),
        body: Vec::new(),
        timeout_ms: 2_000,
    };
    let err = post_stream(&req, &mut |_| true).unwrap_err();
    assert!(err.contains("content-length"), "{err}");
    server.join().expect("server thread");
}

#[test]
fn post_stream_accepts_an_eof_delimited_body() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        // No Content-Length, no chunked: EOF is the delimiter.
        sock.write_all(b"HTTP/1.1 200 OK\r\n\r\nraw transcript")
            .expect("write");
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")).unwrap(),
        content_type: "audio/wav".into(),
        headers: Vec::new(),
        body: Vec::new(),
        timeout_ms: 2_000,
    };
    let response = post_stream(&req, &mut |_| true).expect("eof body");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, "raw transcript");
    server.join().expect("server thread");
}

#[test]
fn post_stream_honors_should_stop_between_reads() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        sock.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n")
            .expect("write");
        std::thread::sleep(Duration::from_millis(1_000)); // stall
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/chat/completions")).unwrap(),
        content_type: "application/json".into(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        timeout_ms: 5_000,
    };
    let mut calls = 0;
    let started = Instant::now();
    let response = post_stream_until(&req, &mut |_| true, &mut || {
        calls += 1;
        calls > 1 // stop on the first between-reads poll
    })
    .expect("partial body");
    assert_eq!(response.body, "hello");
    assert!(
        started.elapsed() < Duration::from_millis(800),
        "stop must interrupt the stalled read"
    );
    server.join().expect("server thread");
}

#[test]
fn post_stream_enforces_the_overall_deadline() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        // Drip one byte at a time: every individual read is fast, so
        // only the absolute deadline can end the request.
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n")
            .expect("write");
        for _ in 0..20 {
            if sock.write_all(b"x").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/chat/completions")).unwrap(),
        content_type: "application/json".into(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        timeout_ms: 300,
    };
    let started = Instant::now();
    let err = post_stream(&req, &mut |_| true).unwrap_err();
    assert!(err.contains("timed out after 300 ms"), "{err}");
    assert!(
        started.elapsed() < Duration::from_millis(1_500),
        "deadline must bound the whole exchange"
    );
    server.join().expect("server thread");
}

#[test]
fn post_until_interrupts_a_stalled_response() {
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 4096];
        let _ = sock.read(&mut got);
        std::thread::sleep(Duration::from_millis(1_500));
    });
    let stop = Arc::new(AtomicBool::new(false));
    let trigger = Arc::clone(&stop);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        trigger.store(true, Ordering::Relaxed);
    });
    let req = Post {
        url: parse_url(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")).unwrap(),
        content_type: "audio/wav".into(),
        headers: Vec::new(),
        body: Vec::new(),
        timeout_ms: 5_000,
    };
    let started = Instant::now();
    let err = post_until(&req, &mut || stop.load(Ordering::Relaxed)).unwrap_err();
    assert!(err.contains("http recv: stopped"), "{err}");
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "should_stop must interrupt the stalled post"
    );
    server.join().expect("server thread");
}

#[test]
fn post_debug_hides_header_values_and_body() {
    let req = Post {
        url: parse_url("http://node02:8000/v1/audio/transcriptions").unwrap(),
        content_type: "multipart/form-data".into(),
        headers: vec![(
            "Authorization".to_string(),
            "Bearer sk-test-secret".to_string(),
        )],
        body: b"secret audio bytes".to_vec(),
        timeout_ms: 1_000,
    };
    let rendered = format!("{req:?}");
    assert!(rendered.contains("Authorization"), "{rendered}");
    assert!(rendered.contains("body_len: 18"), "{rendered}");
    assert!(!rendered.contains("sk-test-secret"), "{rendered}");
    assert!(!rendered.contains("secret audio"), "{rendered}");
}
