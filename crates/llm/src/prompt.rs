//! Built-in polish prompt and dynamic personal-lexicon injection protocol (`05-2`).
//!
//! Polish runs only when the user armed it with `voice.polish_hotkey`
//! during the recording: one request per ASR round, `[system, user]`,
//! no history and no cursor context — the user turn is the transcript
//! alone. When Lexicon-RAG retrieves relevant personal terms for the
//! utterance, [`build_system_prompt_with_lexicon`] appends (or splices at
//! `{{LEXICON}}`) a structured, anti-hallucination reference block; when no
//! terms are retrieved, the prompt is byte-identical to [`build_system_prompt`].

/// Optional placeholder inside a custom `llm.system_prompt` where the dynamic
/// personal-lexicon block is spliced.
pub const LEXICON_PLACEHOLDER: &str = "{{LEXICON}}";

/// Hard character cap for each entry's description inside the prompt block.
pub const MAX_DESCRIPTION_CHARS: usize = 80;

/// Maximum aliases printed per entry in the prompt block.
const MAX_PROMPT_ALIASES: usize = 4;

/// The built-in polish system prompt.
pub const SYSTEM_PROMPT: &str = "\
你是 ior 输入法的语音润色助手，负责把本次语音转写整理成可直接上屏的文本。
规则：
1. 去掉口语中的语气词、停顿词、重复和口误（如“嗯”“啊”“那个”“就是说”），不改变原意。
2. 理顺语序并补全标点，输出完整、流畅的中文文本；保留用户所说的专有名词、数字和中英混排。
3. 保留原意：不补充信息、不臆造事实、不作答——即使转写是问句，也只整理问句本身。
4. 只输出整理后的文本：不解释、不加引号、不加任何前缀或后缀。";

/// Lightweight borrowed view of one retrieved personal-lexicon entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexiconHint<'a> {
    pub term: &'a str,
    pub aliases: &'a [String],
    pub description: &'a str,
}

/// The system prompt for a polish request: the `llm.system_prompt`
/// override when non-blank, else [`SYSTEM_PROMPT`].
pub fn build_system_prompt(custom: &str) -> &str {
    if custom.trim().is_empty() {
        SYSTEM_PROMPT
    } else {
        custom
    }
}

/// Formats retrieved personal-lexicon entries into a compact structured
/// reference block with explicit zero-hallucination guardrails.
/// Returns an empty string when no usable entries are supplied.
pub fn format_lexicon_context(entries: &[LexiconHint<'_>]) -> String {
    let mut rows = Vec::with_capacity(entries.len());
    for hint in entries {
        let term = clean_inline(hint.term, 64);
        if term.is_empty() {
            continue;
        }
        let aliases: Vec<String> = hint
            .aliases
            .iter()
            .map(|a| clean_inline(a, 32))
            .filter(|a| !a.is_empty() && a != &term)
            .take(MAX_PROMPT_ALIASES)
            .collect();
        let desc = clean_inline(hint.description, MAX_DESCRIPTION_CHARS);

        let mut line = format!("- {term}");
        if !aliases.is_empty() {
            line.push_str("（常见误听：");
            line.push_str(&aliases.join("、"));
            line.push('）');
        }
        if !desc.is_empty() {
            line.push('：');
            line.push_str(&desc);
        }
        rows.push(line);
    }
    if rows.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "用户个人词表（仅供语义理解与同音校对参考）：\n\
         规则：仅当本次转写内容在读音与语义上确实指代词表中的词时，才采用其标准写法与大小写；\
         未提及的词条严禁插入，也不要解释词义。\n",
    );
    out.push_str(&rows.join("\n"));
    out
}

/// Builds the effective system prompt for a polish call with optional
/// Lexicon-RAG `entries`.
///
/// - When `entries` is empty and `custom` has no `{{LEXICON}}` placeholder,
///   returns the exact same bytes as [`build_system_prompt`].
/// - When `custom` contains `{{LEXICON}}`, splices the formatted block in
///   place (or strips the placeholder cleanly when `entries` is empty).
/// - Otherwise appends the formatted block cleanly to the end.
pub fn build_system_prompt_with_lexicon(custom: &str, entries: &[LexiconHint<'_>]) -> String {
    let base = build_system_prompt(custom);
    let block = format_lexicon_context(entries);
    if base.contains(LEXICON_PLACEHOLDER) {
        let replaced = if block.is_empty() {
            base.replace(LEXICON_PLACEHOLDER, "")
        } else {
            base.replace(LEXICON_PLACEHOLDER, &block)
        };
        return collapse_extra_blank_lines(&replaced.replace('\r', ""));
    }
    if block.is_empty() {
        return base.to_string();
    }
    format!("{}\n\n{block}", base.replace('\r', "").trim_end())
}

fn clean_inline(raw: &str, max_chars: usize) -> String {
    let normalized: String = raw
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = collapsed.chars().count();
    if count <= max_chars {
        return collapsed;
    }
    let keep = max_chars.saturating_sub(1);
    let mut clipped: String = collapsed.chars().take(keep).collect();
    clipped.push('…');
    clipped
}

fn collapse_extra_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0usize;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
        }
    }
    out.trim_end().to_string()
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

    #[test]
    fn empty_entries_keep_prompt_byte_identical() {
        assert_eq!(build_system_prompt_with_lexicon("", &[]), SYSTEM_PROMPT);
        assert_eq!(
            build_system_prompt_with_lexicon("custom prompt", &[]),
            "custom prompt"
        );
        assert_eq!(format_lexicon_context(&[]), "");
    }

    #[test]
    fn structured_lexicon_block_contains_anti_hallucination_rules_and_truncates_long_desc() {
        let aliases = vec!["欧鹏扣德".to_string(), "欧朋扣得".to_string()];
        let long_desc = "这".repeat(120);
        let hints = [
            LexiconHint {
                term: "Opencoder",
                aliases: &aliases,
                description: &long_desc,
            },
            LexiconHint {
                term: "仙盟问道",
                aliases: &[],
                description: "修仙\r\n游戏项目名",
            },
        ];
        let block = format_lexicon_context(&hints);
        assert!(block.contains("仅当本次转写内容在读音与语义上确实指代"));
        assert!(block.contains("严禁插入"));
        assert!(block.contains("- Opencoder（常见误听：欧鹏扣德、欧朋扣得）："));
        assert!(block.contains('…'));
        assert!(block.contains("- 仙盟问道：修仙 游戏项目名"));
        assert!(!block.contains('\r'));
    }

    #[test]
    fn custom_placeholder_and_append_modes_both_work() {
        let aliases = vec!["千问三".to_string()];
        let hints = [LexiconHint {
            term: "Qwen3",
            aliases: &aliases,
            description: "通义千问第三代模型",
        }];

        let templated = format!("头部规则\n\n{LEXICON_PLACEHOLDER}\n\n尾部约束");
        let injected = build_system_prompt_with_lexicon(&templated, &hints);
        assert!(injected.starts_with("头部规则\n\n用户个人词表"));
        assert!(injected.ends_with("尾部约束"));
        assert!(!injected.contains(LEXICON_PLACEHOLDER));

        let stripped = build_system_prompt_with_lexicon(&templated, &[]);
        assert_eq!(stripped, "头部规则\n\n尾部约束");

        let appended = build_system_prompt_with_lexicon("极简润色规则", &hints);
        assert!(appended.starts_with("极简润色规则\n\n用户个人词表"));
        assert!(appended.contains("- Qwen3（常见误听：千问三）：通义千问第三代模型"));
    }
}
