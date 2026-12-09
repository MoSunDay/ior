//! Minimal HTTP/1.1 client over `std::net` for `http://` endpoints, with
//! `https://` delegated to [`crate::https`] (system `curl`, keeping this
//! crate zero-dependency and `unsafe`-free). Requests are pure byte builders
//! and response parsing is a pure function, so both are unit-testable
//! without a server.

use std::fmt;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Parsed `http://` or `https://` URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// True for `https://`, false for `http://`.
    pub https: bool,
    /// Host name or IP (no scheme, no port).
    pub host: String,
    /// Port, 80 (http) or 443 (https) when absent in the URL.
    pub port: u16,
    /// Request target including the query string, `/` when absent.
    pub path: String,
}

impl Url {
    /// Canonical string form (`http(s)://host[:port]/path`), omitting default
    /// ports 80/443.
    pub fn to_url_string(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        let default_port = if self.https { 443 } else { 80 };
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == default_port {
            format!("{scheme}://{host}{}", self.path)
        } else {
            format!("{scheme}://{host}:{}{}", self.port, self.path)
        }
    }
}

/// Parses an `http://` or `https://` URL.
pub fn parse_url(url: &str) -> Result<Url, String> {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!("invalid whitespace or control char in {url:?}"));
    }
    let (https, default_port, rest) = if let Some(rest) = url.strip_prefix("http://") {
        (false, 80u16, rest)
    } else if let Some(rest) = url.strip_prefix("https://") {
        (true, 443u16, rest)
    } else {
        return Err(format!(
            "http client speaks http:// or https:// only, got {url:?}"
        ));
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let authority = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority); // drop userinfo if present
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = bracketed.split_once(']') else {
            return Err(format!("unclosed IPv6 host in {url:?}"));
        };
        let port = if tail.is_empty() {
            default_port
        } else if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| format!("bad port in {url:?}"))?
        } else {
            return Err(format!("bad authority in {url:?}"));
        };
        (ipv6, port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (
                host,
                port.parse::<u16>()
                    .map_err(|_| format!("bad port in {url:?}"))?,
            ),
            None => (authority, default_port),
        }
    };
    if host.is_empty() {
        return Err(format!("missing host in {url:?}"));
    }
    Ok(Url {
        https,
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

/// One POST request.
#[derive(Clone, PartialEq, Eq)]
pub struct Post {
    /// Target URL (`http://` or `https://`).
    pub url: Url,
    /// `Content-Type` header value.
    pub content_type: String,
    /// Extra headers, e.g. `Authorization` (added after Host/Content-*).
    pub headers: Vec<(String, String)>,
    /// Body bytes.
    pub body: Vec<u8>,
    /// Whole-exchange budget in milliseconds: connect, headers and body
    /// together (single reads wait at most 200 ms so callers can poll
    /// `should_stop` between chunks).
    pub timeout_ms: u64,
}

/// Manual `Debug`: header values (e.g. `Authorization: Bearer ...`) and
/// the body never reach the output — only header names and a body length.
impl fmt::Debug for Post {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Post")
            .field("url", &self.url)
            .field("content_type", &self.content_type)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("body_len", &self.body.len())
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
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
    post_until(req, &mut || false)
}

/// Like [`post`], polling `should_stop` before connect and between reads
/// (≤200 ms) so cancellation or recording stop interrupts a slow server
/// promptly instead of waiting for `timeout_ms`.
pub fn post_until(req: &Post, should_stop: &mut dyn FnMut() -> bool) -> Result<Response, String> {
    if req.url.https {
        return crate::https::post_until(req, should_stop);
    }
    let request = build_request_bytes(&req.url, &req.content_type, &req.headers, &req.body);
    exchange_until(&req.url, &request, req.timeout_ms, should_stop)
}

/// Streams a POST response: `on_body` receives each decoded body chunk as
/// it arrives (chunked transfer coding or `Content-Length`), and returning
/// `false` stops reading early (the connection is dropped). Returns the
/// status and the body received so far; errors carry a short `what failed`
/// prefix for the journal.
pub fn post_stream(req: &Post, on_body: &mut dyn FnMut(&[u8]) -> bool) -> Result<Response, String> {
    post_stream_until(req, on_body, &mut || false)
}

/// Longest single read wait. The deadline is re-checked between reads, so
/// a stalled server costs at most this much beyond the budget and
/// `should_stop` is honored even when no bytes arrive.
const READ_POLL: Duration = Duration::from_millis(200);

/// Absolute end of one request's budget.
fn deadline_after(timeout_ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(timeout_ms.max(1))
}

/// Budget left for one request; errors once it is spent.
fn budget_left(deadline: Instant, timeout_ms: u64) -> Result<Duration, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(timed_out(timeout_ms));
    }
    Ok(remaining)
}

/// Read timeout for the next read: the remaining budget capped at
/// [`READ_POLL`]; the deadline is re-checked between reads.
fn read_wait(deadline: Instant, timeout_ms: u64) -> Result<Duration, String> {
    Ok(budget_left(deadline, timeout_ms)?.min(READ_POLL))
}

fn timed_out(timeout_ms: u64) -> String {
    format!("http recv: timed out after {timeout_ms} ms")
}

fn is_would_block(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

/// Streams a POST response: `on_body` receives each decoded body chunk as
/// it arrives (chunked transfer coding or `Content-Length`), and returning
/// `false` stops reading early (the connection is dropped). `should_stop`
/// is polled between reads, so cancellation interrupts a stalled server
/// instead of waiting for the read timeout. The whole exchange is bounded
/// by `timeout_ms` (connect + headers + body). A body that ends before its
/// declared length, or a malformed chunked body, is an error — a truncated
/// answer must never be mistaken for a complete one. Returns the status
/// and the body received so far; errors carry a short `what failed`
/// prefix for the journal.
pub fn post_stream_until(
    req: &Post,
    on_body: &mut dyn FnMut(&[u8]) -> bool,
    should_stop: &mut dyn FnMut() -> bool,
) -> Result<Response, String> {
    if req.url.https {
        return crate::https::post_stream_until(req, on_body, should_stop);
    }
    let request = build_request_bytes(&req.url, &req.content_type, &req.headers, &req.body);
    let deadline = deadline_after(req.timeout_ms);
    let addr = (req.url.host.as_str(), req.url.port)
        .to_socket_addrs()
        .map_err(|err| format!("http dns {}: {err}", req.url.host))?
        .next()
        .ok_or_else(|| format!("http host {} resolved to nothing", req.url.host))?;
    // Connect within what is left of the budget; DNS resolution above
    // is the one step outside it.
    let timeout = budget_left(deadline, req.timeout_ms)?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("http connect {addr}: {err}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|err| format!("http socket: {err}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|err| format!("http socket: {err}"))?;
    stream
        .write_all(&request)
        .map_err(|err| format!("http send: {err}"))?;

    let mut raw: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(idx) = find_subslice(&raw, b"\r\n\r\n") {
            break idx + 4;
        }
        if should_stop() {
            return Err("http recv: stopped before headers".to_string());
        }
        let wait = read_wait(deadline, req.timeout_ms)?;
        stream
            .set_read_timeout(Some(wait))
            .map_err(|err| format!("http socket: {err}"))?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err("http recv: closed before headers".to_string()),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) if is_would_block(&err) => {
                if Instant::now() >= deadline {
                    return Err(timed_out(req.timeout_ms));
                }
                continue;
            }
            Err(err) => return Err(format!("http recv: {err}")),
        }
    };
    let head = std::str::from_utf8(&raw[..header_end - 4])
        .map_err(|_| "response headers not UTF-8".to_string())?;
    let (status, content_length, chunked) = parse_head(head)?;
    let mut decoder = BodyDecoder::new(chunked, content_length);
    let mut body = Vec::new();
    let callback_stopped = std::cell::Cell::new(false);
    let mut stopped = false;
    {
        let mut wrapped = |bytes: &[u8]| -> bool {
            let keep_going = on_body(bytes);
            if !keep_going {
                callback_stopped.set(true);
            }
            keep_going
        };
        let rest = &raw[header_end..];
        let mut read_more = true;
        if !rest.is_empty() && !decoder.feed(rest, &mut wrapped, &mut body) {
            read_more = false;
        }
        while read_more && !decoder.is_complete() && !callback_stopped.get() {
            if should_stop() {
                stopped = true;
                break;
            }
            let wait = read_wait(deadline, req.timeout_ms)?;
            stream
                .set_read_timeout(Some(wait))
                .map_err(|err| format!("http socket: {err}"))?;
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if !decoder.feed(&chunk[..n], &mut wrapped, &mut body) {
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) if is_would_block(&err) => {
                    if Instant::now() >= deadline {
                        return Err(timed_out(req.timeout_ms));
                    }
                    continue;
                }
                Err(err) => return Err(format!("http recv: {err}")),
            }
        }
    }
    if decoder.is_malformed() {
        return Err("http recv: malformed chunked body".to_string());
    }
    // A caller-requested stop is not a truncation: the partial body is
    // exactly what the caller asked for.
    if stopped || callback_stopped.get() {
        return Ok(finish_body(status, body));
    }
    if !decoder.is_complete() {
        if chunked {
            return Err(format!(
                "http recv: closed mid-chunked-body ({} bytes)",
                body.len()
            ));
        }
        if let Some(len) = content_length {
            if body.len() < len {
                return Err(format!(
                    "http recv: closed before content-length ({} of {len})",
                    body.len()
                ));
            }
        }
        // Neither chunked nor a length: EOF is the body delimiter, so the
        // body is complete by definition.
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
    /// A chunk-size line failed to parse: the body is corrupt, not
    /// merely incomplete.
    malformed: bool,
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
            malformed: false,
        }
    }

    fn is_complete(&self) -> bool {
        self.done
    }

    fn is_malformed(&self) -> bool {
        self.malformed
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
                        self.malformed = true;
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
    if url.https {
        return crate::https::get(url, headers, timeout_ms);
    }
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
    exchange_until(url, request, timeout_ms, &mut || false)
}

/// [`exchange`] with a cancellation predicate polled before connect and
/// between ≤200 ms reads.
fn exchange_until(
    url: &Url,
    request: &[u8],
    timeout_ms: u64,
    should_stop: &mut dyn FnMut() -> bool,
) -> Result<Response, String> {
    let deadline = deadline_after(timeout_ms);
    if should_stop() {
        return Err("http recv: stopped".to_string());
    }
    let addr = (url.host.as_str(), url.port)
        .to_socket_addrs()
        .map_err(|err| format!("http dns {}: {err}", url.host))?
        .next()
        .ok_or_else(|| format!("http host {} resolved to nothing", url.host))?;
    let timeout = budget_left(deadline, timeout_ms)?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("http connect {addr}: {err}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|err| format!("http socket: {err}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|err| format!("http socket: {err}"))?;
    stream
        .write_all(request)
        .map_err(|err| format!("http send: {err}"))?;
    // Read to EOF (we always send Connection: close) but also stop as
    // soon as a complete response is parsable, so keep-alive servers
    // cannot stall us until the deadline.
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if let Ok(response) = parse_response(&raw) {
            return Ok(response);
        }
        if should_stop() {
            return Err("http recv: stopped".to_string());
        }
        let wait = read_wait(deadline, timeout_ms)?;
        stream
            .set_read_timeout(Some(wait))
            .map_err(|err| format!("http socket: {err}"))?;
        match stream.read(&mut chunk) {
            Ok(0) => return parse_response(&raw),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) if is_would_block(&err) => {
                if Instant::now() >= deadline {
                    return Err(timed_out(timeout_ms));
                }
                continue;
            }
            Err(err) => return Err(format!("http recv: {err}")),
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
#[path = "http_tests.rs"]
mod http_tests;
