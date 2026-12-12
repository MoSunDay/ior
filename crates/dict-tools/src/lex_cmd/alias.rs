//! `dict-tools lex alias <term> <misheard> [--desc TEXT] [--tag t1,t2]`
//!
//! One-command voice feedback loop (`05-4`): registers a misheard phrase as an
//! explicit ASR/LLM alias on `<term>` (auto-creating & auto-annotating `<term>`
//! when needed) and triggers live reload.

use std::io::Write;
use std::path::Path;

use engine_core::annotator;
use engine_core::lexicon::{self, Lexicon, MisheardOutcome};

use crate::bundle::BundleError;

use super::{io_err, load_annotator, mutate, LexAction, LexCliOptions};

/// Parsed `lex alias` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasArgs {
    pub term: String,
    pub misheard: String,
    pub description: String,
    pub tags: Vec<String>,
}

/// Parses `lex alias <term> <misheard> [--desc TEXT] [--tag t1,t2]`.
pub(crate) fn parse_alias(args: &[String]) -> Result<LexAction, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut description = String::new();
    let mut tags: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--desc" | "-d" => {
                description = args
                    .get(i + 1)
                    .ok_or_else(|| "--desc requires a value".to_string())?
                    .clone();
                i += 2;
            }
            "--tag" | "-t" => {
                let raw = args
                    .get(i + 1)
                    .ok_or_else(|| "--tag requires a value".to_string())?;
                tags.extend(
                    raw.split([',', '|'])
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
                i += 2;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex alias`"));
            }
            other => {
                positional.push(other.to_string());
                i += 1;
            }
        }
    }
    if positional.len() != 2 {
        return Err(
            "expected `dict-tools lex alias <term> <misheard> [--desc TEXT] [--tag TAG]`"
                .to_string(),
        );
    }
    Ok(LexAction::Alias(AliasArgs {
        term: positional[0].clone(),
        misheard: positional[1].clone(),
        description,
        tags,
    }))
}

/// Runs `lex alias`: creates or updates `<term>` with `<misheard>`, persists
/// atomically (`0600`), and signals live reload when modified.
pub(crate) fn exec_alias<W: Write>(
    lex_path: &Path,
    lex: &mut Lexicon,
    cli: &LexCliOptions,
    args: &AliasArgs,
    out: &mut W,
) -> Result<(), BundleError> {
    let needs_pinyins = lexicon::get(lex, &args.term).is_none_or(|e| e.pinyins.is_empty());
    let default_pinyins = if needs_pinyins {
        let ann = load_annotator(cli.dict_path.as_deref())?;
        annotator::annotate_term(&ann, &args.term, 1)
            .primary
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };

    let outcome = lexicon::register_misheard(
        lex,
        &args.term,
        &args.misheard,
        default_pinyins,
        &args.description,
        &args.tags,
    )
    .map_err(BundleError::Format)?;

    let saved = lexicon::get(lex, &args.term).expect("registered entry exists");
    match outcome {
        MisheardOutcome::CreatedEntry => {
            mutate::persist_and_reload(lex_path, lex, cli.no_reload)?;
            writeln!(
                out,
                "added: {}  [{}]  alias={} (pinyin + voice active)",
                saved.term,
                saved.pinyins.join("|"),
                saved.aliases.join("|")
            )
            .map_err(io_err)?;
        }
        MisheardOutcome::UpdatedEntry => {
            mutate::persist_and_reload(lex_path, lex, cli.no_reload)?;
            writeln!(
                out,
                "aliased: {} += {}  (aliases: {})",
                saved.term,
                args.misheard.trim(),
                saved.aliases.join("|")
            )
            .map_err(io_err)?;
        }
        MisheardOutcome::Unchanged => {
            writeln!(
                out,
                "unchanged: {} already maps alias '{}'",
                saved.term,
                args.misheard.trim()
            )
            .map_err(io_err)?;
        }
    }
    Ok(())
}
