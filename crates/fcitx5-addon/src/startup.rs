//! Startup wiring: resolve the user config, dictionaries and language
//! model for a fresh client, and map the user-facing config model onto
//! engine-core's runtime config.
//!
//! Split out of [`crate::engine_state`] so both modules stay within the
//! repo per-file line budget. Config loading is section-fault tolerant:
//! one broken section only loses that section (journal line included),
//! never the whole file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use engine_core::config::{self as core_config, EngineConfig, FuzzyConfig};
use engine_core::dict::Dictionary;
use engine_core::lm::{self, GramModel};
use ior_config as user_config;

/// The full user config (engine + voice/llm sections), defaults on any
/// load failure.
pub fn startup_user_config() -> user_config::Config {
    let Some(path) = config_path(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    ) else {
        return user_config::Config::default();
    };
    read_user_config(&path).unwrap_or_default()
}

/// Engine config for a fresh client: the user's TOML over the defaults.
pub fn startup_config() -> EngineConfig {
    let Some(path) = config_path(
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    ) else {
        return core_config::default_config();
    };
    match read_user_config(&path) {
        Some(config) => to_engine_config(&config),
        None => core_config::default_config(),
    }
}

/// `$XDG_CONFIG_HOME/fcitx5/ior/config.toml`, falling back to
/// `$HOME/.config/fcitx5/ior/config.toml` (pure resolution).
fn config_path(xdg_config_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let base = match xdg_config_home {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => home.map(|h| Path::new(h).join(".config"))?,
    };
    Some(base.join("fcitx5").join("ior").join("config.toml"))
}

/// Reads and validates one user config file; `None` (after one-line
/// stderr diagnostics, which fcitx5 shows in its journal) on errors a
/// section drop cannot cure. A bad section (merge or schema error) only
/// resets that section: a typo in `[engine]` must never silently revert
/// the user's voice hotkey or ASR endpoint to the defaults.
fn read_user_config(path: &Path) -> Option<user_config::Config> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return None,
        Err(err) => {
            eprintln!("ior: {}: {err}", path.display());
            return None;
        }
    };
    let mut table = match user_config::parse(&text) {
        Ok(table) => table,
        Err(err) => {
            eprintln!("ior: {}: {err}", path.display());
            return None; // syntax error: no section to salvage
        }
    };
    loop {
        match user_config::apply_with_warnings(&user_config::default_table(), &table) {
            Ok(loaded) => {
                for warning in loaded.warnings {
                    eprintln!("ior: {}: {warning}", path.display());
                }
                return Some(loaded.config);
            }
            Err(err) => {
                eprintln!("ior: {}: {err}", path.display());
                let section = failing_section(&err)?;
                table.get(&section)?; // error names nothing we can drop
                eprintln!(
                    "ior: {}: section [{section}] ignored (its defaults apply); \
                     other sections kept",
                    path.display()
                );
                table = without_section(&table, &section);
            }
        }
    }
}

/// Top-level section named at the start of a dotted-path error
/// (`"asr.model: ..."` -> `asr`, `"llm.asr.model: ..."` -> `llm` for the
/// deprecated alias); `None` when the message carries no path (defensive:
/// callers treat that as unrecoverable).
fn failing_section(err: &str) -> Option<String> {
    let section = err.split(['.', ':']).next()?.trim();
    (!section.is_empty()).then(|| section.to_string())
}

/// The table minus one top-level section (tables are insertion-ordered
/// vectors; rebuild is the copy-free way to drop a key).
fn without_section(table: &user_config::Table, section: &str) -> user_config::Table {
    user_config::Table::from_pairs(
        table
            .iter()
            .filter(|(key, _)| *key != section)
            .map(|(key, value)| (key.to_string(), value.clone())),
    )
}

/// Maps the user-facing config model onto engine-core's runtime config.
pub fn to_engine_config(cfg: &user_config::Config) -> EngineConfig {
    let enter_action = match cfg.engine.enter_action {
        user_config::EnterAction::Raw => core_config::EnterAction::CommitRaw,
        user_config::EnterAction::Candidate => core_config::EnterAction::CommitBest,
    };
    let double_pinyin = match cfg.engine.double_pinyin {
        user_config::DoublePinyin::Off => core_config::DoublePinyin::Off,
        user_config::DoublePinyin::Natural => core_config::DoublePinyin::Natural,
        user_config::DoublePinyin::Xiaohe => core_config::DoublePinyin::Xiaohe,
        user_config::DoublePinyin::Mspy => core_config::DoublePinyin::Mspy,
        user_config::DoublePinyin::Custom => core_config::DoublePinyin::Custom,
    };
    let fuzzy = &cfg.engine.fuzzy;
    EngineConfig {
        fuzzy: FuzzyConfig {
            z_zh: fuzzy.z_zh,
            c_ch: fuzzy.c_ch,
            s_sh: fuzzy.s_sh,
            n_l: fuzzy.n_l,
            f_h: fuzzy.f_h,
            an_ang: fuzzy.an_ang,
            en_eng: fuzzy.en_eng,
            in_ing: fuzzy.in_ing,
        },
        double_pinyin,
        user_learning: cfg.engine.user_learning,
        page_size: cfg.engine.page_size,
        prev_page_keys: cfg.engine.prev_page_keys.clone(),
        next_page_keys: cfg.engine.next_page_keys.clone(),
        max_candidates: cfg.engine.max_candidates,
        chinese_punct: cfg.engine.chinese_punct,
        full_width: cfg.engine.full_width,
        enter_action,
    }
}

/// Dictionary for a fresh client: installed `core.ior` when present and
/// loadable, the builtin table otherwise.
pub fn startup_dictionary() -> Dictionary {
    let paths = dict_paths(
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    );
    for path in paths {
        match fs::read(&path) {
            Ok(bytes) => match Dictionary::from_ior_bytes(&bytes) {
                Ok(dict) => return dict,
                Err(err) => eprintln!("ior: {}: {err}", path.display()),
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => eprintln!("ior: {}: {err}", path.display()),
        }
    }
    Dictionary::builtin()
}

/// Dictionary lookup order: the user data dir first (lets a user drop in
/// an updated `core.ior` without touching /usr), then the system share
/// dir the install script targets.
fn dict_paths(xdg_data_home: Option<&str>, home: Option<&str>) -> Vec<PathBuf> {
    data_paths(xdg_data_home, home, "core.ior")
}

/// Language-model lookup order, mirroring [`dict_paths`] with `core.gram`.
fn lm_paths(xdg_data_home: Option<&str>, home: Option<&str>) -> Vec<PathBuf> {
    data_paths(xdg_data_home, home, "core.gram")
}

/// User data dir entry followed by the system share dir entry.
fn data_paths(xdg_data_home: Option<&str>, home: Option<&str>, file: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let user_base = match xdg_data_home {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => home.map(|h| Path::new(h).join(".local").join("share")),
    };
    if let Some(base) = user_base {
        paths.push(base.join("fcitx5").join("ior").join(file));
    }
    paths.push(Path::new("/usr/share/fcitx5/ior").join(file));
    paths
}

/// Optional language model for a fresh client: `core.gram` next to an
/// installed `core.ior` (user data dir first, then system share dir).
/// Missing files mean "no LM"; unreadable or invalid files are reported
/// and skipped so a bad model can never prevent the engine from starting.
pub fn startup_lm() -> Option<GramModel> {
    let paths = lm_paths(
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    );
    read_lm(&paths)
}

/// First readable, parseable `.gram` in `paths`; diagnostics to stderr.
fn read_lm(paths: &[PathBuf]) -> Option<GramModel> {
    for path in paths {
        match fs::read(path) {
            Ok(bytes) => match lm::from_gram_bytes(&bytes) {
                Ok(model) => return Some(model),
                Err(err) => eprintln!("ior: {}: {err}", path.display()),
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => eprintln!("ior: {}: {err}", path.display()),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn config_path_prefers_xdg_then_home() {
        assert_eq!(
            config_path(Some("/xdg"), Some("/home/u")),
            Some(PathBuf::from("/xdg/fcitx5/ior/config.toml"))
        );
        assert_eq!(
            config_path(None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/fcitx5/ior/config.toml"))
        );
        assert_eq!(config_path(None, None), None);
        // an empty XDG_CONFIG_HOME falls back to HOME
        assert_eq!(
            config_path(Some(""), Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/fcitx5/ior/config.toml"))
        );
    }

    #[test]
    fn dict_path_prefers_user_data_dir_then_system() {
        assert_eq!(
            dict_paths(Some("/xdg"), Some("/home/u")),
            vec![
                PathBuf::from("/xdg/fcitx5/ior/core.ior"),
                PathBuf::from("/usr/share/fcitx5/ior/core.ior"),
            ]
        );
        assert_eq!(
            dict_paths(None, Some("/home/u")),
            vec![
                PathBuf::from("/home/u/.local/share/fcitx5/ior/core.ior"),
                PathBuf::from("/usr/share/fcitx5/ior/core.ior"),
            ]
        );
        assert_eq!(
            dict_paths(None, None),
            vec![PathBuf::from("/usr/share/fcitx5/ior/core.ior")]
        );
    }

    #[test]
    fn a_broken_section_only_resets_that_section() {
        // [engine] carries a type error; [asr] is fine. The engine
        // section falls back to defaults while the ASR endpoint survives
        // — a config typo must never silently revert the hotkey/endpoint.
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
        // The deprecated [llm.asr] alias is validated under its own path:
        // a type error there drops [llm] (defaults) while the top-level
        // [asr] it is folded into survives untouched.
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
    fn lm_path_mirrors_dictionary_lookup() {
        assert_eq!(
            lm_paths(Some("/xdg"), Some("/home/u")),
            vec![
                PathBuf::from("/xdg/fcitx5/ior/core.gram"),
                PathBuf::from("/usr/share/fcitx5/ior/core.gram"),
            ]
        );
        assert_eq!(
            lm_paths(None, None),
            vec![PathBuf::from("/usr/share/fcitx5/ior/core.gram")]
        );
    }

    #[test]
    fn read_lm_skips_missing_and_broken_files() {
        let dir = std::env::temp_dir().join(format!("ior-lm-test-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("mkdir");
        let broken = dir.join("broken.gram");
        let good = dir.join("good.gram");
        fs::write(&broken, b"not a gram").expect("write");

        // Golden 你好=8 / 金=3 model (header + 3 unigrams + 1 bigram).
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
        // missing file -> defaults
        assert!(read_user_config(&path).is_none());
        // broken TOML -> None, no panic
        fs::write(&path, "not toml at all\n").expect("write");
        assert!(read_user_config(&path).is_none());
        // unknown key -> warning but a usable config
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
}
