//! Engine-aware remote ASR hotword injection helpers (pure functions).
//!
//! Empirical guard (`docs/ASR-MODEL-EVAL.md`):
//! - `Fun-ASR-Nano` / `Paraformer` honor the multipart `hotwords` form field
//!   with zero echo hallucination.
//! - `Qwen3-ASR-1.7B` treats `prompt` as already-decoded prefix text and echoes
//!   unrelated wordlists verbatim on silence/short audio, while silently
//!   ignoring `hotwords`.
//!
//! Therefore [`HotwordsMode::Auto`] ONLY attaches `hotwords` when the target
//! model is known to support it safely, and NEVER injects wordlists into
//! `prompt` unless the user explicitly sets [`HotwordsMode::Prompt`].

use std::collections::HashSet;

use crate::asr::AsrSettings;

/// Default cap on hotword entries sent per remote ASR request.
pub const DEFAULT_HOTWORDS_MAX_COUNT: usize = 50;

/// How personal-lexicon hotwords are attached to remote ASR requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HotwordsMode {
    /// Engine-aware default: sends `hotwords` for Fun-ASR / Paraformer, and
    /// skips injection for Qwen3-ASR / unknown engines (zero echo risk).
    #[default]
    Auto,
    /// Always send the multipart `hotwords` form field when terms exist.
    Hotwords,
    /// Opt-in: append hotwords into the `prompt` form field (for Whisper-like
    /// servers that expect vocabulary hints inside `prompt`).
    Prompt,
    /// Never attach hotwords to remote ASR requests.
    Off,
}

impl HotwordsMode {
    /// Canonical config string.
    pub fn as_str(self) -> &'static str {
        match self {
            HotwordsMode::Auto => "auto",
            HotwordsMode::Hotwords => "hotwords",
            HotwordsMode::Prompt => "prompt",
            HotwordsMode::Off => "off",
        }
    }

    /// Parses `"auto"` | `"hotwords"` | `"prompt"` | `"off"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(HotwordsMode::Auto),
            "hotwords" => Some(HotwordsMode::Hotwords),
            "prompt" => Some(HotwordsMode::Prompt),
            "off" => Some(HotwordsMode::Off),
            _ => None,
        }
    }
}

/// Optional per-request remote ASR hints (context prompt + hotwords slice).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AsrRequestOptions<'a> {
    /// Optional recent-transcript prompt (already guarded against long-hold
    /// echo by the caller).
    pub prompt: &'a str,
    /// Personal-lexicon terms eligible for `voice_asr` hotword biasing.
    pub hotwords: &'a [String],
}

/// Resolves [`HotwordsMode::Auto`] against `model` id.
///
/// Fun-ASR / Paraformer models map to [`HotwordsMode::Hotwords`]; Qwen3-ASR,
/// GLM-ASR, Whisper, and unknown models resolve to [`HotwordsMode::Off`] so
/// `auto` never causes `prompt` echo hallucination.
pub fn resolve_effective_mode(mode: HotwordsMode, model: &str) -> HotwordsMode {
    match mode {
        HotwordsMode::Auto => {
            if model_supports_hotwords_field(model) {
                HotwordsMode::Hotwords
            } else {
                HotwordsMode::Off
            }
        }
        other => other,
    }
}

/// Returns `true` when `model` is known to accept the `hotwords` multipart
/// field safely without echoing unrelated entries.
pub fn model_supports_hotwords_field(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("fun-asr") || lower.contains("funasr") || lower.contains("paraformer")
}

/// Sanitizes, deduplicates, caps at `max_count`, and formats hotwords into a
/// single space-separated string suitable for multipart form fields.
pub fn format_hotwords(terms: &[String], max_count: usize) -> String {
    if max_count == 0 || terms.is_empty() {
        return String::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in terms {
        if out.len() >= max_count {
            break;
        }
        let cleaned: String = raw
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .to_string();
        if cleaned.is_empty() {
            continue;
        }
        if seen.insert(cleaned.to_ascii_lowercase()) {
            out.push(cleaned);
        }
    }
    out.join(" ")
}

/// Populates `prompt` and/or `hotwords` multipart form fields according to
/// `settings.hotwords_mode` and `settings.model`.
pub fn apply_request_options(
    fields: &mut Vec<(String, String)>,
    settings: &AsrSettings,
    options: &AsrRequestOptions<'_>,
) {
    let base_prompt = options.prompt.trim();
    let effective = resolve_effective_mode(settings.hotwords_mode, &settings.model);
    let formatted_hotwords = match effective {
        HotwordsMode::Hotwords | HotwordsMode::Prompt => {
            format_hotwords(options.hotwords, settings.hotwords_max_count)
        }
        HotwordsMode::Auto | HotwordsMode::Off => String::new(),
    };

    match effective {
        HotwordsMode::Hotwords => {
            if !base_prompt.is_empty() {
                fields.push(("prompt".to_string(), base_prompt.to_string()));
            }
            if !formatted_hotwords.is_empty() {
                fields.push(("hotwords".to_string(), formatted_hotwords));
            }
        }
        HotwordsMode::Prompt => {
            let combined = match (base_prompt.is_empty(), formatted_hotwords.is_empty()) {
                (true, true) => String::new(),
                (false, true) => base_prompt.to_string(),
                (true, false) => formatted_hotwords,
                (false, false) => format!("{base_prompt} {formatted_hotwords}"),
            };
            if !combined.is_empty() {
                fields.push(("prompt".to_string(), combined));
            }
        }
        HotwordsMode::Auto | HotwordsMode::Off => {
            if !base_prompt.is_empty() {
                fields.push(("prompt".to_string(), base_prompt.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use net::auth;

    fn sample_settings(model: &str, mode: HotwordsMode, cap: usize) -> AsrSettings {
        AsrSettings {
            endpoint: "http://node02:8000/v1/audio/transcriptions".to_string(),
            model: model.to_string(),
            api_key: auth::Secret::default(),
            api_key_env: "IOR_ASR_API_KEY".to_string(),
            language: "zh".to_string(),
            timeout_ms: 5_000,
            hotwords_mode: mode,
            hotwords_max_count: cap,
        }
    }

    #[test]
    fn auto_mode_enables_hotwords_for_fun_asr_and_blocks_qwen_prompt_pollution() {
        assert_eq!(
            resolve_effective_mode(HotwordsMode::Auto, "Fun-ASR-Nano-2512-vllm"),
            HotwordsMode::Hotwords
        );
        assert_eq!(
            resolve_effective_mode(HotwordsMode::Auto, "iic/speech_paraformer-large"),
            HotwordsMode::Hotwords
        );
        assert_eq!(
            resolve_effective_mode(HotwordsMode::Auto, "Qwen/Qwen3-ASR-1.7B"),
            HotwordsMode::Off
        );
        assert_eq!(
            resolve_effective_mode(HotwordsMode::Auto, "openai/whisper-large-v3"),
            HotwordsMode::Off
        );
        assert_eq!(
            resolve_effective_mode(HotwordsMode::Hotwords, "Qwen/Qwen3-ASR-1.7B"),
            HotwordsMode::Hotwords
        );
        assert_eq!(
            resolve_effective_mode(HotwordsMode::Prompt, "openai/whisper-large-v3"),
            HotwordsMode::Prompt
        );
    }

    #[test]
    fn format_hotwords_dedups_strips_controls_and_caps_count() {
        let terms = vec![
            "  仙盟问道\n".to_string(),
            "Opencoder".to_string(),
            "opencoder".to_string(),
            "   ".to_string(),
            "量子计算".to_string(),
        ];
        assert_eq!(format_hotwords(&terms, 2), "仙盟问道 Opencoder");
        assert_eq!(format_hotwords(&terms, 0), "");
    }

    #[test]
    fn apply_request_options_covers_auto_hotwords_prompt_and_off_branches() {
        let words = vec!["仙盟问道".to_string(), "Opencoder".to_string()];
        let opts = AsrRequestOptions {
            prompt: "上一句",
            hotwords: &words,
        };

        // Fun-ASR under Auto -> emits both existing prompt and `hotwords`.
        let mut fun_fields = Vec::new();
        apply_request_options(
            &mut fun_fields,
            &sample_settings("Fun-ASR-Nano-2512", HotwordsMode::Auto, 50),
            &opts,
        );
        assert_eq!(
            fun_fields,
            vec![
                ("prompt".to_string(), "上一句".to_string()),
                ("hotwords".to_string(), "仙盟问道 Opencoder".to_string()),
            ]
        );

        // Qwen3-ASR under Auto -> preserves caller prompt only, never appends hotwords.
        let mut qwen_fields = Vec::new();
        apply_request_options(
            &mut qwen_fields,
            &sample_settings("Qwen/Qwen3-ASR-1.7B", HotwordsMode::Auto, 50),
            &opts,
        );
        assert_eq!(
            qwen_fields,
            vec![("prompt".to_string(), "上一句".to_string())]
        );

        // Explicit Prompt mode merges hotwords into `prompt`.
        let mut prompt_fields = Vec::new();
        apply_request_options(
            &mut prompt_fields,
            &sample_settings("whisper-large", HotwordsMode::Prompt, 50),
            &opts,
        );
        assert_eq!(
            prompt_fields,
            vec![(
                "prompt".to_string(),
                "上一句 仙盟问道 Opencoder".to_string()
            )]
        );

        // Off omits hotwords even for Fun-ASR.
        let mut off_fields = Vec::new();
        apply_request_options(
            &mut off_fields,
            &sample_settings("Fun-ASR-Nano-2512", HotwordsMode::Off, 50),
            &AsrRequestOptions {
                prompt: "",
                hotwords: &words,
            },
        );
        assert!(off_fields.is_empty());
    }
}
