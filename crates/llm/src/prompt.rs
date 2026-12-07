//! Built-in polish prompt.
//!
//! Polish runs only when the user armed it with `voice.polish_hotkey`
//! during the recording: one request per ASR round, `[system, user]`,
//! no history and no cursor context — the user turn is the transcript
//! alone. The model is told, in Chinese, to clean up dictated speech
//! without changing its meaning or answering questions.

/// The built-in polish system prompt.
pub const SYSTEM_PROMPT: &str = "\
你是 ior 输入法的语音润色助手，负责把本次语音转写整理成可直接上屏的文本。
规则：
1. 去掉口语中的语气词、停顿词、重复和口误（如“嗯”“啊”“那个”“就是说”），不改变原意。
2. 理顺语序并补全标点，输出完整、流畅的中文文本；保留用户所说的专有名词、数字和中英混排。
3. 保留原意：不补充信息、不臆造事实、不作答——即使转写是问句，也只整理问句本身。
4. 只输出整理后的文本：不解释、不加引号、不加任何前缀或后缀。";

/// The system prompt for a polish request: the `llm.system_prompt`
/// override when non-blank, else [`SYSTEM_PROMPT`].
pub fn build_system_prompt(custom: &str) -> &str {
    if custom.trim().is_empty() {
        SYSTEM_PROMPT
    } else {
        custom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_overrides_fall_back_to_the_builtin_prompt() {
        assert_eq!(build_system_prompt(""), SYSTEM_PROMPT);
        assert_eq!(build_system_prompt("  \n"), SYSTEM_PROMPT);
        assert_eq!(build_system_prompt("custom polisher"), "custom polisher");
    }

    #[test]
    fn the_builtin_prompt_states_the_polish_rules() {
        for rule in [
            "语气词",
            "停顿词",
            "重复",
            "标点",
            "专有名词",
            "不臆造",
            "不作答",
            "问句",
            "只输出",
        ] {
            assert!(SYSTEM_PROMPT.contains(rule), "missing {rule}");
        }
        for stale in ["光标", "上下文", "答案", "大脑"] {
            assert!(!SYSTEM_PROMPT.contains(stale), "still mentions {stale}");
        }
        assert!(!SYSTEM_PROMPT.contains('\r'));
    }
}
