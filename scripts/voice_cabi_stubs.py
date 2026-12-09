"""Hermetic HTTP stubs for the voice drivers (host-direct C ABI + GUI).

The drivers need deterministic answers from the two services the voice
pipeline talks to: a transcription endpoint (`/v1/audio/transcriptions`)
and a chat-completions endpoint (`/v1/chat/completions`). Both stubs run
on an ephemeral localhost port, record the request (so the driver can
assert on the wire format: body, Authorization header), and answer with
a fixed payload.

Recorded requests:
  ASR  `stub["requests"]` entries are (path, headers, body); the body is
       the raw multipart upload (its length = audio sent).
  LLM  `stub["requests"]` entries are the parsed JSON bodies (read the
       messages with `system_prompt` / `user_content`); the request
       headers are kept in the parallel list `stub["headers"]` (same
       index). Header names keep the client's spelling: look them up
       through `authorization()` / `header_value()` (case-insensitive).

Test-only: no retries, no auth (the stub accepts whatever Authorization
header the engine sends, so the driver can assert on it); HTTP/1.1 with
Content-Length and `Connection: close`, served by plain sockets and
daemon threads (the engine's own client is a one-shot
`Connection: close` caller, so keep-alive is not needed). Plain
functions and closures only.
"""
import json
import socket
import threading
import time
from http import HTTPStatus

_MAX_HEAD = 64 * 1024
_MODELS = {"object": "list", "data": [{"id": "stub-asr", "object": "model"}]}


def _read_head(conn):
    """Reads until the end of the request head; (head_bytes, rest) or
    None when the peer closes (or sends an oversized head)."""
    head = b""
    while b"\r\n\r\n" not in head:
        data = conn.recv(4096)
        if not data or len(head) > _MAX_HEAD:
            return None
        head += data
    return head.partition(b"\r\n\r\n")


def _read_request(conn):
    """Reads one request: (method, path, headers, body), or None on a
    truncated/oversized head. Header names keep the client's spelling;
    lookups must be case-insensitive."""
    head = _read_head(conn)
    if head is None:
        return None
    lines = head[0].decode("latin-1").split("\r\n")
    parts = lines[0].split(" ")
    if len(parts) < 3:
        return None
    headers = {}
    for line in lines[1:]:
        name, _, value = line.partition(":")
        headers[name.strip()] = value.strip()
    lower = {name.lower(): value for name, value in headers.items()}
    length = int(lower.get("content-length", "0") or 0)
    body = head[2]
    while len(body) < length:
        data = conn.recv(min(65536, length - len(body)))
        if not data:
            break
        body += data
    return parts[0], parts[1], headers, body[:length]


def _write(conn, status, text, content_type="application/json"):
    """Sends one response body and closes the connection."""
    data = text.encode("utf-8")
    try:
        phrase = HTTPStatus(status).phrase
    except ValueError:
        phrase = ""
    head = (f"HTTP/1.1 {status} {phrase}\r\n"
            f"Content-Type: {content_type}\r\n"
            f"Content-Length: {len(data)}\r\n"
            "Connection: close\r\n\r\n")
    try:
        conn.sendall(head.encode("ascii") + data)
    except (BrokenPipeError, ConnectionResetError):
        pass  # the client timed out before the stub answered


def _write_stream(conn, chunks, chunk_delay):
    """Sends a 200 chunked `text/event-stream` response incrementally."""
    head = ("HTTP/1.1 200 OK\r\n"
            "Content-Type: text/event-stream\r\n"
            "Transfer-Encoding: chunked\r\n"
            "Connection: close\r\n\r\n")
    try:
        conn.sendall(head.encode("ascii"))
        for idx, chunk in enumerate(chunks):
            if idx > 0 and chunk_delay:
                time.sleep(chunk_delay)
            data = chunk.encode("utf-8")
            conn.sendall(f"{len(data):x}\r\n".encode("ascii") + data + b"\r\n")
        conn.sendall(b"0\r\n\r\n")
    except (BrokenPipeError, ConnectionResetError, OSError):
        pass


def _serve(respond):
    """Listens on an ephemeral 127.0.0.1 port; every request runs
    `respond(method, path, headers, body)` on its own daemon thread.
    Returns (base_url, close). A 4-tuple `(200, chunks, 'stream', delay)`
    streams chunked SSE incrementally."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.bind(("127.0.0.1", 0))
    sock.listen(16)
    sock.settimeout(0.5)  # accept loop polls the `closed` flag
    closed = threading.Event()
    base = f"http://127.0.0.1:{sock.getsockname()[1]}"

    def serve(conn):
        # Accepted sockets are blocking again (CPython resets the timeout).
        with conn:
            try:
                request = _read_request(conn)
                if request is not None:
                    reply = respond(*request)
                    if len(reply) == 4 and reply[2] == "stream":
                        _write_stream(conn, reply[1], reply[3])
                    else:
                        _write(conn, *reply)
            except OSError:
                pass  # the client went away mid-request

    def accept():
        while not closed.is_set():
            try:
                conn, _addr = sock.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            threading.Thread(target=serve, args=(conn,), daemon=True).start()

    threading.Thread(target=accept, daemon=True).start()

    def close():
        closed.set()
        sock.close()

    return base, close


def start_asr_stub(transcript, delay=0.0):
    """Fixed-transcript ASR endpoint; records every POST as
    (path, headers, body) -- read the Authorization header of the last
    request with `authorization(asr["requests"][-1][1])`. `delay` seconds
    pass before the answer (the timeout checks). Any GET answers the
    `/v1/models` listing with a stable id so top-level `asr.model = "auto"`
    resolves without the real service."""
    requests = []

    def respond(method, path, headers, body):
        if method != "POST":
            return 200, json.dumps(_MODELS)
        requests.append((path, headers, body))
        if delay:
            time.sleep(delay)
        return 200, json.dumps({"text": transcript}, ensure_ascii=False)

    base, close = _serve(respond)
    return {"endpoint": base + "/v1/audio/transcriptions",
            "requests": requests, "close": close}


def _sse_chunks(answer):
    """`answer` as SSE chunks: opening role, two `delta.content` chunks,
    closing finish_reason and `[DONE]`."""
    half = len(answer) // 2
    parts = [answer[:half], answer[half:]]
    events = [{"choices": [{"index": 0, "delta": {"role": "assistant", "content": ""},
                            "finish_reason": None}]}]
    events += [{"choices": [{"index": 0, "delta": {"content": part}, "finish_reason": None}]}
               for part in parts]
    events.append({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})
    return [f"data: {json.dumps(event, ensure_ascii=False)}\n\n" for event in events] + [
        "data: [DONE]\n\n"
    ]


def _sse(answer):
    return "".join(_sse_chunks(answer))


def start_llm_stub(answer, status=200, chunk_delay=0.0):
    """Fixed-answer chat endpoint; records parsed request bodies (a body
    that is not JSON is recorded as {"_raw": ...}) in `requests` and the
    request headers in the parallel list `headers`. Like a real
    OpenAI-compatible server it honours `"stream": true` with an SSE
    body (`text/event-stream`, streamed incrementally when `chunk_delay`
    > 0) and answers anything else with one JSON completion. A `status`
    other than 200 answers with that code and an error body."""
    requests = []
    headers_seen = []

    def respond(_method, _path, headers, body):
        headers_seen.append(headers)
        try:
            request = json.loads(body.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            request = {"_raw": body.decode("utf-8", "replace")}
        requests.append(request)
        if status != 200:
            return status, json.dumps({"error": {"message": f"stub status {status}"}})
        if request.get("stream") is True:
            if chunk_delay > 0:
                return 200, _sse_chunks(answer), "stream", chunk_delay
            return 200, _sse(answer), "text/event-stream"
        return 200, json.dumps({"choices": [{"index": 0,
                                             "message": {"role": "assistant", "content": answer},
                                             "finish_reason": "stop"}]},
                               ensure_ascii=False)

    base, close = _serve(respond)
    return {"endpoint": base + "/v1/chat/completions",
            "requests": requests, "headers": headers_seen, "close": close}


def header_value(headers, name):
    """Case-insensitive lookup in a recorded header dict ("" when absent)."""
    wanted = name.lower()
    for key, value in (headers or {}).items():
        if key.lower() == wanted:
            return value
    return ""


def authorization(headers):
    """`Authorization` value of a recorded request ("" = no auth header).

    The drivers report only whether it is set, never the value: a bearer
    token must not leak into a test report."""
    return header_value(headers, "authorization")


def system_prompt(requests, index=-1):
    """System message of a recorded chat request ("" when absent)."""
    if not requests:
        return ""
    for message in requests[index].get("messages", []):
        if message.get("role") == "system":
            return message.get("content", "")
    return ""


def user_content(requests, index=-1):
    """Content of the last user message of a recorded chat request ("" when
    absent) -- what the engine asked the model to polish."""
    content = ""
    if not requests:
        return content
    for message in requests[index].get("messages", []):
        if message.get("role") == "user":
            content = message.get("content", "")
    return content
