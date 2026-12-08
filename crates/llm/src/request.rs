//! Chat-completions request body serialization and response decoding.

use crate::message::ChatMessage;
use net::json;

/// Temperature for polish: low enough for stable, repeatable
/// rewrites, non-zero so the model does not loop on odd transcripts.
pub const TEMPERATURE: f64 = 0.2;

/// One `/v1/chat/completions` request.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatRequest {
    /// Model id, e.g. `Qwen/Qwen2.5-7B-Instruct`.
    pub model: String,
    /// Chat turns, in order.
    pub messages: Vec<ChatMessage>,
    /// Sampling temperature.
    pub temperature: f64,
    /// Generation cap.
    pub max_tokens: u32,
    /// Ask a thinking-model server to skip its reasoning phase
    /// (`chat_template_kwargs.enable_thinking = false`). Off by default:
    /// only Qwen3-style templates understand the field.
    pub disable_thinking: bool,
    /// Request server-sent events (`"stream":true`) and consume the
    /// `choices[0].delta.content` chunks. Off by default.
    pub stream: bool,
}

impl ChatRequest {
    /// Assembles a request; callers normally go through
    /// [`crate::client::ChatClient`] instead.
    pub fn new(
        model: impl Into<String>,
        messages: Vec<ChatMessage>,
        temperature: f64,
        max_tokens: u32,
    ) -> Self {
        ChatRequest {
            model: model.into(),
            messages,
            temperature,
            max_tokens,
            disable_thinking: false,
            stream: false,
        }
    }

    /// The exact JSON body: `{"model":...,"messages":[...],"temperature":...,
    /// "max_tokens":...}`. Strings are escaped by the shared codec, so a
    /// transcript full of quotes and newlines stays one valid document.
    pub fn body_json(&self) -> String {
        let mut out = String::from("{\"model\":\"");
        out.push_str(&json::escape_string(&self.model));
        out.push_str("\",\"messages\":[");
        for (idx, message) in self.messages.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"role\":\"");
            out.push_str(message.role.as_str());
            out.push_str("\",\"content\":\"");
            out.push_str(&json::escape_string(&message.content));
            out.push_str("\"}");
        }
        out.push_str("],\"temperature\":");
        out.push_str(&format!("{}", self.temperature));
        out.push_str(",\"max_tokens\":");
        out.push_str(&self.max_tokens.to_string());
        if self.stream {
            out.push_str(",\"stream\":true");
        }
        if self.disable_thinking {
            out.push_str(",\"chat_template_kwargs\":{\"enable_thinking\":false}");
        }
        out.push('}');
        out
    }
}

/// True for the server-sent-event `[DONE]` sentinel line. A stream that
/// ends without it was cut short (server crash, proxy timeout) and its
/// text must not be treated as a complete answer.
pub fn is_done(line: &str) -> bool {
    line.trim()
        .strip_prefix("data:")
        .is_some_and(|payload| payload.trim() == "[DONE]")
}

/// Extracts `choices[0].delta.content` from one server-sent-event
/// `data:` line. `None` for the `[DONE]` sentinel, non-content events and
/// empty deltas; `reasoning_content` never matches.
pub fn parse_delta(line: &str) -> Option<String> {
    let payload = line.trim().strip_prefix("data:")?.trim();
    if payload == "[DONE]" {
        return None;
    }
    let scope = after_key(payload, "delta").map_or(payload, |idx| &payload[idx..]);
    let scope = balanced_object(scope).unwrap_or(scope);
    json::extract_string_field(scope, "content").filter(|text| !text.is_empty())
}

/// Pulls `choices[0].message.content` out of a chat-completions body.
/// `reasoning_content` (or any other `*_content` key) never matches, and
/// key names quoted inside string values are ignored. `None` when the
/// field is absent, not a string, or empty/whitespace.
pub fn parse_content(body: &str) -> Option<String> {
    let scope = after_key(body, "message").map_or(body, |idx| &body[idx..]);
    let scope = balanced_object(scope).unwrap_or(scope);
    json::extract_string_field(scope, "content").filter(|text| !text.trim().is_empty())
}

/// Byte offset just past the first real `"key":` pair, skipping key
/// mentions inside string values. `None` when the key is absent.
fn after_key(text: &str, key: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let needle = format!("\"{key}\"");
    let mut idx = 0;
    let mut in_string = false;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if in_string {
            if byte == b'\\' {
                idx += 2;
                continue;
            }
            if byte == b'"' {
                in_string = false;
            }
            idx += 1;
            continue;
        }
        if byte == b'"' {
            if text[idx..].starts_with(&needle) {
                let mut rest = idx + needle.len();
                rest += text[rest..]
                    .chars()
                    .take_while(char::is_ascii_whitespace)
                    .map(char::len_utf8)
                    .sum::<usize>();
                return text[rest..].starts_with(':').then_some(rest + 1);
            }
            in_string = true;
        }
        idx += 1;
    }
    None
}

/// The substring from the first `{` through its matching `}`, skipping
/// braces inside strings. `None` when no complete object is present.
fn balanced_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut idx = start;
    while idx < bytes.len() {
        let byte = bytes[idx];
        if in_string {
            if byte == b'\\' {
                idx += 2;
                continue;
            }
            if byte == b'"' {
                in_string = false;
            }
        } else if byte == b'"' {
            in_string = true;
        } else if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(&text[start..=idx]);
            }
        }
        idx += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ChatMessage, Role};
    use crate::session;

    #[test]
    fn body_is_byte_exact_and_escapes_content() {
        let session = session::with_transcript(&session::new("sys \"quoted\"\n"), "说 \"你好\"");
        let request = ChatRequest::new(
            "Qwen/Qwen2.5-7B-Instruct",
            session::messages(&session),
            0.2,
            1024,
        );
        assert_eq!(
            request.body_json(),
            "{\"model\":\"Qwen/Qwen2.5-7B-Instruct\",\"messages\":[\
             {\"role\":\"system\",\"content\":\"sys \\\"quoted\\\"\\n\"},\
             {\"role\":\"user\",\"content\":\"说 \\\"你好\\\"\"}],\
             \"temperature\":0.2,\"max_tokens\":1024}"
        );
    }

    #[test]
    fn disable_thinking_adds_the_chat_template_kwarg() {
        let mut request = ChatRequest::new("m", Vec::new(), 0.2, 16);
        request.disable_thinking = true;
        assert_eq!(
            request.body_json(),
            "{\"model\":\"m\",\"messages\":[],\"temperature\":0.2,\"max_tokens\":16,\"chat_template_kwargs\":{\"enable_thinking\":false}}"
        );
    }

    #[test]
    fn empty_message_list_is_still_valid_json() {
        let request = ChatRequest::new("m", Vec::new(), 0.2, 16);
        assert_eq!(
            request.body_json(),
            "{\"model\":\"m\",\"messages\":[],\"temperature\":0.2,\"max_tokens\":16}"
        );
    }

    #[test]
    fn parse_content_reads_the_message_and_ignores_reasoning_content() {
        let body = r#"{"choices":[{"message":{"role":"assistant",
            "reasoning_content":"\"content\":\" decoy \"","content":"你好，世界。"},
            "finish_reason":"stop"}]}"#;
        assert_eq!(parse_content(body).unwrap(), "你好，世界。");
    }

    #[test]
    fn parse_content_rejects_missing_or_blank_content() {
        assert_eq!(parse_content(r#"{"choices":[]}"#), None);
        assert_eq!(
            parse_content(r#"{"choices":[{"message":{"content":"  "}}]}"#),
            None
        );
        assert_eq!(parse_content("not json"), None);
    }

    #[test]
    fn key_lookup_skips_strings_and_requires_a_colon() {
        assert!(after_key(r#"{"x":"\"message\"","message":{"a":1}}"#, "message").is_some());
        assert!(after_key(r#"{"message mentioned":1}"#, "message").is_none());
        assert!(after_key("garbage", "message").is_none());
        assert!(balanced_object(r#"{"a":{"b":1},"c":"}"}"#)
            .unwrap()
            .ends_with("\"c\":\"}\"}"));
        assert!(balanced_object(r#"{"a":{"b":1}"#).is_none());
    }

    #[test]
    fn stream_adds_the_wire_flag() {
        let mut request = ChatRequest::new("m", Vec::new(), 0.2, 16);
        request.stream = true;
        assert!(request.body_json().contains("\"stream\":true"));
        assert!(!ChatRequest::new("m", Vec::new(), 0.2, 16)
            .body_json()
            .contains("stream"));
    }

    #[test]
    fn parse_delta_reads_content_and_ignores_reasoning() {
        let line = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"...\",\"content\":\"你好\"}}]}";
        assert_eq!(parse_delta(line).unwrap(), "你好");
        assert_eq!(parse_delta("data: [DONE]"), None);
        assert!(is_done("data: [DONE]"));
        assert!(is_done("data: [DONE]\n"));
        assert!(!is_done("data: {\"choices\":[]}"));
        assert_eq!(
            parse_delta("data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}"),
            None
        );
        assert_eq!(parse_delta("event: ping"), None);
        assert_eq!(parse_delta("data: not json"), None);
    }

    #[test]
    fn roles_and_content_render_in_order() {
        let turns = vec![
            ChatMessage::new(Role::System, "s"),
            ChatMessage::new(Role::User, "u"),
        ];
        let body = ChatRequest::new("m", turns, 0.2, 8).body_json();
        assert!(body.contains(
            "{\"role\":\"system\",\"content\":\"s\"},{\"role\":\"user\",\"content\":\"u\"}"
        ));
    }
}
