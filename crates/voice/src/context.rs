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
}
