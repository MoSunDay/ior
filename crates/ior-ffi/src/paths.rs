//! Cross-platform config, dictionary/LM, and userdb path resolution.
//!
//! Linux preserves the legacy fcitx5 XDG layout untouched:
//!   - config: `$XDG_CONFIG_HOME/fcitx5/ior/config.toml` -> `~/.config/fcitx5/ior/config.toml`
//!   - data:   `$XDG_DATA_HOME/fcitx5/ior/` -> `~/.local/share/fcitx5/ior/` -> `/usr/share/fcitx5/ior/`
//!   - userdb: `$XDG_DATA_HOME/fcitx5/ior/userdb.tsv` -> `~/.local/share/fcitx5/ior/userdb.tsv`
//!
//! macOS follows Apple conventions while still honoring XDG / `~/.config/ior`
//! for users who sync one `config.toml` across Linux and macOS:
//!   - config: `$IOR_CONFIG_DIR/config.toml`
//!     -> `~/Library/Application Support/ior/config.toml`
//!     -> `$XDG_CONFIG_HOME/ior/config.toml` -> `~/.config/ior/config.toml`
//!   - data:   `$IOR_DATA_DIR/` -> `~/Library/Application Support/ior/`
//!     -> `<bundle_resources>/` (`ior.app/Contents/Resources`)
//!   - userdb: `$IOR_DATA_DIR/userdb.tsv` -> `~/Library/Application Support/ior/userdb.tsv`

use std::path::{Path, PathBuf};

/// Resolved filesystem roots for one engine instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimePaths {
    /// Candidate `config.toml` paths in priority order (first existing wins).
    pub config_candidates: Vec<PathBuf>,
    /// Candidate directories searched for `core.ior` and `core.gram`.
    pub data_dirs: Vec<PathBuf>,
    /// Default location for `userdb.tsv` persistence.
    pub userdb_path: Option<PathBuf>,
    /// Default location for personal `lexicon.tsv` persistence.
    pub lexicon_path: Option<PathBuf>,
}

/// Platform environment snapshot for pure path resolution.
#[derive(Debug, Clone, Default)]
pub struct PathEnv {
    pub is_macos: bool,
    pub ior_config_dir: Option<PathBuf>,
    pub ior_data_dir: Option<PathBuf>,
    pub bundle_data_dir: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

/// Resolves paths from the live process environment (plus optional explicit
/// overrides passed by a host such as the macOS IMK bundle).
pub fn resolve_runtime_paths(
    config_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    bundle_data_dir: Option<PathBuf>,
) -> RuntimePaths {
    let env = PathEnv {
        is_macos: cfg!(target_os = "macos"),
        ior_config_dir: config_dir.or_else(|| non_empty_env("IOR_CONFIG_DIR")),
        ior_data_dir: data_dir.or_else(|| non_empty_env("IOR_DATA_DIR")),
        bundle_data_dir: bundle_data_dir.or_else(|| non_empty_env("IOR_BUNDLE_DATA_DIR")),
        xdg_config_home: non_empty_env("XDG_CONFIG_HOME"),
        xdg_data_home: non_empty_env("XDG_DATA_HOME"),
        home: non_empty_env("HOME"),
    };
    resolve_from_env(&env)
}

/// Pure resolution from `env`, shared by unit tests across both OS layouts.
pub fn resolve_from_env(env: &PathEnv) -> RuntimePaths {
    RuntimePaths {
        config_candidates: config_candidates(env),
        data_dirs: data_dirs(env),
        userdb_path: userdb_path(env),
        lexicon_path: lexicon_path(env),
    }
}

/// Candidate paths for a named data asset (`core.ior`, `core.gram`).
pub fn asset_paths(paths: &RuntimePaths, file: &str) -> Vec<PathBuf> {
    paths.data_dirs.iter().map(|dir| dir.join(file)).collect()
}

/// Active `config.toml` path for reading and persistence: the first existing
/// candidate in `paths.config_candidates`, else the primary candidate (index 0)
/// so first-time saves create the platform's standard file under `$HOME`.
pub fn active_config_path(paths: &RuntimePaths) -> Option<PathBuf> {
    paths
        .config_candidates
        .iter()
        .find(|path| path.exists())
        .or_else(|| paths.config_candidates.first())
        .cloned()
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    let val = std::env::var_os(name)?;
    (!val.is_empty()).then(|| PathBuf::from(val))
}

fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

fn macos_app_support(home: &Path) -> PathBuf {
    home.join("Library").join("Application Support").join("ior")
}

fn xdg_config_base(env: &PathEnv) -> Option<PathBuf> {
    env.xdg_config_home
        .clone()
        .or_else(|| env.home.as_ref().map(|h| h.join(".config")))
}

fn xdg_data_base(env: &PathEnv) -> Option<PathBuf> {
    env.xdg_data_home
        .clone()
        .or_else(|| env.home.as_ref().map(|h| h.join(".local").join("share")))
}

fn config_candidates(env: &PathEnv) -> Vec<PathBuf> {
    if let Some(dir) = &env.ior_config_dir {
        let mut out = vec![dir.join("config.toml")];
        // On macOS, passing the default Application Support dir still falls
        // back to XDG paths for users syncing one config across OSes; any
        // custom override (`IOR_CONFIG_DIR` or test temp dir) stays hermetic.
        if env.is_macos
            && env
                .home
                .as_ref()
                .is_some_and(|h| macos_app_support(h) == *dir)
        {
            if let Some(base) = xdg_config_base(env) {
                push_unique(&mut out, base.join("ior").join("config.toml"));
                push_unique(
                    &mut out,
                    base.join("fcitx5").join("ior").join("config.toml"),
                );
            }
        }
        return out;
    }
    let mut out = Vec::new();
    if env.is_macos {
        if let Some(home) = &env.home {
            push_unique(&mut out, macos_app_support(home).join("config.toml"));
        }
        if let Some(base) = xdg_config_base(env) {
            push_unique(&mut out, base.join("ior").join("config.toml"));
            push_unique(
                &mut out,
                base.join("fcitx5").join("ior").join("config.toml"),
            );
        }
    } else if let Some(base) = xdg_config_base(env) {
        push_unique(
            &mut out,
            base.join("fcitx5").join("ior").join("config.toml"),
        );
    }
    out
}

fn data_dirs(env: &PathEnv) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = &env.ior_data_dir {
        push_unique(&mut out, dir.clone());
    }
    if env.is_macos {
        if let Some(home) = &env.home {
            push_unique(&mut out, macos_app_support(home));
        }
        if let Some(base) = xdg_data_base(env) {
            push_unique(&mut out, base.join("ior"));
        }
        if let Some(bundle) = &env.bundle_data_dir {
            push_unique(&mut out, bundle.clone());
        }
    } else {
        if let Some(base) = xdg_data_base(env) {
            push_unique(&mut out, base.join("fcitx5").join("ior"));
        }
        if let Some(bundle) = &env.bundle_data_dir {
            push_unique(&mut out, bundle.clone());
        }
        push_unique(&mut out, PathBuf::from("/usr/share/fcitx5/ior"));
    }
    out
}

fn userdb_path(env: &PathEnv) -> Option<PathBuf> {
    data_file_path(env, "userdb.tsv")
}

fn lexicon_path(env: &PathEnv) -> Option<PathBuf> {
    data_file_path(env, "lexicon.tsv")
}

fn data_file_path(env: &PathEnv, filename: &str) -> Option<PathBuf> {
    if let Some(dir) = &env.ior_data_dir {
        return Some(dir.join(filename));
    }
    if env.is_macos {
        return env
            .home
            .as_ref()
            .map(|h| macos_app_support(h).join(filename));
    }
    xdg_data_base(env).map(|base| base.join("fcitx5").join("ior").join(filename))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_layout_preserves_legacy_fcitx5_xdg_paths() {
        let paths = resolve_from_env(&PathEnv {
            is_macos: false,
            xdg_config_home: Some(PathBuf::from("/xdg-cfg")),
            xdg_data_home: Some(PathBuf::from("/xdg-data")),
            home: Some(PathBuf::from("/home/u")),
            ..PathEnv::default()
        });
        assert_eq!(
            paths.config_candidates,
            vec![PathBuf::from("/xdg-cfg/fcitx5/ior/config.toml")]
        );
        assert_eq!(
            asset_paths(&paths, "core.ior"),
            vec![
                PathBuf::from("/xdg-data/fcitx5/ior/core.ior"),
                PathBuf::from("/usr/share/fcitx5/ior/core.ior"),
            ]
        );
        assert_eq!(
            paths.userdb_path,
            Some(PathBuf::from("/xdg-data/fcitx5/ior/userdb.tsv"))
        );
        assert_eq!(
            paths.lexicon_path,
            Some(PathBuf::from("/xdg-data/fcitx5/ior/lexicon.tsv"))
        );
    }

    #[test]
    fn macos_layout_prefers_app_support_with_xdg_and_bundle_fallbacks() {
        let paths = resolve_from_env(&PathEnv {
            is_macos: true,
            bundle_data_dir: Some(PathBuf::from(
                "/Library/Input Methods/ior.app/Contents/Resources",
            )),
            home: Some(PathBuf::from("/Users/u")),
            ..PathEnv::default()
        });
        assert_eq!(
            paths.config_candidates,
            vec![
                PathBuf::from("/Users/u/Library/Application Support/ior/config.toml"),
                PathBuf::from("/Users/u/.config/ior/config.toml"),
                PathBuf::from("/Users/u/.config/fcitx5/ior/config.toml"),
            ]
        );
        assert_eq!(
            asset_paths(&paths, "core.gram"),
            vec![
                PathBuf::from("/Users/u/Library/Application Support/ior/core.gram"),
                PathBuf::from("/Users/u/.local/share/ior/core.gram"),
                PathBuf::from("/Library/Input Methods/ior.app/Contents/Resources/core.gram"),
            ]
        );
        assert_eq!(
            paths.userdb_path,
            Some(PathBuf::from(
                "/Users/u/Library/Application Support/ior/userdb.tsv"
            ))
        );
        assert_eq!(
            paths.lexicon_path,
            Some(PathBuf::from(
                "/Users/u/Library/Application Support/ior/lexicon.tsv"
            ))
        );
    }

    #[test]
    fn explicit_overrides_win_on_both_platforms() {
        let paths = resolve_from_env(&PathEnv {
            is_macos: true,
            ior_config_dir: Some(PathBuf::from("/custom/cfg")),
            ior_data_dir: Some(PathBuf::from("/custom/data")),
            home: Some(PathBuf::from("/Users/u")),
            ..PathEnv::default()
        });
        assert_eq!(
            paths.config_candidates[0],
            PathBuf::from("/custom/cfg/config.toml")
        );
        assert_eq!(paths.data_dirs[0], PathBuf::from("/custom/data"));
        assert_eq!(
            paths.userdb_path,
            Some(PathBuf::from("/custom/data/userdb.tsv"))
        );
        assert_eq!(
            paths.lexicon_path,
            Some(PathBuf::from("/custom/data/lexicon.tsv"))
        );
        assert_eq!(
            active_config_path(&paths),
            Some(PathBuf::from("/custom/cfg/config.toml"))
        );
    }
}
