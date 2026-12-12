//! `dict-tools lex recommend` — surfaces high-frequency self-learned unlogged
//! phrases from `userdb.tsv` and optionally promotes them into `lexicon.tsv`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use engine_core::dict::Dictionary;
use engine_core::lexicon::{self, default_scope, Lexicon, LexiconEntry, DEFAULT_PRIORITY};
use engine_core::user_dict::{self, DEFAULT_PROMOTE_MIN_FREQ};

use crate::bundle::BundleError;
use crate::format;
use crate::import_cmd::default_user_data_dir;

use super::{io_err, mutate, LexAction, LexCliOptions, RecommendArgs};

/// Parses `lex recommend [--min-freq N] [--userdb <path>] [--promote]`.
pub(crate) fn parse_recommend(args: &[String]) -> Result<LexAction, String> {
    let mut min_freq = DEFAULT_PROMOTE_MIN_FREQ;
    let mut userdb_path: Option<String> = None;
    let mut promote = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--min-freq" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| "--min-freq requires a value".to_string())?;
                min_freq = raw
                    .parse()
                    .map_err(|_| format!("invalid --min-freq '{raw}'"))?;
                i += 2;
            }
            "--userdb" => {
                userdb_path = Some(
                    args.get(i + 1)
                        .ok_or_else(|| "--userdb requires a path".to_string())?
                        .clone(),
                );
                i += 2;
            }
            "--promote" => {
                promote = true;
                i += 1;
            }
            other => return Err(format!("unknown argument '{other}' for `lex recommend`")),
        }
    }
    Ok(LexAction::Recommend(RecommendArgs {
        min_freq,
        userdb_path,
        promote,
    }))
}

/// Runs `lex recommend`, listing high-frequency self-learned candidates and
/// optionally promoting them into `lex` (persisted atomically + live reload).
pub(crate) fn exec_recommend<W: Write>(
    lex_path: &Path,
    lex: &mut Lexicon,
    cli: &LexCliOptions,
    args: &RecommendArgs,
    out: &mut W,
) -> Result<(), BundleError> {
    let userdb = load_userdb(lex_path, args.userdb_path.as_deref())?;
    let dict = load_dictionary(cli.dict_path.as_deref())?;
    let recs = user_dict::recommend_promotions(&userdb, &dict, lex, args.min_freq);
    if recs.is_empty() {
        writeln!(
            out,
            "(no high-frequency unlogged words with freq >= {})",
            args.min_freq.max(1)
        )
        .map_err(io_err)?;
        return Ok(());
    }
    for rec in &recs {
        writeln!(out, "  {}  [{}]  freq={}", rec.term, rec.pinyin, rec.freq).map_err(io_err)?;
    }
    if args.promote {
        let mut promoted = 0usize;
        for rec in &recs {
            let entry = LexiconEntry {
                term: rec.term.clone(),
                pinyins: vec![rec.pinyin.clone()],
                aliases: Vec::new(),
                tags: vec!["auto-promoted".to_string()],
                description: String::new(),
                priority: DEFAULT_PRIORITY,
                pinned: false,
                always_llm: false,
                scope: default_scope(),
                enabled: true,
            };
            if lexicon::upsert(lex, entry).is_ok() {
                promoted += 1;
            }
        }
        mutate::persist_and_reload(lex_path, lex, cli.no_reload)?;
        writeln!(
            out,
            "promoted {promoted} word(s) into personal lexicon (pinyin + voice)"
        )
        .map_err(io_err)?;
    } else {
        writeln!(
            out,
            "--- {} recommendation(s) (pass --promote to add to personal lexicon) ---",
            recs.len()
        )
        .map_err(io_err)?;
    }
    Ok(())
}

fn load_userdb(
    lex_path: &Path,
    explicit: Option<&str>,
) -> Result<user_dict::UserDict, BundleError> {
    let path = match explicit {
        Some(p) => PathBuf::from(p),
        None => lex_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|d| d.join("userdb.tsv"))
            .or_else(|| default_user_data_dir().map(|d| d.join("userdb.tsv")))
            .unwrap_or_else(|| PathBuf::from("userdb.tsv")),
    };
    if !path.exists() {
        return Ok(user_dict::new());
    }
    let bytes = fs::read(&path)
        .map_err(|e| BundleError::Io(format!("cannot read '{}': {e}", path.display())))?;
    user_dict::from_snapshot(&bytes)
        .map_err(|e| BundleError::Format(format!("{}: {e}", path.display())))
}

fn load_dictionary(explicit: Option<&str>) -> Result<Dictionary, BundleError> {
    if let Some(p) = explicit {
        let bytes = fs::read(p).map_err(|e| BundleError::Io(format!("cannot read '{p}': {e}")))?;
        return if bytes.starts_with(format::MAGIC) {
            Dictionary::from_ior_bytes(&bytes).map_err(|e| BundleError::Format(format!("{p}: {e}")))
        } else {
            let text = String::from_utf8(bytes)
                .map_err(|e| BundleError::Format(format!("{p}: invalid UTF-8: {e}")))?;
            Dictionary::from_tsv(&text).map_err(|e| BundleError::Format(format!("{p}: {e}")))
        };
    }
    for cand in [
        PathBuf::from("data/dicts/core.ior"),
        default_user_data_dir()
            .map(|d| d.join("core.ior"))
            .unwrap_or_default(),
        PathBuf::from("/usr/share/fcitx5/ior/core.ior"),
    ] {
        if let Ok(bytes) = fs::read(&cand) {
            if let Ok(dict) = Dictionary::from_ior_bytes(&bytes) {
                return Ok(dict);
            }
        }
    }
    Ok(Dictionary::builtin())
}
