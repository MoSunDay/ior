//! `dict-tools lex merge` / `backup` / `restore` (`06-3` cross-device sync &
//! secret-free backup/restore CLI).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use engine_core::lexicon::{self, Lexicon, MergePolicy};
use engine_core::lexicon_store;
use engine_core::user_dict;

use crate::bundle::BundleError;
use crate::import_cmd::{default_user_data_dir, load_existing_lexicon};

use super::{backup, io_err, mutate, write_private_atomic, LexAction, LexCliOptions};

/// Parsed `lex merge` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeArgs {
    pub remote_path: String,
    pub base_path: Option<String>,
    pub policy: MergePolicy,
    pub dry_run: bool,
}

/// Parsed `lex backup` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupArgs {
    pub output_path: String,
    pub userdb_path: Option<String>,
    pub config_path: Option<String>,
    pub include_config: bool,
}

/// Parsed `lex restore` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreArgs {
    pub backup_path: String,
    pub replace: bool,
    pub policy: MergePolicy,
    pub userdb_path: Option<String>,
    pub restore_config_path: Option<String>,
    pub dry_run: bool,
}

/// Parses `lex merge <remote.tsv> [--base <base.tsv>] [--policy union|local|remote] [--dry-run]`.
pub(crate) fn parse_merge(args: &[String]) -> Result<LexAction, String> {
    let mut remote_path: Option<String> = None;
    let mut base_path: Option<String> = None;
    let mut policy = MergePolicy::Union;
    let mut dry_run = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--base" => {
                base_path = Some(next_val(args, i, "--base")?);
                i += 2;
            }
            "--policy" => {
                policy = MergePolicy::parse(&next_val(args, i, "--policy")?)?;
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex merge`"));
            }
            other => {
                if remote_path.replace(other.to_string()).is_some() {
                    return Err(format!("unexpected extra arg '{other}' for `lex merge`"));
                }
                i += 1;
            }
        }
    }
    let remote_path = remote_path.ok_or_else(|| {
        "expected `dict-tools lex merge <remote.tsv> [--base <base.tsv>]`".to_string()
    })?;
    Ok(LexAction::Merge(MergeArgs {
        remote_path,
        base_path,
        policy,
        dry_run,
    }))
}

/// Parses `lex backup <out_file> [--userdb PATH] [--config PATH] [--include-config]`.
pub(crate) fn parse_backup(args: &[String]) -> Result<LexAction, String> {
    let mut output_path: Option<String> = None;
    let mut userdb_path: Option<String> = None;
    let mut config_path: Option<String> = None;
    let mut include_config = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--userdb" => {
                userdb_path = Some(next_val(args, i, "--userdb")?);
                i += 2;
            }
            "--config" => {
                config_path = Some(next_val(args, i, "--config")?);
                include_config = true;
                i += 2;
            }
            "--include-config" => {
                include_config = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex backup`"));
            }
            other => {
                if output_path.replace(other.to_string()).is_some() {
                    return Err(format!("unexpected extra arg '{other}' for `lex backup`"));
                }
                i += 1;
            }
        }
    }
    let output_path =
        output_path.ok_or_else(|| "expected `dict-tools lex backup <out_file>`".to_string())?;
    Ok(LexAction::Backup(BackupArgs {
        output_path,
        userdb_path,
        config_path,
        include_config,
    }))
}

/// Parses `lex restore <backup_file> [--merge|--replace] [--policy P] [--userdb PATH] [--restore-config PATH] [--dry-run]`.
pub(crate) fn parse_restore(args: &[String]) -> Result<LexAction, String> {
    let mut backup_path: Option<String> = None;
    let mut replace = false;
    let mut policy = MergePolicy::Union;
    let mut userdb_path: Option<String> = None;
    let mut restore_config_path: Option<String> = None;
    let mut dry_run = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--merge" => {
                replace = false;
                i += 1;
            }
            "--replace" => {
                replace = true;
                i += 1;
            }
            "--policy" => {
                policy = MergePolicy::parse(&next_val(args, i, "--policy")?)?;
                i += 2;
            }
            "--userdb" => {
                userdb_path = Some(next_val(args, i, "--userdb")?);
                i += 2;
            }
            "--restore-config" => {
                restore_config_path = Some(next_val(args, i, "--restore-config")?);
                i += 2;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex restore`"));
            }
            other => {
                if backup_path.replace(other.to_string()).is_some() {
                    return Err(format!("unexpected extra arg '{other}' for `lex restore`"));
                }
                i += 1;
            }
        }
    }
    let backup_path =
        backup_path.ok_or_else(|| "expected `dict-tools lex restore <backup_file>`".to_string())?;
    Ok(LexAction::Restore(RestoreArgs {
        backup_path,
        replace,
        policy,
        userdb_path,
        restore_config_path,
        dry_run,
    }))
}

pub(crate) fn exec_merge<W: Write>(
    lex_path: &Path,
    local: &mut Lexicon,
    cli: &LexCliOptions,
    args: &MergeArgs,
    out: &mut W,
) -> Result<(), BundleError> {
    let remote = load_existing_lexicon(Path::new(&args.remote_path))?;
    let base = match args.base_path.as_deref() {
        Some(p) => Some(load_existing_lexicon(Path::new(p))?),
        None => None,
    };
    let res = lexicon::merge_three_way(base.as_ref(), local, &remote, args.policy);
    writeln!(
        out,
        "merge ({}): +{} added, ~{} updated, -{} deleted, {} conflict(s){}",
        if base.is_some() { "3-way" } else { "2-way" },
        res.added_from_remote.len(),
        res.updated.len(),
        res.deleted_propagated.len(),
        res.conflicts.len(),
        if args.dry_run { " [dry-run]" } else { "" }
    )
    .map_err(io_err)?;
    for c in &res.conflicts {
        writeln!(out, "  conflict [{}]: {}", c.term, c.detail).map_err(io_err)?;
    }
    if !args.dry_run {
        *local = res.merged;
        mutate::persist_and_reload(lex_path, local, cli.no_reload)?;
    }
    Ok(())
}

pub(crate) fn exec_backup<W: Write>(
    lex_path: &Path,
    lex: &Lexicon,
    args: &BackupArgs,
    out: &mut W,
) -> Result<(), BundleError> {
    let lex_bytes = lexicon_store::to_tsv(lex);
    let mut sections: Vec<(&str, Vec<u8>)> = vec![("lexicon.tsv", lex_bytes)];

    let userdb_file = resolve_sibling(lex_path, args.userdb_path.as_deref(), "userdb.tsv");
    let mut userdb_included = false;
    if userdb_file.exists() {
        let raw = fs::read(&userdb_file)
            .map_err(|e| BundleError::Io(format!("read {}: {e}", userdb_file.display())))?;
        let parsed = user_dict::from_snapshot(&raw)
            .map_err(|e| BundleError::Format(format!("{}: {e}", userdb_file.display())))?;
        sections.push(("userdb.tsv", user_dict::to_snapshot(&parsed)));
        userdb_included = true;
    }

    let mut cfg_included = false;
    if args.include_config {
        if let Some(cfg_file) = resolve_config_path(args.config_path.as_deref()) {
            if cfg_file.exists() {
                let raw = fs::read_to_string(&cfg_file)
                    .map_err(|e| BundleError::Io(format!("read {}: {e}", cfg_file.display())))?;
                let safe = backup::sanitize_config_for_backup(&raw);
                sections.push(("config.sanitized.toml", safe.into_bytes()));
                cfg_included = true;
            }
        }
    }

    let refs: Vec<(&str, &[u8])> = sections.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let bundle = backup::serialize_bundle(&refs);
    write_private_atomic(Path::new(&args.output_path), &bundle).map_err(BundleError::Io)?;
    writeln!(
        out,
        "backup saved (0600): {} (lexicon={} entries, userdb={}, config_template={})",
        args.output_path,
        lexicon::len(lex),
        if userdb_included { "yes" } else { "no" },
        if cfg_included {
            "sanitized (secrets stripped)"
        } else {
            "no"
        }
    )
    .map_err(io_err)?;
    Ok(())
}

pub(crate) fn exec_restore<W: Write>(
    lex_path: &Path,
    local: &mut Lexicon,
    cli: &LexCliOptions,
    args: &RestoreArgs,
    out: &mut W,
) -> Result<(), BundleError> {
    let raw = fs::read(&args.backup_path)
        .map_err(|e| BundleError::Io(format!("read {}: {e}", args.backup_path)))?;
    let files = backup::parse_bundle(&raw).map_err(BundleError::Format)?;

    let mut lex_done = false;
    let mut userdb_done = false;
    let mut cfg_written = false;

    for (name, bytes) in files {
        match name.as_str() {
            "lexicon.tsv" => {
                let incoming = lexicon_store::from_tsv(&bytes).map_err(BundleError::Format)?;
                let next = if args.replace {
                    incoming
                } else {
                    lexicon::merge_two_way(local, &incoming, args.policy).merged
                };
                if !args.dry_run {
                    *local = next;
                    mutate::persist_and_reload(lex_path, local, cli.no_reload)?;
                }
                lex_done = true;
            }
            "userdb.tsv" => {
                let incoming = user_dict::from_snapshot(&bytes).map_err(BundleError::Format)?;
                let dest = resolve_sibling(lex_path, args.userdb_path.as_deref(), "userdb.tsv");
                let next = if args.replace || !dest.exists() {
                    incoming
                } else {
                    let existing = fs::read(&dest)
                        .ok()
                        .and_then(|b| user_dict::from_snapshot(&b).ok())
                        .unwrap_or_default();
                    backup::merge_userdb(&existing, &incoming)
                };
                if !args.dry_run {
                    write_private_atomic(&dest, &user_dict::to_snapshot(&next))
                        .map_err(BundleError::Io)?;
                }
                userdb_done = true;
            }
            "config.sanitized.toml" => {
                if let Some(dest) = args.restore_config_path.as_deref() {
                    if !args.dry_run {
                        write_private_atomic(Path::new(dest), &bytes).map_err(BundleError::Io)?;
                    }
                    cfg_written = true;
                }
            }
            _ => {}
        }
    }

    writeln!(
        out,
        "restore ({}): lexicon={}, userdb={}, config_template={}{}",
        if args.replace { "replace" } else { "merge" },
        if lex_done { "ok" } else { "missing" },
        if userdb_done { "ok" } else { "skipped" },
        if cfg_written {
            "written"
        } else {
            "preserved live config"
        },
        if args.dry_run { " [dry-run]" } else { "" }
    )
    .map_err(io_err)?;
    Ok(())
}

fn next_val(args: &[String], idx: usize, flag: &str) -> Result<String, String> {
    args.get(idx + 1)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn resolve_sibling(lex_path: &Path, explicit: Option<&str>, name: &str) -> PathBuf {
    match explicit {
        Some(p) => PathBuf::from(p),
        None => lex_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|d| d.join(name))
            .or_else(|| default_user_data_dir().map(|d| d.join(name)))
            .unwrap_or_else(|| PathBuf::from(name)),
    }
}

fn resolve_config_path(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(PathBuf::from(p));
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return Some(
                PathBuf::from(xdg)
                    .join("fcitx5")
                    .join("ior")
                    .join("config.toml"),
            );
        }
    }
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join(".config")
            .join("fcitx5")
            .join("ior")
            .join("config.toml")
    })
}
