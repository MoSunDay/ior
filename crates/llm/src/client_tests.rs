//! Tests for [`crate::client`]: stub servers for the blocking and the
//! streaming completion paths, timeouts, URL validation and auth.

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

/// Accepts one connection, drains the request and answers `response`.
fn stub(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let n = sock.read(&mut got).expect("read");
        sock.write_all(response.as_bytes()).expect("write");
        String::from_utf8_lossy(&got[..n]).to_string()
    });
    (format!("http://{addr}/v1/chat/completions"), server)
}

fn client(endpoint: String, timeout_ms: u64) -> ChatClient {
    ChatClient::new(
        endpoint,
        "Qwen/Qwen2.5-7B-Instruct",
        "IOR_LLM_NEVER_SET",
        timeout_ms,
        256,
    )
}

fn session() -> ChatSession {
    session::with_transcript(&session::new("sys"), "你好 世界")
}

#[test]
fn complete_posts_the_session_and_returns_content() {
    let body = r#"{"choices":[{"message":{"role":"assistant","content":"你好，世界。"}}]}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let response: &'static str = Box::leak(response.into_boxed_str());
    let (endpoint, server) = stub(response);
    let client = client(endpoint, 2_000);
    assert_eq!(client.complete(&session(), 2_000).unwrap(), "你好，世界。");
    let sent = server.join().expect("server thread");
    assert!(
        sent.starts_with("POST /v1/chat/completions HTTP/1.1"),
        "{sent}"
    );
    assert!(sent.contains("application/json"), "{sent}");
    assert!(
        sent.contains(r#""model":"Qwen/Qwen2.5-7B-Instruct""#),
        "{sent}"
    );
    assert!(
        sent.contains(r#""role":"user","content":"你好 世界""#),
        "{sent}"
    );
    assert!(sent.contains("\"max_tokens\":256"), "{sent}");
}

#[test]
fn non_200_is_an_error_with_status_and_body() {
    let response = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 5\r\n\r\nboom!";
    let (endpoint, server) = stub(response);
    let err = client(endpoint, 2_000)
        .complete(&session(), 2_000)
        .unwrap_err();
    assert!(err.starts_with("llm http 500: boom!"), "{err}");
    server.join().expect("server thread");
}

#[test]
fn empty_content_is_an_error() {
    let body = r#"{"choices":[{"message":{}}]}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let response: &'static str = Box::leak(response.into_boxed_str());
    let (endpoint, server) = stub(response);
    let err = client(endpoint, 2_000)
        .complete(&session(), 2_000)
        .unwrap_err();
    assert!(err.contains("no content"), "{err}");
    server.join().expect("server thread");
}

#[test]
fn a_slow_server_times_out_instead_of_hanging() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let _ = sock.read(&mut got);
        std::thread::sleep(Duration::from_millis(600)); // longer than the budget
    });
    let client = client(format!("http://{addr}/v1/chat/completions"), 200);
    let err = client.complete(&session(), 200).unwrap_err();
    assert!(
        err.contains("http recv") || err.contains("timed out"),
        "{err}"
    );
}

#[test]
fn live_timeout_is_bounded_by_the_final_budget() {
    let client = ChatClient::new("http://x/y", "m", "K", 15_000, 256);
    assert_eq!(client.live_timeout_ms(2_000), 6_000);
    assert_eq!(client.live_timeout_ms(10_000), 15_000);
    assert_eq!(client.live_timeout_ms(100), 2_000);
    let tiny = ChatClient::new("http://x/y", "m", "K", 1_000, 256);
    assert_eq!(tiny.live_timeout_ms(10_000), 1_000);
}

#[test]
fn an_invalid_endpoint_reports_the_url_rule() {
    let client = ChatClient::new("ftp://node02/v1/chat/completions", "m", "K", 1_000, 8);
    let err = client.complete(&session(), 1_000).unwrap_err();
    assert!(err.contains("http:// or https:// only"), "{err}");
}

/// Accepts one connection, drains the request and streams `events`
/// as chunked SSE, one chunk per event.
fn sse_stub(events: &'static [&'static str]) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let n = sock.read(&mut got).expect("read");
        sock.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .expect("write");
        for event in events {
            let chunk = format!("{:x}\r\n{event}\r\n", event.len() + 1);
            let _ = sock.write_all(chunk.as_bytes());
        }
        let _ = sock.write_all(b"0\r\n\r\n");
        String::from_utf8_lossy(&got[..n]).to_string()
    });
    (format!("http://{addr}/v1/chat/completions"), server)
}

#[test]
fn complete_stream_emits_each_delta_and_returns_the_full_answer() {
    let (endpoint, server) = sse_stub(&[
        "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"x\",\"content\":\"，世界\"}}]}\n\n",
        "data: [DONE]\n\n",
    ]);
    let client = client(endpoint, 2_000);
    let mut deltas = Vec::new();
    let answer = client
        .complete_stream(
            &session(),
            2_000,
            |delta| deltas.push(delta.to_string()),
            || false,
        )
        .expect("stream");
    assert_eq!(answer, "你好，世界");
    assert_eq!(deltas, vec!["你好".to_string(), "，世界".to_string()]);
    let sent = server.join().expect("server thread");
    assert!(sent.contains("\"stream\":true"), "{sent}");
}

#[test]
fn complete_sends_the_configured_key_over_the_environment() {
    let body = r#"{"choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let response: &'static str = Box::leak(response.into_boxed_str());
    let (endpoint, server) = stub(response);
    std::env::set_var("IOR_LLM_PRIORITY_KEY", "from-env");
    let sent = client(endpoint, 2_000)
        .with_api_key(" from-config ")
        .complete(&session(), 2_000)
        .expect("content");
    assert_eq!(sent, "ok");
    std::env::remove_var("IOR_LLM_PRIORITY_KEY");
    let request = server.join().expect("server thread");
    assert!(
        request.contains("Authorization: Bearer from-config"),
        "{request}"
    );
}

#[test]
fn complete_stream_stops_when_the_caller_asks() {
    let (endpoint, server) = sse_stub(&[
        "data: {\"choices\":[{\"delta\":{\"content\":\"一\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"二\"}}]}\n\n",
    ]);
    let client = client(endpoint, 2_000);
    let mut deltas = Vec::new();
    let count = std::cell::Cell::new(0usize);
    let answer = client
        .complete_stream(
            &session(),
            2_000,
            |delta| {
                deltas.push(delta.to_string());
                count.set(count.get() + 1);
            },
            || count.get() > 0,
        )
        .expect("stream");
    assert_eq!(answer, "一");
    assert_eq!(deltas, vec!["一".to_string()]);
    let _ = server.join();
}

#[test]
fn complete_stream_rejects_a_stream_without_done() {
    // The terminating 0-chunk arrives, but no `data: [DONE]`: the answer
    // is truncated and must not be committed as if it were complete.
    let (endpoint, server) =
        sse_stub(&["data: {\"choices\":[{\"delta\":{\"content\":\"半\"}}]}\n\n"]);
    let client = client(endpoint, 2_000);
    let err = client
        .complete_stream(&session(), 2_000, |_| {}, || false)
        .unwrap_err();
    assert!(err.contains("[DONE]"), "{err}");
    server.join().expect("server thread");
}

#[test]
fn complete_stream_stops_immediately_at_done() {
    // A server/proxy that lingers after emitting `data: [DONE]` must not
    // stall the caller until EOF or timeout.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut got = vec![0u8; 65_536];
        let _ = sock.read(&mut got);
        let payload =
            "data: {\"choices\":[{\"delta\":{\"content\":\"好了\"}}]}\n\ndata: [DONE]\n\n";
        let chunk = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{payload}\r\n",
            payload.len()
        );
        sock.write_all(chunk.as_bytes()).expect("write");
        // No terminating 0-chunk and no close for 1.5 s.
        std::thread::sleep(Duration::from_millis(1_500));
    });
    let client = client(format!("http://{addr}/v1/chat/completions"), 5_000);
    let started = std::time::Instant::now();
    let answer = client
        .complete_stream(&session(), 5_000, |_| {}, || false)
        .expect("done stops reading");
    assert_eq!(answer, "好了");
    assert!(
        started.elapsed() < Duration::from_millis(800),
        "must return as soon as [DONE] arrives"
    );
    let _ = server.join();
}

#[test]
fn complete_stream_reports_non_200_and_empty_streams() {
    let body = "nope";
    let response = format!(
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let response: &'static str = Box::leak(response.into_boxed_str());
    let (endpoint, server) = stub(response);
    let err = client(endpoint, 2_000)
        .complete_stream(&session(), 2_000, |_| {}, || false)
        .unwrap_err();
    assert!(err.starts_with("llm http 503: nope"), "{err}");
    server.join().expect("server thread");

    let (endpoint, server) = sse_stub(&["data: [DONE]\n\n"]);
    let err = client(endpoint, 2_000)
        .complete_stream(&session(), 2_000, |_| {}, || false)
        .unwrap_err();
    assert!(err.contains("no content"), "{err}");
    server.join().expect("server thread");
}
