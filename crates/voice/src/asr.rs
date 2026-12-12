//! Transcription client for the node02 service (Qwen-first) speaking the
//! OpenAI-compatible `/v1/audio/transcriptions` API. With
//! `response_format=text` the response body IS the transcript, so no
//! JSON parsing is needed on the happy path.

use net::http::{self, Post, Url};
use net::{auth, json};

pub use crate::asr_hotwords::{
    apply_request_options, format_hotwords, model_supports_hotwords_field, resolve_effective_mode,
    AsrRequestOptions, HotwordsMode, DEFAULT_HOTWORDS_MAX_COUNT,
};

/// Connection settings for one transcription endpoint; mirrors
/// `ior_config::Asr` (the voice crate stays dependency-free, so the
/// addon copies the fields across).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsrSettings {
    /// `http://` or `https://` `/v1/audio/transcriptions` URL.
    pub endpoint: String,
    /// Model id, e.g. `Qwen/Qwen3-ASR-1.7B`.
    pub model: String,
    /// API key from the config (used first when non-blank). A `Secret`
    /// so it never appears in `Debug` output.
    pub api_key: auth::Secret,
    /// Name of the environment variable holding the API key; consulted
    /// only when `api_key` is blank. Unset or empty variable = no
    /// Authorization header, for keyless LAN vLLM.
    pub api_key_env: String,
    /// Language hint, e.g. `zh`.
    pub language: String,
    /// Network timeout per request, milliseconds.
    pub timeout_ms: u64,
    /// Engine-aware remote hotword strategy (`auto` by default).
    pub hotwords_mode: HotwordsMode,
    /// Max number of hotwords sent per remote ASR request.
    pub hotwords_max_count: usize,
}

/// POSTs `wav` and returns the transcript (trimmed). Errors are
/// journal-ready one-liners with an `asr`/`asr http <status>` prefix.
pub fn transcribe(settings: &AsrSettings, wav: &[u8]) -> Result<String, String> {
    transcribe_with_prompt(settings, wav, "")
}

/// The detail of an error envelope sent under a 200 status: OpenAI's
/// `{"error": "..."}` / `{"error": {"message": "..."}}` or vLLM's
/// `{"object": "error", "message": "..."}`. `None` for anything else.
///
/// A heuristic by design: a dictated transcript that itself is such an
/// error object is reported as a failure instead of being committed — a
/// gateway error string reaching the screen is the worse outcome.
/// `net::http` does not expose `Content-Type` yet.
fn error_envelope(body: &str) -> Option<String> {
    let is_error = json::has_key(body, "error")
        || json::extract_string_field(body, "object").as_deref() == Some("error");
    if !is_error {
        return None;
    }
    Some(
        json::extract_string_field(body, "error")
            .or_else(|| json::extract_string_field(body, "message"))
            .unwrap_or_else(|| body.to_string()),
    )
}

/// Like [`transcribe`], with an optional recent-transcript `prompt`.
/// vLLM >= 0.24 consumes it for decoder context; older compatible
/// servers accept the field and ignore it. Empty prompts are omitted.
pub fn transcribe_with_prompt(
    settings: &AsrSettings,
    wav: &[u8],
    prompt: &str,
) -> Result<String, String> {
    transcribe_with_prompt_and_cancel(settings, wav, prompt, &|| false)
}

/// Like [`transcribe_with_prompt`], polling `should_stop` before connect
/// and between ≤200 ms socket reads so cancellation or recording stop
/// interrupts a slow ASR server promptly.
pub fn transcribe_with_prompt_and_cancel(
    settings: &AsrSettings,
    wav: &[u8],
    prompt: &str,
    should_stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    transcribe_with_options_and_cancel(
        settings,
        wav,
        &AsrRequestOptions {
            prompt,
            hotwords: &[],
        },
        should_stop,
    )
}

/// Like [`transcribe_with_prompt_and_cancel`], attaching optional engine-aware
/// hotwords from [`AsrRequestOptions`] according to `settings.hotwords_mode`.
pub fn transcribe_with_options_and_cancel(
    settings: &AsrSettings,
    wav: &[u8],
    options: &AsrRequestOptions<'_>,
    should_stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    let url: Url = http::parse_url(&settings.endpoint)?;
    let boundary = make_boundary();
    let mut fields = vec![
        ("model".to_string(), settings.model.clone()),
        ("response_format".to_string(), "text".to_string()),
    ];
    // `language = "auto"` is not an ISO code; vLLM answers 400. Omitting
    // the field lets the server detect the language itself.
    let language = settings.language.trim();
    if !language.is_empty() && !language.eq_ignore_ascii_case("auto") {
        fields.push(("language".to_string(), language.to_string()));
    }
    apply_request_options(&mut fields, settings, options);
    let body = multipart_body(&boundary, &fields, "file", "audio.wav", "audio/wav", wav);
    let mut stop = || should_stop();
    let response = http::post_until(
        &Post {
            url,
            content_type: format!("multipart/form-data; boundary={boundary}"),
            headers: auth::bearer_headers_for(&settings.api_key, &settings.api_key_env),
            body,
            timeout_ms: settings.timeout_ms,
        },
        &mut stop,
    )?;
    if response.status != 200 {
        return Err(format!(
            "asr http {}: {}",
            response.status,
            response.body.trim()
        ));
    }
    // `response_format=text` asks for a bare transcript, but some
    // OpenAI-compatible servers (vLLM 0.11+) always answer with a JSON
    // envelope; fall back to pulling `text` out of it.
    let body = response.body.trim();
    let text = if body.starts_with('{') {
        // Only a real envelope with a "text" field is JSON; a transcript
        // that merely starts with `{` must survive as plain text. An
        // `error` envelope some gateways answer with under 200 is a
        // failure: returned as text it would win the chain ("first
        // non-empty transcript") and be committed.
        if let Some(envelope) = error_envelope(body) {
            return Err(format!("asr http 200 error envelope: {envelope}"));
        }
        json::extract_string_field(body, "text")
            .map(|text| text.trim().to_string())
            .unwrap_or_else(|| body.to_string())
    } else {
        body.to_string()
    };
    if text.is_empty() {
        return Err("asr returned an empty transcript".to_string());
    }
    Ok(text)
}

/// Sentinel model id meaning "ask the service": `resolve_auto_model`
/// replaces it with the first audio model of `/v1/models` (the
/// `LlmAsr::default`). Concrete ids are sent verbatim.
pub const MODEL_AUTO: &str = "auto";

/// Concrete model used when the `/v1/models` probe fails, so a
/// misconfigured endpoint still yields an actionable HTTP error instead
/// of a guaranteed-404 on `"auto"`.
pub const MODEL_FALLBACK: &str = "Qwen/Qwen3-ASR-1.7B";

/// Upper bound for the `/v1/models` probe: startup must never stall on
/// an unreachable service (the caller falls back to [`MODEL_FALLBACK`]).
const MODEL_PROBE_TIMEOUT_MS: u64 = 1_500;

/// The `/v1/models` URL of the service behind a transcriptions
/// `endpoint` (scheme/host/port kept; any prefix before `/v1/` is kept,
/// otherwise the path becomes `/v1/models`).
pub fn models_url(endpoint: &str) -> Result<Url, String> {
    let url = http::parse_url(endpoint)?;
    let path = match url.path.find("/v1/") {
        Some(idx) => format!("{}/v1/models", &url.path[..idx]),
        None => "/v1/models".to_string(),
    };
    Ok(Url {
        https: url.https,
        host: url.host,
        port: url.port,
        path,
    })
}

/// Resolves the [`MODEL_AUTO`] sentinel: GET `/v1/models`, pick the
/// first audio-looking id (`whisper`/`asr`/`sensevoice`/`paraformer`
/// substring, case-insensitive; vLLM serves chat and audio models from
/// one port, and permission entries carry non-audio `"id"`s too), else
/// the first id. Errors are journal-ready one-liners.
pub fn resolve_auto_model(remote: &AsrSettings) -> Result<String, String> {
    let url = models_url(&remote.endpoint)?;
    let timeout = MODEL_PROBE_TIMEOUT_MS.min(remote.timeout_ms.max(1));
    let response = http::get(
        &url,
        &auth::bearer_headers_for(&remote.api_key, &remote.api_key_env),
        timeout,
    )?;
    if response.status != 200 {
        return Err(format!(
            "asr models http {}: {}",
            response.status,
            response.body.trim()
        ));
    }
    let ids = json::extract_string_fields(&response.body, "id");
    pick_audio_model(&ids).ok_or_else(|| "asr models response had no model ids".to_string())
}

/// First audio-keyword id, else the first id, else `None` (empty list).
fn pick_audio_model(ids: &[String]) -> Option<String> {
    ids.iter()
        .find(|id| is_audio_model(id))
        .cloned()
        .or_else(|| ids.first().cloned())
}

fn is_audio_model(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    ["whisper", "asr", "sensevoice", "paraformer"]
        .iter()
        .any(|keyword| id.contains(keyword))
}

/// Boundary from time + a process-unique counter (no external crates).
pub fn make_boundary() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ior-voice-{nanos:x}-{seq:x}")
}

/// Builds a `multipart/form-data` body: text `fields` first, then one
/// file part. Pure, so byte-exact tests cover the wire format.
pub fn multipart_body(
    boundary: &str,
    fields: &[(String, String)],
    file_field: &str,
    filename: &str,
    content_type: &str,
    data: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .as_bytes(),
        );
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; \
             filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(data);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TcpListener stub serving canned responses, one per connection.
    fn models_stub(responses: Vec<&'static str>) -> std::net::SocketAddr {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut sock, _)) = listener.accept() else {
                    return;
                };
                let mut got = vec![0u8; 1024];
                let _ = sock.read(&mut got); // drain the request
                let _ = sock.write_all(response.as_bytes());
            }
        });
        addr
    }

    #[test]
    fn models_url_keeps_the_service_and_swaps_the_path() {
        let url = models_url("http://node02:8000/v1/audio/transcriptions").unwrap();
        assert!(!url.https);
        assert_eq!(url.host, "node02");
        assert_eq!(url.port, 8000);
        assert_eq!(url.path, "/v1/models");

        let https =
            models_url("https://dashscope.aliyuncs.com/compatible-mode/v1/audio/transcriptions")
                .unwrap();
        assert!(https.https);
        assert_eq!(https.host, "dashscope.aliyuncs.com");
        assert_eq!(https.port, 443);
        assert_eq!(https.path, "/compatible-mode/v1/models");

        assert!(models_url("ftp://node02/x").is_err());
    }

    #[test]
    fn auto_resolution_prefers_the_audio_model() {
        let body = concat!(
            "{\"object\":\"list\",\"data\":[",
            "{\"id\":\"qwen/Qwen2.5-7B-Instruct\"},",
            "{\"id\":\"openai-mirror/whisper-small\",\"object\":\"model\",",
            "\"permission\":[{\"id\":\"modelperm-x\"}]}]}"
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let addr = models_stub(vec![Box::leak(response.into_boxed_str())]);
        let mut remote = settings(&format!("http://{addr}/v1/audio/transcriptions"));
        remote.timeout_ms = 2_000;
        assert_eq!(
            resolve_auto_model(&remote).unwrap(),
            "openai-mirror/whisper-small"
        );
    }

    #[test]
    fn auto_resolution_without_audio_keywords_takes_the_first_id() {
        let body = r#"{"data":[{"id":"some/model"},{"id":"other/model"}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let addr = models_stub(vec![Box::leak(response.into_boxed_str())]);
        let mut remote = settings(&format!("http://{addr}/v1/audio/transcriptions"));
        remote.timeout_ms = 2_000;
        assert_eq!(resolve_auto_model(&remote).unwrap(), "some/model");
    }

    #[test]
    fn auto_resolution_fails_on_non_200() {
        let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        let addr = models_stub(vec![response]);
        let mut remote = settings(&format!("http://{addr}/v1/audio/transcriptions"));
        remote.timeout_ms = 2_000;
        let err = resolve_auto_model(&remote).unwrap_err();
        assert!(err.starts_with("asr models http 404"), "{err}");
    }

    #[test]
    fn auto_resolution_times_out_when_the_service_stalls() {
        // Accepts the connection but never answers: the bounded probe
        // must give up, not hang the startup.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let held = listener.accept().expect("accept");
            std::thread::sleep(std::time::Duration::from_millis(1_500));
            drop(held);
        });
        let mut remote = settings(&format!("http://{addr}/v1/audio/transcriptions"));
        remote.timeout_ms = 300; // below MODEL_PROBE_TIMEOUT_MS on purpose
        let start = std::time::Instant::now();
        assert!(resolve_auto_model(&remote).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    fn settings(endpoint: &str) -> AsrSettings {
        AsrSettings {
            endpoint: endpoint.to_string(),
            model: "Qwen/Qwen3-ASR-1.7B".to_string(),
            api_key: auth::Secret::default(),
            api_key_env: "IOR_ASR_TEST_KEY".to_string(),
            language: "zh".to_string(),
            timeout_ms: 500,
            hotwords_mode: HotwordsMode::Auto,
            hotwords_max_count: DEFAULT_HOTWORDS_MAX_COUNT,
        }
    }

    #[test]
    fn multipart_body_matches_the_wire_format() {
        let body = multipart_body(
            "BND",
            &[("model".to_string(), "m".to_string())],
            "file",
            "audio.wav",
            "audio/wav",
            b"RIFF",
        );
        let text = String::from_utf8_lossy(&body);
        assert_eq!(
            text,
            "--BND\r\n\
             Content-Disposition: form-data; name=\"model\"\r\n\r\nm\r\n\
             --BND\r\n\
             Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n\
             Content-Type: audio/wav\r\n\r\n\
             RIFF\r\n\
             --BND--\r\n"
        );
    }

    #[test]
    fn transcribe_extracts_text_from_a_json_envelope() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut got = vec![0u8; 65536];
            let _ = sock.read(&mut got);
            // vLLM 0.11+ replies with a JSON envelope even for
            // response_format=text; the transcript lives in "text".
            let body = "{\"text\":\"你好，语音测试。\",\"usage\":{\"seconds\":5}}";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(response.as_bytes()).expect("write");
        });
        let result = transcribe(
            &settings(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")),
            b"RIFF-stub",
        );
        server.join().expect("server thread");
        assert_eq!(result.expect("transcript"), "你好，语音测试。");
    }

    #[test]
    fn transcribe_reads_a_text_response_from_a_local_stub_server() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            // The whole request is one write on loopback; one read gets it.
            let mut got = vec![0u8; 65536];
            let n = sock.read(&mut got).expect("read");
            let text = String::from_utf8_lossy(&got[..n]).to_string();
            assert!(
                text.starts_with("POST /v1/audio/transcriptions HTTP/1.1"),
                "request line: {}",
                text.lines().next().unwrap_or("")
            );
            assert!(text.contains("multipart/form-data; boundary="));
            assert!(text.contains("name=\"model\""), "model field");
            assert!(text.contains("name=\"prompt\""), "prompt field");
            assert!(text.contains("上一句上下文"), "prompt value");
            assert!(text.contains("RIFF-stub"), "audio payload");
            let transcript = "你好，普通话测试。";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                transcript.len(),
                transcript
            );
            sock.write_all(response.as_bytes()).expect("write");
        });
        let result = transcribe_with_prompt(
            &settings(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")),
            b"RIFF-stub",
            "上一句上下文",
        );
        assert_eq!(result.unwrap(), "你好，普通话测试。");
        server.join().expect("server thread");
    }

    #[test]
    fn transcribe_sends_the_configured_key_over_the_environment() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut got = vec![0u8; 65536];
            let n = sock.read(&mut got).expect("read");
            let text = String::from_utf8_lossy(&got[..n]).to_string();
            assert!(text.contains("Authorization: Bearer from-config"), "{text}");
            let response = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
            sock.write_all(response.as_bytes()).expect("write");
        });
        let mut remote = settings(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions"));
        remote.api_key = auth::Secret::new(" from-config ");
        std::env::set_var("IOR_ASR_TEST_KEY", "from-env");
        assert_eq!(transcribe(&remote, b"RIFF").unwrap(), "ok");
        std::env::remove_var("IOR_ASR_TEST_KEY");
        server.join().expect("server thread");
    }

    #[test]
    fn transcribe_omits_the_auto_language_hint() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut got = vec![0u8; 65_536];
            let n = sock.read(&mut got).expect("read");
            let text = String::from_utf8_lossy(&got[..n]).to_string();
            assert!(
                !text.contains("name=\"language\""),
                "auto must not be forwarded: {text}"
            );
            let response = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
            sock.write_all(response.as_bytes()).expect("write");
        });
        let mut remote = settings(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions"));
        remote.language = "auto".to_string();
        assert_eq!(transcribe(&remote, b"RIFF").unwrap(), "ok");
        server.join().expect("server thread");
    }

    #[test]
    fn an_error_envelope_under_200_is_a_failure() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for body in [
                r#"{"error":{"message":"audio too short","type":"invalid_request_error"}}"#,
                r#"{"object":"error","message":"audio could not be decoded","code":400}"#,
            ] {
                let Ok((mut sock, _)) = listener.accept() else {
                    return;
                };
                let mut got = vec![0u8; 65_536];
                let _ = sock.read(&mut got);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(response.as_bytes()).expect("write");
            }
        });
        for detail in ["audio too short", "audio could not be decoded"] {
            let err = transcribe(
                &settings(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")),
                b"RIFF",
            )
            .unwrap_err();
            assert!(err.contains("error envelope"), "{err}");
            assert!(err.contains(detail), "{err}");
        }
        server.join().expect("server thread");
    }

    #[test]
    fn a_transcript_starting_with_a_brace_is_plain_text() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut got = vec![0u8; 65_536];
            let _ = sock.read(&mut got);
            let body = "{代码}开始";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(response.as_bytes()).expect("write");
        });
        let result = transcribe(
            &settings(&format!("http://127.0.0.1:{port}/v1/audio/transcriptions")),
            b"RIFF",
        );
        assert_eq!(result.unwrap(), "{代码}开始");
        server.join().expect("server thread");
    }

    #[test]
    fn transcribe_maps_endpoint_and_http_errors() {
        let err = transcribe(
            &settings("http://127.0.0.1:1/v1/audio/transcriptions"),
            b"RIFF",
        )
        .unwrap_err();
        assert!(err.contains("connect"), "{err}");

        let err =
            transcribe(&settings("ftp://node02/v1/audio/transcriptions"), b"RIFF").unwrap_err();
        assert!(err.contains("http:// or https:// only"), "{err}");
    }

    #[test]
    fn transcribe_with_options_sends_hotwords_for_fun_asr_and_protects_qwen() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut captured = Vec::new();
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().expect("accept");
                let mut buf = vec![0u8; 65_536];
                let n = sock.read(&mut buf).expect("read");
                captured.push(String::from_utf8_lossy(&buf[..n]).to_string());
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                sock.write_all(resp.as_bytes()).expect("write");
            }
            captured
        });
        let hotwords = vec!["仙盟问道".to_string(), "Opencoder".to_string()];
        let opts = AsrRequestOptions {
            prompt: "",
            hotwords: &hotwords,
        };
        let ep = format!("http://127.0.0.1:{port}/v1/audio/transcriptions");

        // 1. Fun-ASR under Auto sends `hotwords` multipart field.
        let mut fun = settings(&ep);
        fun.model = "Fun-ASR-Nano-2512-vllm".to_string();
        assert_eq!(
            transcribe_with_options_and_cancel(&fun, b"RIFF", &opts, &|| false).unwrap(),
            "ok"
        );

        // 2. Qwen3-ASR under Auto sends neither `hotwords` nor `prompt`.
        let qwen = settings(&ep);
        assert_eq!(
            transcribe_with_options_and_cancel(&qwen, b"RIFF", &opts, &|| false).unwrap(),
            "ok"
        );

        let reqs = server.join().expect("server");
        assert!(
            reqs[0].contains("name=\"hotwords\"\r\n\r\n仙盟问道 Opencoder\r\n"),
            "{}",
            reqs[0]
        );
        assert!(!reqs[0].contains("name=\"prompt\""), "{}", reqs[0]);
        assert!(!reqs[1].contains("name=\"hotwords\""), "{}", reqs[1]);
        assert!(!reqs[1].contains("name=\"prompt\""), "{}", reqs[1]);
    }
}
