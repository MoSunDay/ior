//! Argument parser for `dict-tools lex <action> [args]`.

use engine_core::lexicon::LexiconScope;
use engine_core::lexicon_import::{ImportOptions, ImportStrategy};

use super::{AddArgs, EditArgs, LexAction, LexCliOptions};

/// Parses arguments following the `lex` subcommand.
pub fn parse_lex(args: &[String]) -> Result<LexCliOptions, String> {
    let mut lexicon_path: Option<String> = None;
    let mut dict_path: Option<String> = None;
    let mut no_reload = false;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--lexicon" => {
                lexicon_path = Some(next_arg(args, i, "--lexicon")?.clone());
                i += 2;
            }
            "--dict" => {
                dict_path = Some(next_arg(args, i, "--dict")?.clone());
                i += 2;
            }
            "--no-reload" => {
                no_reload = true;
                i += 1;
            }
            _ => {
                rest.push(args[i].clone());
                i += 1;
            }
        }
    }
    let Some(sub) = rest.first().map(String::as_str) else {
        return Ok(LexCliOptions {
            lexicon_path,
            dict_path,
            no_reload,
            action: LexAction::Help,
        });
    };
    let tail = &rest[1..];
    let action = match sub {
        "-h" | "--help" | "help" => LexAction::Help,
        "add" | "upsert" => LexAction::Add(parse_add(tail)?),
        "edit" | "update" => LexAction::Edit(parse_edit(tail)?),
        "rm" | "remove" | "del" => LexAction::Remove {
            term: one_term(tail, "lex rm <term>")?,
        },
        "enable" => LexAction::SetEnabled {
            term: one_term(tail, "lex enable <term>")?,
            enabled: true,
        },
        "disable" => LexAction::SetEnabled {
            term: one_term(tail, "lex disable <term>")?,
            enabled: false,
        },
        "list" | "ls" => parse_list(tail)?,
        "search" | "find" => parse_search(tail)?,
        "show" | "info" => LexAction::Show {
            term: one_term(tail, "lex show <term>")?,
        },
        "stats" => {
            if !tail.is_empty() {
                return Err(format!("unexpected argument '{}': lex stats", tail[0]));
            }
            LexAction::Stats
        }
        "import" => parse_lex_import(tail)?,
        "export" => LexAction::Export {
            output: one_term(tail, "lex export <out_file|->")?,
        },
        "alias" | "fix-voice" => super::alias::parse_alias(tail)?,
        "merge" => super::sync::parse_merge(tail)?,
        "backup" => super::sync::parse_backup(tail)?,
        "restore" => super::sync::parse_restore(tail)?,
        "recommend" | "rec" => super::recommend::parse_recommend(tail)?,
        other => return Err(format!("unknown lex action '{other}' (try `lex --help`)")),
    };
    Ok(LexCliOptions {
        lexicon_path,
        dict_path,
        no_reload,
        action,
    })
}

fn parse_add(args: &[String]) -> Result<AddArgs, String> {
    let mut out = AddArgs::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pinyin" | "-p" => {
                out.pinyins
                    .extend(split_list(next_arg(args, i, "--pinyin")?));
                i += 2;
            }
            "--alias" | "-a" => {
                out.aliases
                    .extend(split_list(next_arg(args, i, "--alias")?));
                i += 2;
            }
            "--tag" | "-t" => {
                out.tags.extend(split_list(next_arg(args, i, "--tag")?));
                i += 2;
            }
            "--desc" | "-d" => {
                out.description = next_arg(args, i, "--desc")?.clone();
                i += 2;
            }
            "--priority" => {
                let raw = next_arg(args, i, "--priority")?;
                out.priority = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --priority '{raw}'"))?,
                );
                i += 2;
            }
            "--pin" => {
                out.pinned = true;
                i += 1;
            }
            "--always-llm" => {
                out.always_llm = true;
                i += 1;
            }
            "--scope" => {
                out.scope = Some(parse_scope(next_arg(args, i, "--scope")?)?);
                i += 2;
            }
            "--from-stdin" => {
                out.from_stdin = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex add`"));
            }
            other => {
                if out.term.replace(other.to_string()).is_some() {
                    return Err(format!("unexpected extra term '{other}' for `lex add`"));
                }
                i += 1;
            }
        }
    }
    if !out.from_stdin && out.term.is_none() {
        return Err("expected `lex add <term> ...` or `lex add --from-stdin`".to_string());
    }
    Ok(out)
}

fn parse_edit(args: &[String]) -> Result<EditArgs, String> {
    let mut out = EditArgs::default();
    let mut term: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rename" => {
                out.rename = Some(next_arg(args, i, "--rename")?.clone());
                i += 2;
            }
            "--pinyin" | "-p" => {
                out.pinyins = Some(split_list(next_arg(args, i, "--pinyin")?));
                i += 2;
            }
            "--alias" | "-a" => {
                out.aliases = Some(split_list(next_arg(args, i, "--alias")?));
                i += 2;
            }
            "--add-alias" => {
                out.add_aliases
                    .extend(split_list(next_arg(args, i, "--add-alias")?));
                i += 2;
            }
            "--rm-alias" => {
                out.remove_aliases
                    .extend(split_list(next_arg(args, i, "--rm-alias")?));
                i += 2;
            }
            "--tag" | "-t" => {
                out.tags = Some(split_list(next_arg(args, i, "--tag")?));
                i += 2;
            }
            "--desc" | "-d" => {
                out.description = Some(next_arg(args, i, "--desc")?.clone());
                i += 2;
            }
            "--priority" => {
                let raw = next_arg(args, i, "--priority")?;
                out.priority = Some(
                    raw.parse()
                        .map_err(|_| format!("invalid --priority '{raw}'"))?,
                );
                i += 2;
            }
            "--pin" => {
                out.pinned = Some(true);
                i += 1;
            }
            "--unpin" => {
                out.pinned = Some(false);
                i += 1;
            }
            "--enable" => {
                out.enabled = Some(true);
                i += 1;
            }
            "--disable" => {
                out.enabled = Some(false);
                i += 1;
            }
            "--always-llm" => {
                out.always_llm = Some(true);
                i += 1;
            }
            "--no-always-llm" => {
                out.always_llm = Some(false);
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex edit`"));
            }
            other => {
                if term.replace(other.to_string()).is_some() {
                    return Err(format!(
                        "unexpected extra argument '{other}' for `lex edit`"
                    ));
                }
                i += 1;
            }
        }
    }
    out.term = term.ok_or_else(|| "expected `lex edit <term> [flags]`".to_string())?;
    Ok(out)
}

fn parse_list(args: &[String]) -> Result<LexAction, String> {
    let mut tag = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tag" | "-t" => {
                tag = Some(next_arg(args, i, "--tag")?.clone());
                i += 2;
            }
            other => return Err(format!("unknown argument '{other}' for `lex list`")),
        }
    }
    Ok(LexAction::List { tag })
}

fn parse_search(args: &[String]) -> Result<LexAction, String> {
    let mut query: Option<String> = None;
    let mut tag = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tag" | "-t" => {
                tag = Some(next_arg(args, i, "--tag")?.clone());
                i += 2;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex search`"));
            }
            other => {
                if query.replace(other.to_string()).is_some() {
                    return Err(format!(
                        "unexpected extra argument '{other}' for `lex search`"
                    ));
                }
                i += 1;
            }
        }
    }
    let query = query.ok_or_else(|| "expected `lex search <query> [--tag TAG]`".to_string())?;
    Ok(LexAction::Search { query, tag })
}

fn parse_lex_import(args: &[String]) -> Result<LexAction, String> {
    let mut file: Option<String> = None;
    let mut options = ImportOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--strategy" => {
                options.strategy = ImportStrategy::parse(next_arg(args, i, "--strategy")?)?;
                i += 2;
            }
            "--tag" | "-t" => {
                options.default_tag = next_arg(args, i, "--tag")?.clone();
                i += 2;
            }
            "--priority" => {
                let raw = next_arg(args, i, "--priority")?;
                options.default_priority = raw
                    .parse()
                    .map_err(|_| format!("invalid --priority '{raw}'"))?;
                i += 2;
            }
            "--dry-run" => {
                options.dry_run = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `lex import`"));
            }
            other => {
                if file.replace(other.to_string()).is_some() {
                    return Err(format!(
                        "unexpected extra argument '{other}' for `lex import`"
                    ));
                }
                i += 1;
            }
        }
    }
    let file = file.ok_or_else(|| "expected `lex import <file>`".to_string())?;
    Ok(LexAction::Import { file, options })
}

fn one_term(args: &[String], usage: &str) -> Result<String, String> {
    match args {
        [only] if !only.starts_with('-') || only == "-" => Ok(only.clone()),
        _ => Err(format!("expected: dict-tools {usage}")),
    }
}

fn next_arg<'a>(args: &'a [String], idx: usize, flag: &str) -> Result<&'a String, String> {
    args.get(idx + 1)
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '|'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_scope(raw: &str) -> Result<LexiconScope, String> {
    let mut scope = LexiconScope {
        pinyin: false,
        voice_asr: false,
        voice_llm: false,
    };
    let parts = split_list(raw);
    if parts.is_empty() {
        return Err("--scope must list at least one of: pinyin, voice_asr, voice_llm".to_string());
    }
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "pinyin" => scope.pinyin = true,
            "voice_asr" | "asr" => scope.voice_asr = true,
            "voice_llm" | "llm" => scope.voice_llm = true,
            "all" => {
                scope.pinyin = true;
                scope.voice_asr = true;
                scope.voice_llm = true;
            }
            other => {
                return Err(format!(
                    "unknown scope '{other}' (expected pinyin, voice_asr, voice_llm)"
                ))
            }
        }
    }
    Ok(scope)
}
