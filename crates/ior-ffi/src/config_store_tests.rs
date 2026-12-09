//! Unit tests for [`crate::config_store`].

use super::*;
use std::path::PathBuf;

fn sample_model_config() -> ModelConfig {
    ModelConfig {
        asr_endpoint: "https://api.example.com/v1/audio/transcriptions".to_string(),
        asr_model: "whisper-1".to_string(),
        asr_api_key: "sk-asr-secret#1".to_string(),
        llm_endpoint: "https://api.example.com/v1/chat/completions".to_string(),
        llm_model: "gpt-4o-mini".to_string(),
        llm_api_key: "sk-llm-secret\"2".to_string(),
        llm_system_prompt: "自定义润色提示词\n1. 保留原意\n2. 只输出正文".to_string(),
    }
}

fn temp_config_path(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir()
        .join(format!("ior-cfgstore-{}-{}-{seq}", tag, std::process::id()))
        .join("config.toml")
}

#[test]
fn debug_output_redacts_api_keys() {
    let cfg = sample_model_config();
    let text = format!("{cfg:?}");
    assert!(text.contains("<set>"), "{text}");
    assert!(!text.contains("sk-asr-secret"), "{text}");
    assert!(!text.contains("sk-llm-secret"), "{text}");
}

#[test]
fn validation_trims_and_rejects_bad_urls_or_empty_models() {
    let mut cfg = sample_model_config();
    cfg.asr_endpoint = format!("  {}  ", cfg.asr_endpoint);
    cfg.llm_model = "  qwen-plus \t".to_string();
    cfg.asr_api_key = "  sk-key  ".to_string();
    let clean = validate_model_config(&cfg).expect("valid");
    assert_eq!(
        clean.asr_endpoint,
        "https://api.example.com/v1/audio/transcriptions"
    );
    assert_eq!(clean.llm_model, "qwen-plus");
    assert_eq!(clean.asr_api_key, "sk-key");

    let mut bad_url = sample_model_config();
    bad_url.asr_endpoint = "ftp://bad/v1".to_string();
    assert!(validate_model_config(&bad_url)
        .unwrap_err()
        .contains("asr.endpoint"));

    let mut empty_model = sample_model_config();
    empty_model.llm_model = "   ".to_string();
    assert!(validate_model_config(&empty_model)
        .unwrap_err()
        .contains("llm.model"));

    // Built-in prompt or blank collapses to "" (meaning built-in); CRLF normalizes to LF.
    assert_eq!(normalize_system_prompt(""), "");
    assert_eq!(normalize_system_prompt("   \n\t "), "");
    assert_eq!(normalize_system_prompt(llm::prompt::SYSTEM_PROMPT), "");
    assert_eq!(
        normalize_system_prompt(" line1\r\nline2 \r\n"),
        "line1\nline2"
    );
}

#[test]
fn patch_preserves_comments_other_sections_and_inline_notes() {
    let existing = "\
# header comment
[voice]
hotkey = \"ctrl+grave\"

[asr] # remote ASR
protocol = \"openai\"
endpoint = \"http://node02:8000/v1/audio/transcriptions\" # old url
model = \"auto\" # auto probe
timeout_ms = 15000

[llm]
enabled = true
endpoint = \"http://node04:8081/v1/chat/completions\"
model = \"Qwen3.8-27B\"
api_key = \"old#with#hash\" # keep this note
max_tokens = 512
";
    let cfg = sample_model_config();
    let updated = patch_toml_text(existing, &cfg).expect("patch");
    assert!(updated.contains("# header comment"), "{updated}");
    assert!(
        updated.contains("[voice]\nhotkey = \"ctrl+grave\""),
        "{updated}"
    );
    assert!(updated.contains("# old url"), "{updated}");
    assert!(updated.contains("# keep this note"), "{updated}");
    assert!(updated.contains("timeout_ms = 15000"), "{updated}");
    assert!(updated.contains("max_tokens = 512"), "{updated}");
    // Missing asr.api_key was inserted inside [asr].
    let loaded = user_config::apply(
        &user_config::default_table(),
        &user_config::parse(&updated).expect("reparse"),
    )
    .expect("schema");
    assert_eq!(from_config(&loaded), cfg);
    assert_eq!(loaded.asr.timeout_ms, 15_000);
    assert_eq!(loaded.llm.max_tokens, 512);
}

#[test]
fn patch_appends_missing_sections_and_handles_dotted_root_keys() {
    // Missing both sections from an empty file.
    let cfg = sample_model_config();
    let created = patch_toml_text("", &cfg).expect("empty");
    let loaded = user_config::apply(
        &user_config::default_table(),
        &user_config::parse(&created).expect("reparse"),
    )
    .expect("schema");
    assert_eq!(from_config(&loaded), cfg);

    // Root-level dotted key triggers canonical table fallback cleanly.
    let dotted = "asr.endpoint = \"http://old:8000/v1\"\n[engine]\npage_size = 7\n";
    let updated = patch_toml_text(dotted, &cfg).expect("dotted");
    let loaded = user_config::apply(
        &user_config::default_table(),
        &user_config::parse(&updated).expect("reparse"),
    )
    .expect("schema");
    assert_eq!(from_config(&loaded), cfg);
    assert_eq!(loaded.engine.page_size, 7);
}

#[test]
fn save_creates_private_file_and_refuses_to_clobber_broken_toml() {
    let path = temp_config_path("save");
    let cfg = sample_model_config();
    save_model_config_to(&path, &cfg).expect("save");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config file with api_key must be 0600");
    }
    let text = fs::read_to_string(&path).expect("read");
    let loaded = user_config::apply(
        &user_config::default_table(),
        &user_config::parse(&text).expect("parse"),
    )
    .expect("apply");
    assert_eq!(from_config(&loaded), cfg);

    // Syntax error in existing file must return Io error and leave file untouched.
    let broken = "[asr\nendpoint = \"http://x\"\n";
    fs::write(&path, broken).expect("write broken");
    let err = save_model_config_to(&path, &cfg).unwrap_err();
    assert!(matches!(err, ConfigSaveError::Io(_)), "{err:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), broken);

    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}
