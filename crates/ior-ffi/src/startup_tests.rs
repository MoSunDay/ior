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
    assert_eq!(failing_section("dict.layers: x"), Some("dict".into()));
    assert_eq!(failing_section(""), None);
}

fn make_ior_v2(groups: &[(&str, &[(&str, u32)])]) -> Vec<u8> {
    fn varint(out: &mut Vec<u8>, mut value: u32) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                return;
            }
        }
    }
    let total: usize = groups.iter().map(|(_, v)| v.len()).sum();
    let mut out = Vec::new();
    out.extend_from_slice(b"IORD");
    out.push(2);
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(groups.len() as u32).to_le_bytes());
    for &(key, vals) in groups {
        varint(&mut out, key.len() as u32);
        out.extend_from_slice(key.as_bytes());
        varint(&mut out, vals.len() as u32);
    }
    for &(_, vals) in groups {
        for &(hanzi, freq) in vals {
            varint(&mut out, hanzi.len() as u32);
            out.extend_from_slice(hanzi.as_bytes());
            varint(&mut out, freq);
        }
    }
    out
}

#[test]
fn multi_layer_ior_overlays_sum_skip_corrupt_and_hot_reload() {
    let dir = std::env::temp_dir().join(format!("ior-layers-test-{}", std::process::id()));
    let extra = dir.join("extra");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&extra).expect("mkdir");

    fs::write(
        dir.join("core.ior"),
        make_ior_v2(&[("ce'shi", &[("测试", 100)])]),
    )
    .expect("core");
    fs::write(
        extra.join("domain-ai.ior"),
        make_ior_v2(&[
            ("ce'shi", &[("测试", 50)]),
            ("da'mo'xing", &[("大模型", 500)]),
        ]),
    )
    .expect("domain");
    fs::write(dir.join("broken.ior"), b"NOT_IORD").expect("broken");

    let cfg_path = dir.join("config.toml");
    fs::write(
        &cfg_path,
        format!(
            "[dict]\nlayers = [\"core.ior\", \"broken.ior\", \"missing.ior\", \"domain-ai.ior\"]\n\
             extra_dirs = [\"{}\"]\n",
            extra.display()
        ),
    )
    .expect("cfg");

    let mut engine =
        crate::engine_state::new_engine_with_dirs(Some(dir.clone()), Some(dir.clone()), None);
    // Base + extra domain layer summed, corrupt & missing layers gracefully skipped.
    assert_eq!(
        engine.session.dict.lookup("ce'shi").unwrap()[0],
        ("测试".to_string(), 150)
    );
    assert_eq!(
        engine.session.dict.lookup("da'mo'xing").unwrap()[0],
        ("大模型".to_string(), 500)
    );

    // Hot-reload drops domain-ai.ior without restarting engine.
    fs::write(&cfg_path, "[dict]\nlayers = [\"core.ior\"]\n").expect("cfg2");
    assert_eq!(crate::config_store::reload_config(&mut engine), 0);
    assert!(engine.session.dict.lookup("da'mo'xing").is_none());
    assert_eq!(
        engine.session.dict.lookup("ce'shi").unwrap()[0],
        ("测试".to_string(), 100)
    );

    // Broken [dict] section resets only [dict], preserving [engine].
    let broken_cfg = write_config(
        "bad-dict.toml",
        "[engine]\npage_size = 7\n[dict]\nlayers = [\"\"]\n",
    );
    let salvaged = read_user_config(&broken_cfg).expect("salvaged");
    assert_eq!(salvaged.engine.page_size, 7);
    assert_eq!(salvaged.dict, user_config::Dict::default());
    let _ = fs::remove_dir_all(broken_cfg.parent().expect("parent"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mmap_cache_roundtrip_0600_invalidation_and_unwritable_fallback() {
    let dir = std::env::temp_dir().join(format!("ior-mmap-cache-test-{}", std::process::id()));
    let cache = dir.join("cache");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    let dict_path = dir.join("core.ior");
    fs::write(&dict_path, make_ior_v2(&[("ni'hao", &[("你好", 100)])])).expect("write dict");

    // 1) Cold build populates cache with 0600 perms and immediately mmaps it.
    let d1 = mmap_cache::load_or_build_dictionary(std::slice::from_ref(&dict_path), Some(&cache))
        .expect("cold dict");
    assert!(d1.is_external_backed(), "cold dict must settle on mmap");
    assert_eq!(d1.lookup_top("ni'hao"), Some(("你好", 100)));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let cached_files: Vec<PathBuf> = fs::read_dir(&cache)
            .expect("read cache dir")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "iorc"))
            .collect();
        assert_eq!(cached_files.len(), 1);
        let mode = fs::metadata(&cached_files[0]).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "cache file must have 0600 permissions");
    }

    // 2) Warm hit loads via mmap without rebuilding.
    let d2 = mmap_cache::load_or_build_dictionary(std::slice::from_ref(&dict_path), Some(&cache))
        .expect("warm dict");
    assert!(d2.is_external_backed());
    assert_eq!(d2.source_fingerprint(), d1.source_fingerprint());

    // 3) Modifying source file invalidates fingerprint and regenerates cache.
    fs::write(
        &dict_path,
        make_ior_v2(&[("ni'hao", &[("你好", 200)]), ("shi'jie", &[("世界", 80)])]),
    )
    .expect("update dict");
    let d3 = mmap_cache::load_or_build_dictionary(std::slice::from_ref(&dict_path), Some(&cache))
        .expect("updated dict");
    assert!(d3.is_external_backed());
    assert_ne!(d3.source_fingerprint(), d1.source_fingerprint());
    assert_eq!(d3.lookup_top("ni'hao"), Some(("你好", 200)));
    assert_eq!(d3.lookup_top("shi'jie"), Some(("世界", 80)));

    // 4) Language model mmap cache roundtrip.
    let gram_path = dir.join("core.gram");
    let mut gram_bytes = Vec::new();
    gram_bytes.extend_from_slice(b"IOGRAM");
    gram_bytes.extend_from_slice(&[1, 3]);
    for count in [2u32, 1, 0, 16] {
        gram_bytes.extend_from_slice(&count.to_le_bytes());
    }
    for key in ["你", "好"] {
        gram_bytes.push(key.len() as u8);
        gram_bytes.extend_from_slice(key.as_bytes());
    }
    gram_bytes.extend_from_slice(&[8u8, 8]);
    gram_bytes.push(6);
    gram_bytes.extend_from_slice("你好".as_bytes());
    gram_bytes.push(8);
    fs::write(&gram_path, &gram_bytes).expect("write gram");

    let m1 = mmap_cache::load_or_build_lm(&gram_path, Some(&cache)).expect("cold lm");
    assert!(m1.is_external_backed());
    assert_eq!(m1.counts(), (2, 1, 0));
    let m2 = mmap_cache::load_or_build_lm(&gram_path, Some(&cache)).expect("warm lm");
    assert!(m2.is_external_backed());
    assert_eq!(m2.source_fingerprint(), m1.source_fingerprint());

    // 5) Unwritable/missing cache dir gracefully falls back to in-memory ByteStore.
    let blocker = dir.join("not-a-dir");
    fs::write(&blocker, b"file").expect("blocker");
    let fallback_d =
        mmap_cache::load_or_build_dictionary(std::slice::from_ref(&dict_path), Some(&blocker))
            .expect("fallback dict");
    assert!(!fallback_d.is_external_backed());
    assert_eq!(fallback_d.lookup_top("ni'hao"), Some(("你好", 200)));

    let fallback_m = mmap_cache::load_or_build_lm(&gram_path, Some(&blocker)).expect("fallback lm");
    assert!(!fallback_m.is_external_backed());
    assert_eq!(fallback_m.counts(), (2, 1, 0));

    // 6) `advise_cold()` (MADV_DONTNEED) on read-only mmap preserves exact readability.
    d3.advise_cold();
    m2.advise_cold();
    assert_eq!(d3.lookup_top("ni'hao"), Some(("你好", 200)));
    assert_eq!(d3.lookup_top("shi'jie"), Some(("世界", 80)));
    assert_eq!(m2.counts(), (2, 1, 0));

    // 7) Cache quota pruning keeps at most 2 `.iorc` images and cleans legacy versions.
    fs::write(cache.join("dict-v0-legacy000000000001.iorc"), b"old").expect("legacy1");
    fs::write(cache.join("dict-v1-stale0000000000002.iorc"), b"old").expect("legacy2");
    fs::write(
        &dict_path,
        make_ior_v2(&[
            ("ni'hao", &[("你好", 300)]),
            ("shi'jie", &[("世界", 90)]),
            ("ce'shi", &[("测试", 50)]),
        ]),
    )
    .expect("update dict 3");
    let d4 = mmap_cache::load_or_build_dictionary(std::slice::from_ref(&dict_path), Some(&cache))
        .expect("updated dict 3");
    assert_eq!(d4.lookup_top("ce'shi"), Some(("测试", 50)));
    let kept_iorc: usize = fs::read_dir(&cache)
        .expect("read cache")
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "iorc"))
        .count();
    assert!(
        kept_iorc <= 2,
        "pruning must cap cached .iorc images at <= 2, got {kept_iorc}"
    );

    let _ = fs::remove_dir_all(&dir);
}
