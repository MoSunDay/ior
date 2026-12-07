//! Pure session construction: no clocks, no IO, no mutable state.
//!
//! One polish call uses one [`ChatSession`]; a later ASR round replaces
//! it with [`with_transcript`], and [`messages`] renders the request
//! turns. Nothing is appended across rounds: there is no history.

use crate::message::{ChatMessage, ChatSession, Role};

/// A fresh session with the given system prompt and an empty transcript.
pub fn new(system: impl Into<String>) -> ChatSession {
    ChatSession {
        system: system.into(),
        transcript: String::new(),
    }
}

/// The same session with `transcript` as its single user turn (the
/// previous transcript is replaced, not appended: callers pass the full
/// accumulated text). Returns an updated copy; the input is unchanged.
pub fn with_transcript(session: &ChatSession, transcript: &str) -> ChatSession {
    ChatSession {
        system: session.system.clone(),
        transcript: transcript.to_string(),
    }
}

/// Request turns: `[system, user(full transcript)]`. The user turn is
/// omitted while the transcript is empty (nothing has been heard yet).
pub fn messages(session: &ChatSession) -> Vec<ChatMessage> {
    let mut out = vec![ChatMessage::new(Role::System, session.system.clone())];
    if !session.transcript.is_empty() {
        out.push(ChatMessage::new(Role::User, session.transcript.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_session_has_an_empty_transcript() {
        let session = new("be a polisher");
        assert_eq!(session.system, "be a polisher");
        assert!(session.transcript.is_empty());
        assert_eq!(messages(&session).len(), 1);
        assert_eq!(messages(&session)[0].role, Role::System);
    }

    #[test]
    fn with_transcript_replaces_the_single_user_turn() {
        let base = new("system");
        let first = with_transcript(&base, "第一版");
        let second = with_transcript(&first, "第一版 第二版");
        assert_eq!(first.transcript, "第一版");
        assert_eq!(second.transcript, "第一版 第二版");
        assert!(base.transcript.is_empty(), "input session is untouched");
    }

    #[test]
    fn messages_render_system_then_full_transcript() {
        let session = with_transcript(&new("sys"), "完整会话转写");
        let turns = messages(&session);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0], ChatMessage::new(Role::System, "sys"));
        assert_eq!(turns[1], ChatMessage::new(Role::User, "完整会话转写"));
    }

    #[test]
    fn an_empty_transcript_sends_only_the_system_turn() {
        assert_eq!(
            messages(&new("sys")),
            vec![ChatMessage::new(Role::System, "sys")]
        );
    }
}
