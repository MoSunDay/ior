//! Polish LLM for ior: one transcription result is one chat-completions
//! session whose user turn is the transcript alone.
//!
//! - [`message`]: roles, chat messages and the session value type.
//! - [`session`]: pure session construction (`[system, user]` turns).
//! - [`prompt`]: built-in polish system prompt (no cursor context).
//! - [`request`]: request body serialization and `content` decoding.
//! - [`client`]: blocking HTTP client over the shared `net` crate.
//!
//! Polishing is opt-in per recording: the addon calls the client only
//! while the user has armed `voice.polish_hotkey`, and every live ASR
//! round triggers one stateless request (system prompt + current
//! transcript, no history). Without the hotkey the LLM is never called.

pub mod client;
pub mod message;
pub mod prompt;
pub mod request;
pub mod session;

pub use client::ChatClient;
pub use message::{ChatMessage, ChatSession, Role};
