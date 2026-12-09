//! Blocking chat-completions client for the polish endpoint.
//!
//! One struct, no trait objects and no resident state: the addon freezes
//! the `[llm]` settings into a `ChatClient` once at startup, then every
//! polish call is a pure `complete(&self, session, timeout)`.

use crate::message::ChatSession;
use crate::request::{self, ChatRequest, TEMPERATURE};
use crate::session;
use net::auth;
use net::http::{self, Post};

/// Connection settings for one chat-completions endpoint; mirrors the
/// `[llm]` config section (the crate stays dependency-free beyond `net`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatClient {
    /// `http://` or `https://` `/v1/chat/completions` URL.
    pub endpoint: String,
    /// Model id, e.g. `Qwen/Qwen2.5-7B-Instruct`.
    pub model: String,
    /// API key from the config, used first when non-blank; a `Secret`
    /// so it never shows in `Debug` output.
    pub api_key: auth::Secret,
    /// Name of the environment variable holding the API key; consulted
    /// only when `api_key` is blank (unset or empty = no Authorization
    /// header).
    pub api_key_env: String,
    /// Final-call network timeout, milliseconds.
    pub timeout_ms: u64,
    /// Generation cap for every request.
    pub max_tokens: u32,
    /// Serialize `chat_template_kwargs.enable_thinking = false` (Qwen3
    /// thinking models on vLLM/Ollama); off by default.
    pub disable_thinking: bool,
}

impl ChatClient {
    /// Assembles a client from the config fields.
    pub fn new(
        endpoint: impl Into<String>,
        model: impl Into<String>,
        api_key_env: impl Into<String>,
        timeout_ms: u64,
        max_tokens: u32,
    ) -> Self {
        ChatClient {
            endpoint: endpoint.into(),
            model: model.into(),
            api_key: auth::Secret::default(),
            api_key_env: api_key_env.into(),
            timeout_ms,
            max_tokens,
            disable_thinking: false,
        }
    }

    /// Disables the model's thinking phase on the wire.
    pub fn with_thinking_disabled(mut self) -> Self {
        self.disable_thinking = true;
        self
    }

    /// Sets the configured API key (wins over `api_key_env`).
    pub fn with_api_key(mut self, api_key: impl Into<auth::Secret>) -> Self {
        self.api_key = api_key.into();
        self
    }

    /// One chat round: `[system, user(transcript)]` -> the model's
    /// `content`. Errors are journal-ready one-liners with an `llm`
    /// prefix; callers decide whether to fall back to the raw transcript.
    pub fn complete(&self, session: &ChatSession, timeout_ms: u64) -> Result<String, String> {
        let url = http::parse_url(&self.endpoint)?;
        let mut request = ChatRequest::new(
            self.model.clone(),
            session::messages(session),
            TEMPERATURE,
            self.max_tokens,
        );
        request.disable_thinking = self.disable_thinking;
        let response = http::post(&Post {
            url,
            content_type: "application/json".to_string(),
            headers: auth::bearer_headers_for(&self.api_key, &self.api_key_env),
            body: request.body_json().into_bytes(),
            timeout_ms,
        })?;
        if response.status != 200 {
            return Err(format!(
                "llm http {}: {}",
                response.status,
                response.body.trim()
            ));
        }
        request::parse_content(&response.body)
            .ok_or_else(|| "llm response had no content".to_string())
    }

    /// One streaming chat round: the same wire contract as
    /// [`Self::complete`] with `"stream":true`, but every
    /// `choices[0].delta.content` chunk is passed to `on_delta` as soon as
    /// it arrives. `should_stop` is checked between reads (a stalled
    /// server cannot outlive the timeout, and a cancel interrupts it);
    /// true drops the connection and returns the partial text. A stream
    /// that ends without the `[DONE]` sentinel is an error, so a truncated
    /// answer is never mistaken for a complete one. Errors use the same
    /// `llm` prefix as [`Self::complete`].
    pub fn complete_stream<F, S>(
        &self,
        session: &ChatSession,
        timeout_ms: u64,
        mut on_delta: F,
        should_stop: S,
    ) -> Result<String, String>
    where
        F: FnMut(&str),
        S: Fn() -> bool,
    {
        let url = http::parse_url(&self.endpoint)?;
        let mut request = ChatRequest::new(
            self.model.clone(),
            session::messages(session),
            TEMPERATURE,
            self.max_tokens,
        );
        request.disable_thinking = self.disable_thinking;
        request.stream = true;
        let mut text = String::new();
        let mut line: Vec<u8> = Vec::new();
        let mut done = false;
        {
            let mut on_body = |chunk: &[u8]| -> bool {
                line.extend_from_slice(chunk);
                while let Some(pos) = line.iter().position(|&byte| byte == b'\n') {
                    let raw: Vec<u8> = line.drain(..=pos).collect();
                    let Ok(event) = std::str::from_utf8(&raw) else {
                        continue;
                    };
                    if request::is_done(event) {
                        done = true;
                        break;
                    } else if let Some(delta) = request::parse_delta(event) {
                        text.push_str(&delta);
                        on_delta(&delta);
                    }
                }
                !done && !should_stop()
            };
            let response = http::post_stream_until(
                &Post {
                    url,
                    content_type: "application/json".to_string(),
                    headers: auth::bearer_headers_for(&self.api_key, &self.api_key_env),
                    body: request.body_json().into_bytes(),
                    timeout_ms,
                },
                &mut on_body,
                &mut || should_stop(),
            )?;
            if response.status != 200 {
                return Err(format!(
                    "llm http {}: {}",
                    response.status,
                    response.body.trim()
                ));
            }
        }
        // A server that closes without the final newline still delivered
        // one last complete event.
        if !line.is_empty() {
            if let Ok(event) = std::str::from_utf8(&line) {
                if request::is_done(event) {
                    done = true;
                } else if let Some(delta) = request::parse_delta(event) {
                    text.push_str(&delta);
                    on_delta(&delta);
                }
            }
        }
        // A caller-requested stop returns the partial text by contract;
        // anything else that ends before [DONE] is a truncated stream.
        if !should_stop() && !done {
            return Err("llm stream ended before [DONE]".to_string());
        }
        if text.trim().is_empty() {
            return Err("llm response had no content".to_string());
        }
        Ok(text)
    }

    /// Live refresh budget: never more than the final timeout, at least
    /// three live intervals (and never under 2s), so a slow model cannot
    /// stall the recording loop.
    pub fn live_timeout_ms(&self, live_interval_ms: u32) -> u64 {
        let floor = u64::from(live_interval_ms.saturating_mul(3)).max(2_000);
        self.timeout_ms.min(floor)
    }
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
