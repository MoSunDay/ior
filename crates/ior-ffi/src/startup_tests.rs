use super::*;
use crate::paths::PathEnv;

fn write_config(name: &str, text: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ior-startup-{}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join(name);
    fs::write(&path, text).expect("write config");
    path
}

#[test]
fn config_path_prefers_xdg_then_home_on_linux() {
    let xdg = paths::resolve_from_env(&PathEnv {
        is_macos: false,
        xdg_config_home: Some(PathBuf::from("/xdg")),
        home: Some(PathBuf::from("/home/u")),
        ..PathEnv::default()
    });
    assert_eq!(
        xdg.config_candidates,
        vec![PathBuf::from("/xdg/fcitx5/ior/config.toml")]
    );
    let home = paths::resolve_from_env(&PathEnv {
        is_macos: false,
        home: Some(PathBuf::from("/home/u")),
        ..PathEnv::default()
    });
    assert_eq!(
        home.config_candidates,
        vec![PathBuf::from("/home/u/.config/fcitx5/ior/config.toml")]
    );
    let empty = paths::resolve_from_env(&PathEnv::default());
    assert!(empty.config_candidates.is_empty());
}

#[test]
fn a_broken_section_only_resets_that_section() {
    let path = write_config(
        "section-drop.toml",
        "[engine]\npage_size = \"not a number\"\n\
         [asr]\nendpoint = \"http://node02:8000/v1/audio/transcriptions\"\n\
         model = \"pinned/model\"\n",
    );
    let config = read_user_config(&path).expect("salvaged config");
    assert_eq!(
        config.engine.page_size,
        user_config::Engine::default().page_size
    );
    assert_eq!(
        config.asr.endpoint,
        "http://node02:8000/v1/audio/transcriptions"
    );
    assert_eq!(config.asr.model, "pinned/model");
    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn a_broken_legacy_alias_only_resets_llm() {
    let path = write_config(
        "legacy-drop.toml",
        "[asr]\nendpoint = \"http://node02:8000/v1/audio/transcriptions\"\n\
         [llm]\nendpoint = \"http://node02:8001/v1/chat/completions\"\n\
         [llm.asr]\ntimeout_ms = \"soon\"\n",
    );
    let config = read_user_config(&path).expect("salvaged config");
    assert_eq!(config.llm, user_config::Llm::default());
    assert_eq!(
        config.asr.endpoint,
        "http://node02:8000/v1/audio/transcriptions"
    );
    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn two_broken_sections_both_drop_independently() {
    let path = write_config(
        "double-drop.toml",
        "[engine]\nmax_candidates = 0\n[voice]\nlive = 1\n",
    );
    let config = read_user_config(&path).expect("salvaged config");
    assert_eq!(config.engine, user_config::Engine::default());
    assert_eq!(config.voice, user_config::Voice::default());
    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn syntax_errors_still_lose_the_whole_file() {
    let path = write_config("broken.toml", "[voice\nenabled = true\n");
    assert!(read_user_config(&path).is_none());
    let _ = fs::remove_dir_all(path.parent().expect("parent"));
}

#[test]
fn read_lm_skips_missing_and_broken_files() {
    let dir = std::env::temp_dir().join(format!("ior-lm-test-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    let broken = dir.join("broken.gram");
    let good = dir.join("good.gram");
    fs::write(&broken, b"not a gram").expect("write");

    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"IOGRAM");
    bytes.extend_from_slice(&[1, 3]);
    for count in [3u32, 1, 0, 19] {
        bytes.extend_from_slice(&count.to_le_bytes());
    }
    for key in ["你", "好", "金"] {
        bytes.push(key.len() as u8);
        bytes.extend_from_slice(key.as_bytes());
    }
    for value in [8u8, 8, 3] {
        bytes.push(value);
    }
    bytes.push(6);
    bytes.extend_from_slice("你好".as_bytes());
    bytes.push(8);
    fs::write(&good, bytes).expect("write");

    let paths = vec![dir.join("missing.gram"), broken, good];
    let model = read_lm(&paths).expect("loads the valid model after bad paths");
    assert_eq!(model.total_weight(), 19);
    assert_eq!(model.counts(), (3, 1, 0));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn startup_config_survives_missing_or_broken_files() {
    let dir = std::env::temp_dir().join(format!("ior-cfg-test-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("config.toml");
    assert!(read_user_config(&path).is_none());
    fs::write(&path, "not toml at all\n").expect("write");
    assert!(read_user_config(&path).is_none());
    fs::write(&path, "[engine]\nunknown_knob = 1\n").expect("write");
    assert!(read_user_config(&path).is_some());
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn missing_files_read_as_none() {
    assert!(read_user_config(Path::new("/nonexistent/ior/config.toml")).is_none());
}

#[test]
fn failing_sections_parse_from_dotted_paths() {
    assert_eq!(failing_section("asr.model: x"), Some("asr".into()));
    assert_eq!(failing_section("llm.asr.model: x"), Some("llm".into()));
    assert_eq!(failing_section("llm.api_key_env: x"), Some("llm".into()));
    assert_eq!(failing_section("engine: x"), Some("engine".into()));
    assert_eq!(failing_section(""), None);
}
