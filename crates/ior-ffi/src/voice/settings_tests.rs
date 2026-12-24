//! Settings tests for [`super`]: chain building per engine mode,
//! model=auto probing, hotkey parsing, API keys and the LLM client setup.

use super::*;
use ior_config::Config;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn remote_of(settings: &VoiceSettings) -> &AsrSettings {
    match settings.asr.last() {
        Some(EngineConfig::Remote(remote)) => remote,
        other => panic!("expected a trailing remote engine, got {other:?}"),
    }
}

fn temp_model_dir() -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ior-voice-settings-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create model dir");
    fs::write(dir.join("model.int8.onnx"), b"model").expect("model");
    fs::write(dir.join("tokens.txt"), b"tokens").expect("tokens");
    dir
}

#[test]
fn settings_map_the_config_sections() {
    let settings = settings_from_config(&Config::default());
    assert!(settings.enabled);
    assert_eq!(
        settings.hotkey,
        Hotkey {
            keysym: hotkey::KEY_GRAVE,
            mods: hotkey::MOD_CTRL
        }
    );
    assert_eq!(settings.hotkey_label.to_str().unwrap(), "ctrl+`");
    assert_eq!(
        settings.polish_hotkey,
        Hotkey {
            keysym: 0x0031,
            mods: hotkey::MOD_CTRL
        },
        "ctrl+1 by default"
    );
    assert_eq!(settings.polish_hotkey_label.to_str().unwrap(), "ctrl+1");
    assert_eq!(
        settings.context_chars, 0,
        "no self-feedback live ASR prompt"
    );
    assert!(settings.live, "live preview is the default UX");
    assert_eq!(settings.live_interval_ms, 2_000);
    assert_eq!(remote_of(&settings).model, "Qwen/Qwen3-ASR-1.7B");
    assert_eq!(remote_of(&settings).timeout_ms, 15_000);
    assert_eq!(remote_of(&settings).api_key_env, "IOR_ASR_API_KEY");
    assert!(!remote_of(&settings).api_key.is_set(), "no key by default");
    let llm = settings.llm.as_ref().expect("llm.enabled defaults true");
    assert_eq!(llm.endpoint, "http://node04:8081/v1/chat/completions");
    assert_eq!(llm.model, "Qwen3.8-27B");
    assert_eq!(llm.api_key_env, "IOR_LLM_API_KEY");
    assert_eq!(llm.timeout_ms, 30_000);
    assert_eq!(llm.max_tokens, 1_024);
    assert!(llm.disable_thinking, "node04 Qwen3.8-27B default");
    assert!(settings.system_prompt.is_empty());
}

#[test]
fn a_disabled_llm_drops_the_client() {
    let mut config = Config::default();
    config.llm.enabled = false;
    let settings = settings_from_config(&config);
    assert!(settings.llm.is_none());
}

#[test]
fn llm_settings_are_frozen_into_the_client() {
    let mut config = Config::default();
    config.llm.enabled = true;
    config.llm.endpoint = "http://node04:8001/v1/chat/completions".into();
    config.llm.model = "Qwen/Qwen2.5-14B-Instruct".into();
    config.llm.api_key = " llm-secret ".into();
    config.llm.api_key_env = "IOR_TEST_LLM_KEY".into();
    config.llm.timeout_ms = 9_000;
    config.llm.max_tokens = 512;
    config.llm.disable_thinking = false;
    config.llm.system_prompt = "  custom polisher  ".into();
    config.asr.api_key = "asr-secret".into();
    let settings = settings_from_config(&config);
    let llm = settings.llm.as_ref().expect("enabled");
    assert_eq!(llm.endpoint, "http://node04:8001/v1/chat/completions");
    assert_eq!(llm.model, "Qwen/Qwen2.5-14B-Instruct");
    assert_eq!(llm.api_key.trimmed(), Some("llm-secret"), "trimmed at use");
    assert_eq!(llm.api_key_env, "IOR_TEST_LLM_KEY");
    assert_eq!(llm.timeout_ms, 9_000);
    assert_eq!(llm.max_tokens, 512);
    assert!(!llm.disable_thinking);
    assert_eq!(remote_of(&settings).api_key.trimmed(), Some("asr-secret"));
    // Keys travel in a Secret: Debug output never carries them.
    let dump = format!("{settings:?}");
    assert!(
        !dump.contains("llm-secret") && !dump.contains("asr-secret"),
        "{dump}"
    );
    assert!(dump.contains("Secret(set)"), "{dump}");
    assert_eq!(settings.system_prompt, "  custom polisher  ");
}

#[test]
fn polish_hotkey_none_or_a_typo_leaves_it_dead() {
    for spec in ["none", "off"] {
        let mut config = Config::default();
        config.voice.polish_hotkey = spec.to_string();
        let settings = settings_from_config(&config);
        assert_eq!(settings.polish_hotkey.keysym, 0, "{spec:?}");
        assert_eq!(
            settings.polish_hotkey_label.to_str().unwrap(),
            "none",
            "{spec:?}"
        );
        assert_eq!(
            settings.hotkey_label.to_str().unwrap(),
            "ctrl+`",
            "main hotkey untouched"
        );
    }
}

#[test]
fn polish_hotkey_equal_to_the_voice_hotkey_is_disabled() {
    let mut config = Config::default();
    config.voice.polish_hotkey = "ctrl+`".to_string();
    let settings = settings_from_config(&config);
    assert_eq!(settings.polish_hotkey, Hotkey { keysym: 0, mods: 0 });
    assert_eq!(settings.polish_hotkey_label.to_str().unwrap(), "none");
    assert_eq!(
        settings.hotkey_label.to_str().unwrap(),
        "ctrl+`",
        "main hotkey kept"
    );
    // The same key with other modifiers is not a clash: the voice hotkey
    // only matches its exact modifiers, so plain "`" reaches the polish
    // toggle.
    config.voice.polish_hotkey = "`".to_string();
    let settings = settings_from_config(&config);
    assert_eq!(
        settings.polish_hotkey,
        Hotkey {
            keysym: hotkey::KEY_GRAVE,
            mods: 0
        }
    );
}

#[test]
fn remote_policy_freezes_only_the_remote_engine() {
    let mut config = Config::default();
    config.voice.asr.engine = user_config::AsrEngineMode::Remote;
    let settings = settings_from_config(&config);
    assert_eq!(settings.asr.len(), 1);
    assert_eq!(settings.asr[0].label(), "remote");
}

#[test]
fn sensevoice_policy_freezes_local_first_when_probed() {
    let dir = temp_model_dir();
    let mut config = Config::default();
    config.voice.asr.engine = user_config::AsrEngineMode::SenseVoice;
    config.voice.asr.sensevoice_command = "sh".to_string();
    config.voice.asr.sensevoice_model_dir = dir.to_string_lossy().into_owned();
    config.voice.asr.sensevoice_threads = 3;
    let settings = settings_from_config(&config);
    let labels: Vec<&str> = settings.asr.iter().map(EngineConfig::label).collect();
    assert_eq!(labels, vec!["sensevoice", "remote"]);
    match &settings.asr[0] {
        EngineConfig::SenseVoice(local) => {
            assert_eq!(local.num_threads, 3);
            assert_eq!(local.model_dir, dir);
        }
        other => panic!("expected sensevoice, got {other:?}"),
    }
    let _ = fs::remove_dir_all(dir);
}

fn probe_ok(remote: &AsrSettings) -> Result<String, String> {
    Ok(format!("openai-mirror/whisper-small@{}", remote.endpoint))
}

fn probe_dead(_remote: &AsrSettings) -> Result<String, String> {
    Err("asr connect refused".to_string())
}

#[test]
fn model_auto_resolves_through_the_probe() {
    let settings = settings_from_config_with(&Config::default(), probe_ok);
    assert_eq!(
        remote_of(&settings).model,
        "openai-mirror/whisper-small@http://node02:8000/v1/audio/transcriptions"
    );
}

#[test]
fn model_auto_falls_back_when_the_probe_fails() {
    let settings = settings_from_config_with(&Config::default(), probe_dead);
    assert_eq!(remote_of(&settings).model, "Qwen/Qwen3-ASR-1.7B");
}

#[test]
fn concrete_models_bypass_the_probe() {
    let mut config = Config::default();
    config.asr.model = "my/model".to_string();
    let settings = settings_from_config_with(&config, probe_dead);
    assert_eq!(remote_of(&settings).model, "my/model");
}

#[test]
fn deployed_probe_is_skipped_under_cfg_test_for_hermeticity() {
    assert_eq!(
        probe_remote_model(remote_of(&settings_from_config(&Config::default()))).unwrap_err(),
        "model probe skipped under cfg(test)"
    );
}

fn settings_with_hotkey(spec: &str) -> VoiceSettings {
    let mut config = Config::default();
    config.voice.hotkey = spec.to_string();
    settings_from_config(&config)
}

#[test]
fn hotkey_none_disables_the_hotkey() {
    for spec in ["none", "None", " NONE "] {
        let settings = settings_with_hotkey(spec);
        assert_eq!(settings.hotkey.keysym, 0, "{spec:?}");
        assert_eq!(settings.hotkey.mods, 0, "{spec:?}");
        assert_eq!(settings.hotkey_label.to_str().unwrap(), "none", "{spec:?}");
        assert!(settings.enabled, "enabled stays a separate switch");
    }
}

#[test]
fn unparsable_hotkey_disables_rather_than_reenabling_the_default() {
    // A typo used to silently resurrect ctrl+grave — voice could not
    // be turned off via the hotkey setting (regression pin).
    let settings = settings_with_hotkey("off");
    assert_eq!(settings.hotkey.keysym, 0);
    assert_eq!(settings.hotkey_label.to_str().unwrap(), "none");
}

#[test]
fn parsed_hotkey_survives_the_none_path() {
    let settings = settings_with_hotkey("ctrl+shift+u");
    assert_eq!(settings.hotkey.mods, hotkey::MOD_CTRL | hotkey::MOD_SHIFT);
    assert_eq!(settings.hotkey_label.to_str().unwrap(), "ctrl+shift+u");
}

fn slow_probe_ok(_remote: &AsrSettings) -> Result<String, String> {
    std::thread::sleep(std::time::Duration::from_millis(80));
    Ok("async/probed-asr-model".to_string())
}

#[test]
fn async_auto_model_probe_does_not_block_startup_and_applies_when_ready() {
    let t0 = std::time::Instant::now();
    let mut settings = settings_from_config_async_with(&Config::default(), slow_probe_ok);
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(50),
        "startup must not block waiting on remote /v1/models probe"
    );
    assert_eq!(remote_of(&settings).model, "Qwen/Qwen3-ASR-1.7B");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        apply_resolved_auto_model(&mut settings);
        if remote_of(&settings).model == "async/probed-asr-model" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(remote_of(&settings).model, "async/probed-asr-model");
    assert!(settings.pending_auto_model.is_none());
}
