//! Recent-transcript context for remote ASR prompts.
//!
//! vLLM >= 0.24 accepts an optional `prompt` on transcription requests;
//! feeding the tail of the previous committed transcript keeps names and
//! punctuation consistent across short push-to-talk utterances. The
//! window is measured in Unicode scalar values, not bytes, so a 200-char
//! setting cannot split a Hanzi codepoint. Local SenseVoice ignores it.

/// The last `max_chars` Unicode scalar values of `text` (0 returns "").
pub fn tail_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let total = text.chars().count();
    text.chars().skip(total.saturating_sub(max_chars)).collect()
}

/// Appends a committed transcript to `history` and keeps only the last
/// `limit_chars` characters. `limit_chars = 0` disables history entirely.
pub fn remember(history: &str, transcript: &str, limit_chars: u32) -> String {
    if limit_chars == 0 {
        return String::new();
    }
    let transcript = transcript.trim();
    let previous = history.trim();
    if transcript.is_empty() {
        return tail_chars(previous, limit_chars as usize);
    }
    if previous.is_empty() {
        return tail_chars(transcript, limit_chars as usize);
    }
    tail_chars(&format!("{previous} {transcript}"), limit_chars as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_counts_characters_not_bytes() {
        assert_eq!(tail_chars("你好世界", 2), "世界");
        assert_eq!(tail_chars("abc", 5), "abc");
        assert_eq!(tail_chars("abc", 0), "");
        assert_eq!(tail_chars("🙂语音", 3), "🙂语音");
        assert_eq!(tail_chars("🙂语音", 2), "语音");
    }

    #[test]
    fn remember_appends_and_caps_the_tail() {
        assert_eq!(remember("", "你好", 200), "你好");
        assert_eq!(remember("你好", "世界", 200), "你好 世界");
        assert_eq!(remember("你好", "世界", 4), "好 世界");
        assert_eq!(remember("你好", "  ", 200), "你好");
        assert_eq!(remember("你好", "世界", 0), "");
    }
}
