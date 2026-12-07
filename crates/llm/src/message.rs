//! Chat message and session data types for the polish LLM.

/// One chat-completions role. The pipeline only ever sends `System` and
/// `User`; `Assistant` exists so responses can be represented too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Instructions that steer the whole session.
    System,
    /// The user's turn: the voice transcript to polish.
    User,
    /// A model answer.
    Assistant,
}

impl Role {
    /// Wire string used in the request body.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// One `{"role": ..., "content": ...}` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    /// Sender role.
    pub role: Role,
    /// Message body (already plain text, escaped only on serialization).
    pub content: String,
}

impl ChatMessage {
    /// Builds a message from any string-like content.
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        ChatMessage {
            role,
            content: content.into(),
        }
    }
}

/// One hold-to-talk session. There is exactly one user turn: the full
/// transcript of everything said while the hotkey was held, growing as
/// live ASR refreshes it. The session is discarded on commit/cancel and
/// never persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSession {
    /// System prompt (polish instructions).
    pub system: String,
    /// Everything the user said during this hold.
    pub transcript: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_serialize_to_wire_names() {
        assert_eq!(Role::System.as_str(), "system");
        assert_eq!(Role::User.as_str(), "user");
        assert_eq!(Role::Assistant.as_str(), "assistant");
    }

    #[test]
    fn message_new_takes_ownership_of_content() {
        let message = ChatMessage::new(Role::User, "你好");
        assert_eq!(message.role, Role::User);
        assert_eq!(message.content, "你好");
    }
}
