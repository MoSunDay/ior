//! Minimal HTTP/1.1 client over `std::net`: enough for one-shot POSTs to
//! a LAN ASR/LLM box. Plain `http://` only (no TLS; the services are
//! trusted-LAN by design, see docs/NODE04-DEPLOY.md). Requests are pure
//! byte builders and response parsing is a pure function, so both are
//! unit-testable without a server.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Parsed `http://host[:port]/path` URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// Host name or IP (no scheme, no port).
    pub host: String,
    /// Port, 80 when absent in the URL.
    pub port: u16,
    /// Request target including the query string, `/` when absent.
    pub path: String,
}

/// Parses an `http://` URL. `https://` is rejected: this client has no
/// TLS and failing loudly beats silently downgrading.
pub fn parse_url(url: &str) -> Result<Url, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("http client speaks http:// only, got {url:?}"))?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let authority = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority); // drop userinfo if present
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>()
                .map_err(|_| format!("bad port in {url:?}"))?,
        ),
        None => (authority, 80),
    };
    if host.is_empty() {
        return Err(format!("missing host in {url:?}"));
    }
    Ok(Url {
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

/// One POST request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    /// Target URL (http:// only).
    pub url: Url,
    /// `Content-Type` header value.
    pub content_type: String,
    /// Extra headers, e.g. `Authorization` (added after Host/Content-*).
    pub headers: Vec<(String, String)>,
    /// Body bytes.
    pub body: Vec<u8>,
    /// Connect/read/write timeout per operation, in milliseconds.
    pub timeout_ms: u64,
}

/// An HTTP response: status code plus decoded body (UTF-8, lossy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// Status code, e.g. 200.
    pub status: u16,
    /// Body decoded lossily to UTF-8.
    pub body: String,
}

/// Sends `req` and waits for the full response. Errors carry a short
/// `what failed` prefix for the journal.
pub fn post(req: &Post) -> Result<Response, String> {
    let request = build_request_bytes(&req.url, &req.content_type, &req.headers, &req.body);
    exchange(&req.url, &request, req.timeout_ms)
}

/// Streams a POST response: `on_body` receives each decoded body chunk as
/// it arrives (chunked transfer coding or `Content-Length`), and returning
/// `false` stops reading early (the connection is dropped). Returns the
/// status and the body received so far; errors carry a short `what failed`
/// prefix for the journal.
pub fn post_stream(req: &Post, on_body: &mut dyn FnMut(&[u8]) -> bool) -> Result<Response, String> {
    let request = build_request_bytes(&req.url, &req.content_type, &req.headers, &req.body);
    let addr = (req.url.host.as_str(), req.url.port)
        .to_socket_addrs()
        .map_err(|err| format!("asr dns {}: {err}", req.url.host))?
        .next()
        .ok_or_else(|| format!("asr host {} resolved to nothing", req.url.host))?;
    let timeout = Duration::from_millis(req.timeout_ms);
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("asr connect {addr}: {err}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|err| format!("asr socket: {err}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|err| format!("asr socket: {err}"))?;
    stream
        .write_all(&request)
        .map_err(|err| format!("asr send: {err}"))?;

    let mut raw: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(idx) = find_subslice(&raw, b"\r\n\r\n") {
            break idx + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err("asr recv: closed before headers".to_string()),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(format!("asr recv: {err}")),
        }
    };
    let head = std::str::from_utf8(&raw[..header_end - 4])
        .map_err(|_| "response headers not UTF-8".to_string())?;
    let (status, content_length, chunked) = parse_head(head)?;
    let mut decoder = BodyDecoder::new(chunked, content_length);
    let mut body = Vec::new();
    let rest = &raw[header_end..];
    if !rest.is_empty() && !decoder.feed(rest, on_body, &mut body) {
        return Ok(finish_body(status, body));
    }
    if !decoder.is_complete() {
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if !decoder.feed(&chunk[..n], on_body, &mut body) {
                        break;
                    }
                    if decoder.is_complete() {
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(format!("asr recv: {err}")),
            }
        }
    }
    Ok(finish_body(status, body))
}

fn finish_body(status: u16, body: Vec<u8>) -> Response {
    Response {
        status,
        body: String::from_utf8_lossy(&body).to_string(),
    }
}

/// Status, `Content-Length` and chunked flag from a response head.
fn parse_head(head: &str) -> Result<(u16, Option<usize>, bool), String> {
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("empty response")?;
    let status = status_line
        .split_ascii_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("bad status line {status_line:?}"))?;
    let mut content_length = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "content-length" {
            content_length = value.parse::<usize>().ok();
        } else if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    Ok((status, content_length, chunked))
}

/// Incremental body decoder for chunked transfer coding or a plain
/// `Content-Length` body. `feed` calls `on_body` with each decoded chunk
/// and returns `false` once the response is complete or the callback
/// asked to stop reading.
#[derive(Debug)]
struct BodyDecoder {
    chunked: bool,
    content_length: Option<usize>,
    state: ChunkState,
    remaining: usize,
    buf: Vec<u8>,
    done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkState {
    Size,
    Data,
    AfterData,
}

impl BodyDecoder {
    fn new(chunked: bool, content_length: Option<usize>) -> Self {
        BodyDecoder {
            chunked,
            content_length,
            state: ChunkState::Size,
            remaining: 0,
            buf: Vec::new(),
            done: false,
        }
    }

    fn is_complete(&self) -> bool {
        self.done
    }

    /// Feeds raw body bytes; returns `false` to stop reading.
    fn feed(
        &mut self,
        bytes: &[u8],
        on_body: &mut dyn FnMut(&[u8]) -> bool,
        body: &mut Vec<u8>,
    ) -> bool {
        if self.done {
            return false;
        }
        if !self.chunked {
            let take = self.content_length.map_or(bytes.len(), |len| {
                len.saturating_sub(body.len()).min(bytes.len())
            });
            if take == 0 {
                self.done = true;
                return false;
            }
            body.extend_from_slice(&bytes[..take]);
            if !on_body(&bytes[..take]) {
                self.done = true;
                return false;
            }
            if self.content_length.is_some_and(|len| body.len() >= len) {
                self.done = true;
                return false;
            }
            return true;
        }
        self.buf.extend_from_slice(bytes);
        loop {
            match self.state {
                ChunkState::Size => {
                    let Some(line_end) = find_subslice(&self.buf, b"\r\n") else {
                        return true;
                    };
                    let size_text = std::str::from_utf8(&self.buf[..line_end])
                        .unwrap_or("")
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim();
                    let Ok(size) = usize::from_str_radix(size_text, 16) else {
                        self.done = true;
                        return false;
                    };
                    self.buf.drain(..line_end + 2);
                    if size == 0 {
                        self.done = true;
                        return false;
                    }
                    self.remaining = size;
                    self.state = ChunkState::Data;
                }
                ChunkState::Data => {
                    if self.buf.is_empty() {
                        return true;
                    }
                    let take = self.remaining.min(self.buf.len());
                    let chunk: Vec<u8> = self.buf.drain(..take).collect();
                    body.extend_from_slice(&chunk);
                    self.remaining -= take;
                    if !on_body(&chunk) {
                        self.done = true;
                        return false;
                    }
                    if self.remaining == 0 {
                        self.state = ChunkState::AfterData;
                    }
                }
                ChunkState::AfterData => {
                    if self.buf.is_empty() {
                        return true;
                    }
                    if self.buf[0] == b'\n' {
                        self.buf.remove(0);
                        self.state = ChunkState::Size;
                        continue;
                    }
                    if self.buf[0] == b'\r' {
                        if self.buf.len() < 2 {
                            return true;
                        }
                        if self.buf[1] == b'\n' {
                            self.buf.drain(..2);
                            self.state = ChunkState::Size;
                            continue;
                        }
                        self.buf.remove(0);
                        continue;
                    }
                    // Tolerate a missing CRLF between chunks.
                    self.state = ChunkState::Size;
                }
            }
        }
    }
}

/// One GET request with extra headers and no body (e.g. `/v1/models`
/// discovery). Same error style as [`post`].
pub fn get(url: &Url, headers: &[(String, String)], timeout_ms: u64) -> Result<Response, String> {
    let host = if url.port == 80 {
        url.host.clone()
    } else {
        format!("{}:{}", url.host, url.port)
    };
    let mut head = format!(
        "GET {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n",
        url.path
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    exchange(url, head.as_bytes(), timeout_ms)
}

/// Connects, writes `request`, reads until a complete response parses.
fn exchange(url: &Url, request: &[u8], timeout_ms: u64) -> Result<Response, String> {
    let addr = (url.host.as_str(), url.port)
        .to_socket_addrs()
        .map_err(|err| format!("asr dns {}: {err}", url.host))?
        .next()
        .ok_or_else(|| format!("asr host {} resolved to nothing", url.host))?;
    let timeout = Duration::from_millis(timeout_ms);
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("asr connect {addr}: {err}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|err| format!("asr socket: {err}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|err| format!("asr socket: {err}"))?;
    stream
        .write_all(request)
        .map_err(|err| format!("asr send: {err}"))?;
    // Read to EOF (we always send Connection: close) but also stop as
    // soon as a complete response is parsable, so keep-alive servers
    // cannot stall us until the timeout.
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if let Ok(response) = parse_response(&raw) {
            return Ok(response);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return parse_response(&raw),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(format!("asr recv: {err}")),
        }
    }
}

/// Request bytes: `Host`, `Content-Type`, `Content-Length`,
/// `Connection: close`, extra headers, then the body. Pure.
pub fn build_request_bytes(
    url: &Url,
    content_type: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Vec<u8> {
    let host = if url.port == 80 {
        url.host.clone()
    } else {
        format!("{}:{}", url.host, url.port)
    };
    let mut out = format!(
        "POST {} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {content_type}\r\n\
         Content-Length: {}\r\nConnection: close\r\n",
        url.path,
        body.len()
    );
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// Parses one complete response: status line, headers, then a
/// `Content-Length` body or chunked transfer coding. Errors on partial
/// input so the read loop can keep reading.
pub fn parse_response(bytes: &[u8]) -> Result<Response, String> {
    let header_end = find_subslice(bytes, b"\r\n\r\n").ok_or("response headers incomplete")?;
    let head = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| "response headers not UTF-8".to_string())?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("empty response")?;
    let status = status_line
        .split_ascii_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("bad status line {status_line:?}"))?;
    let mut content_length = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "content-length" {
            content_length = value.parse::<usize>().ok();
        } else if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let raw_body = &bytes[header_end + 4..];
    let body_bytes = if chunked {
        decode_chunked(raw_body)?
    } else {
        let len = content_length.ok_or("response body incomplete (no length)")?;
        if raw_body.len() < len {
            return Err("response body incomplete".to_string());
        }
        raw_body[..len].to_vec()
    };
    Ok(Response {
        status,
        body: String::from_utf8_lossy(&body_bytes).to_string(),
    })
}

/// Decodes chunked transfer coding up to the terminating 0-chunk.
fn decode_chunked(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = bytes;
    loop {
        let line_end = find_subslice(rest, b"\r\n").ok_or("chunked response incomplete")?;
        let size_text = std::str::from_utf8(&rest[..line_end])
            .map_err(|_| "bad chunk size".to_string())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| format!("bad chunk size {size_text:?}"))?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        // A hostile size near usize::MAX must not wrap `size + 2` into a
        // small slice bound (release builds do not panic on overflow).
        let end = size.checked_add(2).ok_or("chunk size overflow")?;
        if rest.len() < end {
            return Err("chunked response incomplete".to_string());
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[end..]; // skip chunk + CRLF
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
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
                host: "node02".into(),
                port: 8000,
                path: "/v1/audio/transcriptions".into()
            }
        );
        assert_eq!(
            parse_url("http://10.0.0.2/asr").unwrap(),
            Url {
                host: "10.0.0.2".into(),
                port: 80,
                path: "/asr".into()
            }
        );
        assert_eq!(
            parse_url("http://node02").unwrap().path,
            "/",
            "missing path defaults to /"
        );
        assert!(parse_url("https://node02:8000/v1").is_err());
        assert!(parse_url("node02:8000").is_err());
        assert!(parse_url("http://node02:notaport/").is_err());
        assert!(parse_url("http://:8000/").is_err());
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
}
