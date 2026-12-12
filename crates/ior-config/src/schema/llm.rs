//! `[asr]` / `[llm]` schema extraction. Split from `schema.rs` to keep
//! that module inside the repo line budget; semantics follow the shared
//! `expect_*` helpers (wrong values fail with the dotted path, unknown
//! keys only warn).

use super::{
    expect_bool, expect_int_in, expect_nonempty_str, expect_str, expect_table, expect_url,
    parse_enum,
};
use crate::model::{ApiProtocol, Asr, HotwordsMode, Llm};
use crate::value::Value;

/// Parses the top-level `[asr]` section (`path = "asr"`) or its
/// deprecated `[llm.asr]` alias (`path = "llm.asr"`). Errors carry the
/// dotted path, so section recovery drops exactly the broken table.
pub(super) fn parse_asr(
    value: &Value,
    path: &str,
    warnings: &mut Vec<String>,
) -> Result<Asr, String> {
    let table = expect_table(value, path)?;
    let mut asr = Asr::default();
    for (key, value) in table.iter() {
        let at = format!("{path}.{key}");
        match key {
            "protocol" => asr.protocol = parse_enum(value, &at, &["openai"], ApiProtocol::parse)?,
            "endpoint" => asr.endpoint = expect_url(value, &at)?.to_string(),
            "model" => asr.model = expect_nonempty_str(value, &at)?.to_string(),
            // A key may legitimately be "" (unused); only the trimmed
            // value is ever considered at request time.
            "api_key" => asr.api_key = expect_str(value, &at)?.to_string(),
            "api_key_env" => asr.api_key_env = expect_nonempty_str(value, &at)?.to_string(),
            // Empty string or "auto" means omit the language field (server auto-detects).
            "language" => asr.language = expect_str(value, &at)?.to_string(),
            "timeout_ms" => {
                asr.timeout_ms =
                    u32::try_from(expect_int_in(value, &at, 100, 600_000)?).expect("range checked")
            }
            "hotwords_mode" => {
                asr.hotwords_mode = parse_enum(
                    value,
                    &at,
                    &["auto", "hotwords", "prompt", "off"],
                    HotwordsMode::parse,
                )?
            }
            "hotwords_max_count" => {
                asr.hotwords_max_count =
                    u32::try_from(expect_int_in(value, &at, 0, 500)?).expect("range checked")
            }
            other => warnings.push(format!("unknown key '{path}.{other}'")),
        }
    }
    Ok(asr)
}

/// Parses the `[llm]` polish section. The nested `[llm.asr]` table is
/// skipped: [`super::from_table`] already validated it as the deprecated
/// alias of `[asr]` (whose keys the patch layer folded in).
pub(super) fn parse_llm(value: &Value, warnings: &mut Vec<String>) -> Result<Llm, String> {
    let table = expect_table(value, "llm")?;
    let mut llm = Llm::default();
    for (key, value) in table.iter() {
        let at = format!("llm.{key}");
        match key {
            "enabled" => llm.enabled = expect_bool(value, &at)?,
            "protocol" => llm.protocol = parse_enum(value, &at, &["openai"], ApiProtocol::parse)?,
            "endpoint" => llm.endpoint = expect_url(value, &at)?.to_string(),
            "model" => llm.model = expect_nonempty_str(value, &at)?.to_string(),
            "api_key" => llm.api_key = expect_str(value, &at)?.to_string(),
            "api_key_env" => llm.api_key_env = expect_nonempty_str(value, &at)?.to_string(),
            "timeout_ms" => {
                llm.timeout_ms =
                    u32::try_from(expect_int_in(value, &at, 100, 600_000)?).expect("range checked")
            }
            "max_tokens" => {
                llm.max_tokens =
                    u32::try_from(expect_int_in(value, &at, 16, 8_192)?).expect("range checked")
            }
            "system_prompt" => llm.system_prompt = expect_str(value, &at)?.trim().to_string(),
            "disable_thinking" => llm.disable_thinking = expect_bool(value, &at)?,
            "lexicon_max_entries" => {
                llm.lexicon_max_entries =
                    u32::try_from(expect_int_in(value, &at, 0, 100)?).expect("range checked")
            }
            "lexicon_max_chars" => {
                llm.lexicon_max_chars =
                    u32::try_from(expect_int_in(value, &at, 0, 8_000)?).expect("range checked")
            }
            "asr" => {}
            "live" => warnings.push(REMOVED_LIVE.to_string()),
            "surrounding_chars" => warnings.push(REMOVED_SURROUNDING.to_string()),
            other => warnings.push(format!("unknown key 'llm.{other}'")),
        }
    }
    Ok(llm)
}

/// Warning for the deprecated nested ASR section.
pub(super) const DEPRECATED_ASR: &str = "llm.asr is deprecated; use [asr] (top-level [asr] wins)";
/// Warning for the removed automatic live polish flag.
pub(super) const REMOVED_LIVE: &str =
    "llm.live was removed; polish is switched on/off during recording with voice.polish_hotkey";
/// Warning for the removed cursor-context window.
pub(super) const REMOVED_SURROUNDING: &str =
    "llm.surrounding_chars was removed; cursor context no longer enters the prompt";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{default_table, Asr, Config, Llm};
    use crate::schema::{from_table, Loaded};
    use crate::value::Table;

    fn section_mut<'a>(table: &'a mut Table, path: &[&str]) -> &'a mut Table {
        let mut current = table;
        for part in path {
            current = current
                .get_table_mut(part)
                .unwrap_or_else(|| panic!("missing {part}"));
        }
        current
    }

    #[test]
    fn top_level_asr_overrides_defaults() {
        let mut t = default_table();
        let asr = section_mut(&mut t, &["asr"]);
        asr.insert(
            "endpoint".into(),
            Value::Str("http://10.0.0.2:9000/v1/audio/transcriptions".into()),
        );
        asr.insert("model".into(), Value::Str("Qwen/Qwen3-ASR-8B".into()));
        asr.insert("timeout_ms".into(), Value::Int(2_000));
        asr.insert("api_key".into(), Value::Str(" s3cr3t ".into()));
        asr.insert("hotwords_mode".into(), Value::Str("hotwords".into()));
        asr.insert("hotwords_max_count".into(), Value::Int(80));
        let loaded = from_table(&t).expect("asr section");
        assert_eq!(
            loaded.config.asr.endpoint,
            "http://10.0.0.2:9000/v1/audio/transcriptions"
        );
        assert_eq!(loaded.config.asr.model, "Qwen/Qwen3-ASR-8B");
        assert_eq!(loaded.config.asr.timeout_ms, 2_000);
        assert_eq!(loaded.config.asr.hotwords_mode, HotwordsMode::Hotwords);
        assert_eq!(loaded.config.asr.hotwords_max_count, 80);
        assert_eq!(
            loaded.config.asr.api_key, " s3cr3t ",
            "stored verbatim, trimmed at use"
        );
        assert_eq!(loaded.config.asr.language, "zh");
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);

        // Blank language is accepted (request omits the field so the server auto-detects).
        let mut blank = default_table();
        section_mut(&mut blank, &["asr"]).insert("language".into(), Value::Str(String::new()));
        assert_eq!(
            from_table(&blank)
                .expect("blank language")
                .config
                .asr
                .language,
            ""
        );
    }

    #[test]
    fn llm_section_overrides_defaults() {
        let mut t = default_table();
        let llm = section_mut(&mut t, &["llm"]);
        llm.insert("enabled".into(), Value::Bool(true));
        llm.insert("disable_thinking".into(), Value::Bool(true));
        llm.insert("api_key".into(), Value::Str("".into()));
        let loaded = from_table(&t).expect("llm section");
        assert!(loaded.config.llm.enabled);
        assert!(loaded.config.llm.disable_thinking);
        assert_eq!(loaded.config.llm.api_key, "");
        assert_eq!(
            loaded.config.llm.endpoint,
            "http://node04:8081/v1/chat/completions"
        );
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }

    /// The deprecated alias only makes sense through the patch layer,
    /// which is where its keys fold into `[asr]` (top-level wins).
    fn apply_user(text: &str) -> Loaded {
        crate::patch::apply_with_warnings(
            &default_table(),
            &crate::parser::parse(text).expect("parses"),
        )
        .expect("legacy alias")
    }

    #[test]
    fn legacy_llm_asr_still_parses_with_a_deprecation_warning() {
        let loaded = apply_user(
            "[llm.asr]\nendpoint = \"http://legacy:8000/v1/audio/transcriptions\"\n\
             model = \"legacy/asr\"\n",
        );
        assert_eq!(
            loaded.config.asr.endpoint,
            "http://legacy:8000/v1/audio/transcriptions"
        );
        assert_eq!(loaded.config.asr.model, "legacy/asr");
        assert_eq!(
            loaded.config.asr.timeout_ms, 15_000,
            "unlisted keys keep defaults"
        );
        assert_eq!(loaded.config.llm, Llm::default());
        assert_eq!(loaded.warnings, vec![DEPRECATED_ASR.to_string()]);
    }

    #[test]
    fn top_level_asr_wins_over_the_legacy_alias() {
        let loaded = apply_user(
            "[llm.asr]\nmodel = \"legacy/asr\"\nendpoint = \"http://legacy:8000/x\"\n\
             [asr]\nmodel = \"top/asr\"\n",
        );
        assert_eq!(loaded.config.asr.model, "top/asr");
        assert_eq!(
            loaded.config.asr.endpoint, "http://legacy:8000/x",
            "per key: the alias fills what [asr] does not list"
        );
        assert_eq!(loaded.warnings, vec![DEPRECATED_ASR.to_string()]);
    }

    #[test]
    fn broken_legacy_alias_drops_llm_not_asr() {
        // Goes through the real recovery loop shape: a schema error in
        // the alias names `llm.asr`, so dropping `[llm]` cures it while
        // the top-level `[asr]` survives.
        let mut user =
            crate::parser::parse("[asr]\nmodel = \"top/asr\"\n[llm.asr]\ntimeout_ms = 10\n")
                .expect("parses");
        assert_eq!(
            from_table(&crate::patch::merge_tables(&default_table(), &user).expect("kinds match"))
                .unwrap_err(),
            "llm.asr.timeout_ms: expected an integer in 100..=600000, got 10"
        );
        user = Table::from_pairs(
            user.iter()
                .filter(|(k, _)| *k != "llm")
                .map(|(k, v)| (k.to_string(), v.clone())),
        );
        let loaded = crate::patch::apply_with_warnings(&default_table(), &user).expect("recovered");
        assert_eq!(loaded.config.asr.model, "top/asr");
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }

    #[test]
    fn removed_keys_only_warn() {
        let mut t = default_table();
        let llm = section_mut(&mut t, &["llm"]);
        llm.insert("live".into(), Value::Bool(true));
        llm.insert("surrounding_chars".into(), Value::Int(200));
        let loaded = from_table(&t).expect("removed keys are not fatal");
        assert_eq!(
            loaded.warnings,
            vec![REMOVED_LIVE.to_string(), REMOVED_SURROUNDING.to_string()]
        );
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn protocol_rejects_anything_but_openai() {
        for (path, keys) in [("asr", vec!["asr"]), ("llm", vec!["llm"])] {
            let mut t = default_table();
            section_mut(&mut t, &keys).insert("protocol".into(), Value::Str("grpc".into()));
            assert_eq!(
                from_table(&t).unwrap_err(),
                format!("{path}.protocol: expected one of \"openai\", got \"grpc\"")
            );
        }
    }

    #[test]
    fn endpoint_accepts_https_and_rejects_bad_urls() {
        for endpoint in [
            "https://api.openai.com/v1/audio/transcriptions",
            "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions",
        ] {
            let mut t = default_table();
            section_mut(&mut t, &["asr"]).insert("endpoint".into(), Value::Str(endpoint.into()));
            assert_eq!(
                from_table(&t).expect("https asr").config.asr.endpoint,
                endpoint
            );
            let mut t = default_table();
            section_mut(&mut t, &["llm"]).insert("endpoint".into(), Value::Str(endpoint.into()));
            assert_eq!(
                from_table(&t).expect("https llm").config.llm.endpoint,
                endpoint
            );
        }
        for endpoint in [
            "node02:8000",
            "ftp://node02:8000",
            "https://",
            "http://:8000",
        ] {
            let mut t = default_table();
            section_mut(&mut t, &["asr"]).insert("endpoint".into(), Value::Str(endpoint.into()));
            assert_eq!(
                from_table(&t).unwrap_err(),
                format!("asr.endpoint: expected an http:// or https:// URL, got \"{endpoint}\"")
            );
            let mut t = default_table();
            let legacy =
                Table::from_pairs(vec![("endpoint".to_string(), Value::Str(endpoint.into()))]);
            section_mut(&mut t, &["llm"]).insert("asr".into(), Value::Table(legacy));
            assert_eq!(
                from_table(&t).unwrap_err(),
                format!(
                    "llm.asr.endpoint: expected an http:// or https:// URL, got \"{endpoint}\""
                )
            );
        }
        let mut t = default_table();
        section_mut(&mut t, &["llm"])
            .insert("endpoint".into(), Value::Str("ftp://node02:8001".into()));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "llm.endpoint: expected an http:// or https:// URL, got \"ftp://node02:8001\""
        );
    }

    #[test]
    fn type_errors_carry_paths() {
        let mut t = default_table();
        section_mut(&mut t, &["asr"]).insert("api_key".into(), Value::Int(1));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "asr.api_key: expected a string, got integer"
        );
        let mut t = default_table();
        section_mut(&mut t, &["asr"]).insert("timeout_ms".into(), Value::Int(99));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "asr.timeout_ms: expected an integer in 100..=600000, got 99"
        );
        let mut t = default_table();
        section_mut(&mut t, &["llm"]).insert("api_key_env".into(), Value::Str("  ".into()));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "llm.api_key_env: expected a non-empty string"
        );
        let mut t = default_table();
        section_mut(&mut t, &["llm"]).insert("asr".into(), Value::Int(1));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "llm.asr: expected a table, got integer"
        );
        let mut t = default_table();
        t.insert("asr".into(), Value::Str("x".into()));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "asr: expected a table, got string"
        );
    }

    #[test]
    fn unknown_keys_warn_per_section() {
        let mut t = default_table();
        section_mut(&mut t, &["asr"]).insert("mystery".into(), Value::Bool(true));
        section_mut(&mut t, &["llm"]).insert("mystery".into(), Value::Bool(true));
        let loaded = from_table(&t).expect("warnings only");
        assert_eq!(
            loaded.warnings,
            vec!["unknown key 'asr.mystery'", "unknown key 'llm.mystery'"]
        );
        assert_eq!(loaded.config.asr, Asr::default());
        assert_eq!(loaded.config.llm, Llm::default());
    }

    #[test]
    fn polish_hotkey_parses_like_the_main_hotkey() {
        let mut t = default_table();
        section_mut(&mut t, &["voice"]).insert("polish_hotkey".into(), Value::Str("none".into()));
        assert_eq!(from_table(&t).unwrap().config.voice.polish_hotkey, "none");
        let mut t = default_table();
        section_mut(&mut t, &["voice"]).insert("polish_hotkey".into(), Value::Str("   ".into()));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "voice.polish_hotkey: expected a non-empty string"
        );
        let mut t = default_table();
        section_mut(&mut t, &["voice"]).insert("polish_hotkey".into(), Value::Int(1));
        assert_eq!(
            from_table(&t).unwrap_err(),
            "voice.polish_hotkey: expected a string, got integer"
        );
    }
}
