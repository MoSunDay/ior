//! Schema extraction for the `[opencoder]` section.

use crate::model::{AecMode, Opencoder};
use crate::value::Value;

use super::{
    expect_bool, expect_int_in, expect_nonempty_str, expect_str, expect_table, expect_url,
    parse_enum,
};

fn validate_env_ident(raw: &str, path: &str, allow_dot: bool) -> Result<String, String> {
    let trimmed = raw.trim();
    let valid = !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || (allow_dot && b == b'.')
        })
        && !trimmed.starts_with('.');
    if valid {
        Ok(trimmed.to_string())
    } else {
        Err(format!(
            "{path}: expected 1..=64 safe ASCII identifier chars (got {trimmed:?})"
        ))
    }
}

pub(super) fn parse_opencoder(
    value: &Value,
    warnings: &mut Vec<String>,
) -> Result<Opencoder, String> {
    let table = expect_table(value, "opencoder")?;
    let mut oc = Opencoder::default();
    for (key, value) in table.iter() {
        match key {
            "enabled" => oc.enabled = expect_bool(value, "opencoder.enabled")?,
            "hotkey" => {
                oc.hotkey = expect_str(value, "opencoder.hotkey")?.trim().to_string();
            }
            "command" => {
                oc.command = expect_nonempty_str(value, "opencoder.command")?
                    .trim()
                    .to_string();
            }
            "workdir" => {
                oc.workdir = expect_str(value, "opencoder.workdir")?.trim().to_string();
            }
            "env" => {
                let raw = expect_nonempty_str(value, "opencoder.env")?;
                oc.env = validate_env_ident(raw, "opencoder.env", false)?;
            }
            "env_provider" => {
                let raw = expect_nonempty_str(value, "opencoder.env_provider")?;
                oc.env_provider = validate_env_ident(raw, "opencoder.env_provider", true)?;
            }
            "env_base_url" => {
                let raw = expect_str(value, "opencoder.env_base_url")?.trim();
                if raw.is_empty() {
                    oc.env_base_url.clear();
                } else {
                    oc.env_base_url = expect_url(value, "opencoder.env_base_url")?
                        .trim()
                        .to_string();
                }
            }
            "env_model" => {
                oc.env_model = expect_str(value, "opencoder.env_model")?.trim().to_string();
            }
            "env_api_key" => {
                oc.env_api_key = expect_str(value, "opencoder.env_api_key")?
                    .trim()
                    .to_string();
            }
            "env_api_key_env" => {
                oc.env_api_key_env = expect_str(value, "opencoder.env_api_key_env")?
                    .trim()
                    .to_string();
            }
            "env_context_limit" => {
                let n = expect_int_in(value, "opencoder.env_context_limit", 0, 2_000_000)?;
                if n != 0 && n < 4_096 {
                    return Err(format!(
                        "opencoder.env_context_limit: expected 0 or 4096..=2000000 (got {n})"
                    ));
                }
                oc.env_context_limit = u32::try_from(n).expect("range checked");
            }
            "model" => {
                oc.model = expect_str(value, "opencoder.model")?.trim().to_string();
            }
            "agent" => {
                oc.agent = expect_str(value, "opencoder.agent")?.trim().to_string();
            }
            "system_prompt" => {
                oc.system_prompt = expect_str(value, "opencoder.system_prompt")?.to_string();
            }
            "silence_ms" => {
                oc.silence_ms =
                    u32::try_from(expect_int_in(value, "opencoder.silence_ms", 400, 10_000)?)
                        .expect("range checked");
            }
            "vad_threshold" => {
                oc.vad_threshold =
                    u32::try_from(expect_int_in(value, "opencoder.vad_threshold", 50, 10_000)?)
                        .expect("range checked");
            }
            "min_speech_ms" => {
                oc.min_speech_ms =
                    u32::try_from(expect_int_in(value, "opencoder.min_speech_ms", 100, 3_000)?)
                        .expect("range checked");
            }
            "max_utterance_ms" => {
                oc.max_utterance_ms = u32::try_from(expect_int_in(
                    value,
                    "opencoder.max_utterance_ms",
                    3_000,
                    120_000,
                )?)
                .expect("range checked");
            }
            "timeout_ms" => {
                oc.timeout_ms = u32::try_from(expect_int_in(
                    value,
                    "opencoder.timeout_ms",
                    5_000,
                    600_000,
                )?)
                .expect("range checked");
            }
            "notify" => oc.notify = expect_bool(value, "opencoder.notify")?,
            "duplex" => oc.duplex = expect_bool(value, "opencoder.duplex")?,
            "aec_mode" => {
                oc.aec_mode = parse_enum(
                    value,
                    "opencoder.aec_mode",
                    &["auto", "pipewire", "software", "off"],
                    AecMode::parse,
                )?;
            }
            "barge_in" => oc.barge_in = expect_bool(value, "opencoder.barge_in")?,
            "barge_in_ms" => {
                oc.barge_in_ms =
                    u32::try_from(expect_int_in(value, "opencoder.barge_in_ms", 60, 1_000)?)
                        .expect("range checked");
            }
            "barge_in_threshold_boost" => {
                oc.barge_in_threshold_boost = u32::try_from(expect_int_in(
                    value,
                    "opencoder.barge_in_threshold_boost",
                    100,
                    400,
                )?)
                .expect("range checked");
            }
            "echo_tail_ms" => {
                oc.echo_tail_ms =
                    u32::try_from(expect_int_in(value, "opencoder.echo_tail_ms", 0, 1_500)?)
                        .expect("range checked");
            }
            "speak_progress" => {
                oc.speak_progress = expect_bool(value, "opencoder.speak_progress")?;
            }
            other => warnings.push(format!("unknown key 'opencoder.{other}'")),
        }
    }
    Ok(oc)
}

#[cfg(test)]
mod tests {
    use crate::model::{default_table, AecMode, Config, Opencoder};
    use crate::parser::parse;
    use crate::patch::{apply, apply_with_warnings};

    #[test]
    fn defaults_and_valid_opencoder_patch_roundtrip() {
        let def = Opencoder::default();
        assert!(def.enabled);
        assert_eq!(def.hotkey, "ctrl+k");
        assert_eq!(def.command, "opencoder");
        assert_eq!(def.env, "ior-desktop-ui");
        assert_eq!(def.env_provider, "node03-qwen4");
        assert_eq!(def.env_base_url, "http://node03:9001/v1");
        assert_eq!(def.env_model, "Qwen4-35B-A3B-FP8");
        assert_eq!(def.env_api_key, "");
        assert_eq!(def.env_api_key_env, "");
        assert_eq!(def.env_context_limit, 312_000);
        assert_eq!(def.silence_ms, 1_500);
        assert_eq!(def.vad_threshold, 450);
        assert_eq!(def.min_speech_ms, 300);
        assert_eq!(def.max_utterance_ms, 30_000);
        assert_eq!(def.timeout_ms, 180_000);
        assert!(!def.notify);
        assert!(def.duplex);
        assert_eq!(def.aec_mode, AecMode::Auto);
        assert!(def.barge_in);
        assert_eq!(def.barge_in_ms, 160);
        assert_eq!(def.barge_in_threshold_boost, 180);
        assert_eq!(def.echo_tail_ms, 250);
        assert!(!def.speak_progress);

        let user = parse(
            "[opencoder]\n\
             enabled = false\n\
             hotkey = \"ctrl+alt+k\"\n\
             command = \"/usr/local/bin/opencoder\"\n\
             workdir = \"~/projects\"\n\
             env = \"custom-ui-env\"\n\
             env_provider = \"lan.qwen4\"\n\
             env_base_url = \"http://192.168.1.20:9001/v1\"\n\
             env_model = \"Qwen4-35B-A3B-FP8\"\n\
             env_api_key = \"sk-local-test\"\n\
             env_api_key_env = \"IOR_OC_API_KEY\"\n\
             env_context_limit = 262144\n\
             model = \"anthropic/claude-sonnet-4\"\n\
             agent = \"act\"\n\
             system_prompt = \"Be concise.\"\n\
             silence_ms = 1200\n\
             vad_threshold = 600\n\
             min_speech_ms = 250\n\
             max_utterance_ms = 45000\n\
             timeout_ms = 90000\n\
             notify = true\n\
             duplex = false\n\
             aec_mode = \"software\"\n\
             barge_in = false\n\
             barge_in_ms = 240\n\
             barge_in_threshold_boost = 220\n\
             echo_tail_ms = 350\n\
             speak_progress = true\n",
        )
        .expect("parse");
        let cfg = apply(&default_table(), &user).expect("apply");
        assert!(!cfg.opencoder.enabled);
        assert_eq!(cfg.opencoder.hotkey, "ctrl+alt+k");
        assert_eq!(cfg.opencoder.command, "/usr/local/bin/opencoder");
        assert_eq!(cfg.opencoder.workdir, "~/projects");
        assert_eq!(cfg.opencoder.env, "custom-ui-env");
        assert_eq!(cfg.opencoder.env_provider, "lan.qwen4");
        assert_eq!(cfg.opencoder.env_base_url, "http://192.168.1.20:9001/v1");
        assert_eq!(cfg.opencoder.env_model, "Qwen4-35B-A3B-FP8");
        assert_eq!(cfg.opencoder.env_api_key, "sk-local-test");
        assert_eq!(cfg.opencoder.env_api_key_env, "IOR_OC_API_KEY");
        assert_eq!(cfg.opencoder.env_context_limit, 262_144);
        assert!(!format!("{:?}", cfg.opencoder).contains("sk-local-test"));
        assert_eq!(cfg.opencoder.model, "anthropic/claude-sonnet-4");
        assert_eq!(cfg.opencoder.agent, "act");
        assert_eq!(cfg.opencoder.system_prompt, "Be concise.");
        assert_eq!(cfg.opencoder.silence_ms, 1_200);
        assert_eq!(cfg.opencoder.vad_threshold, 600);
        assert_eq!(cfg.opencoder.min_speech_ms, 250);
        assert_eq!(cfg.opencoder.max_utterance_ms, 45_000);
        assert_eq!(cfg.opencoder.timeout_ms, 90_000);
        assert!(cfg.opencoder.notify);
        assert!(!cfg.opencoder.duplex);
        assert_eq!(cfg.opencoder.aec_mode, AecMode::Software);
        assert!(!cfg.opencoder.barge_in);
        assert_eq!(cfg.opencoder.barge_in_ms, 240);
        assert_eq!(cfg.opencoder.barge_in_threshold_boost, 220);
        assert_eq!(cfg.opencoder.echo_tail_ms, 350);
        assert!(cfg.opencoder.speak_progress);
    }

    #[test]
    fn opencoder_rejects_bad_ranges_and_warns_unknown() {
        for (toml, prefix) in [
            ("[opencoder]\ncommand = \"   \"\n", "opencoder.command:"),
            ("[opencoder]\nenv = \"../escape\"\n", "opencoder.env:"),
            (
                "[opencoder]\nenv_provider = \"bad/id\"\n",
                "opencoder.env_provider:",
            ),
            (
                "[opencoder]\nenv_base_url = \"ftp://node03:9001/v1\"\n",
                "opencoder.env_base_url:",
            ),
            (
                "[opencoder]\nenv_context_limit = 1024\n",
                "opencoder.env_context_limit:",
            ),
            ("[opencoder]\nsilence_ms = 100\n", "opencoder.silence_ms:"),
            (
                "[opencoder]\nvad_threshold = 10\n",
                "opencoder.vad_threshold:",
            ),
            (
                "[opencoder]\nmin_speech_ms = 50\n",
                "opencoder.min_speech_ms:",
            ),
            (
                "[opencoder]\nmax_utterance_ms = 1000\n",
                "opencoder.max_utterance_ms:",
            ),
            ("[opencoder]\ntimeout_ms = 1000\n", "opencoder.timeout_ms:"),
            ("[opencoder]\nnotify = \"yes\"\n", "opencoder.notify:"),
            ("[opencoder]\naec_mode = \"magic\"\n", "opencoder.aec_mode:"),
            ("[opencoder]\nbarge_in_ms = 20\n", "opencoder.barge_in_ms:"),
            (
                "[opencoder]\nbarge_in_threshold_boost = 50\n",
                "opencoder.barge_in_threshold_boost:",
            ),
            (
                "[opencoder]\necho_tail_ms = 5000\n",
                "opencoder.echo_tail_ms:",
            ),
        ] {
            let parsed = parse(toml).expect("syntax");
            let err = apply(&default_table(), &parsed).unwrap_err();
            assert!(err.starts_with(prefix), "{toml} -> {err}");
        }

        let unknown = parse("[opencoder]\nextra_knob = 42\n").expect("parse");
        let loaded = apply_with_warnings(&default_table(), &unknown).expect("warn");
        assert_eq!(loaded.config, Config::default());
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("opencoder.extra_knob")));
    }
}
