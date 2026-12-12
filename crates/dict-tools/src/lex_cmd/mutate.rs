//! Mutation and export executors for `dict-tools lex`.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use engine_core::annotator::{self, DEFAULT_ANNOTATION_LIMIT};
use engine_core::lexicon::{self, default_scope, Lexicon, LexiconEntry, DEFAULT_PRIORITY};
use engine_core::lexicon_import::{self, ImportOptions, ImportStrategy};
use engine_core::lexicon_store;

use crate::bundle::BundleError;

use super::{io_err, load_annotator, maybe_notify_reload, write_private_atomic, AddArgs, EditArgs};

pub(crate) fn exec_add<W: Write>(
    lex: &mut Lexicon,
    args: &AddArgs,
    dict_path: Option<&str>,
    stdin_override: Option<&str>,
    out: &mut W,
) -> Result<bool, BundleError> {
    if args.from_stdin {
        return exec_add_from_stdin(lex, args, dict_path, stdin_override, out);
    }
    let term = args
        .term
        .as_deref()
        .ok_or_else(|| BundleError::Format("missing term".into()))?;
    let mut pinyins = args.pinyins.clone();
    let mut auto_alts: Vec<String> = Vec::new();
    if pinyins.is_empty() {
        let ann = load_annotator(dict_path)?;
        let res = annotator::annotate_term(&ann, term, DEFAULT_ANNOTATION_LIMIT);
        if !res.unresolved.is_empty() {
            let chars: String = res.unresolved.iter().collect();
            return Err(BundleError::Format(format!(
                "cannot auto-annotate '{term}' (unresolved char(s): {chars}); pass --pinyin"
            )));
        }
        let Some(primary) = res.primary else {
            return Err(BundleError::Format(format!(
                "cannot auto-annotate '{term}'; pass --pinyin explicitly"
            )));
        };
        pinyins.push(primary);
        auto_alts = res.candidates.into_iter().skip(1).collect();
    }

    let entry = LexiconEntry {
        term: term.to_string(),
        pinyins,
        aliases: args.aliases.clone(),
        tags: args.tags.clone(),
        description: args.description.clone(),
        priority: args.priority.unwrap_or(DEFAULT_PRIORITY),
        pinned: args.pinned,
        always_llm: args.always_llm,
        scope: args.scope.unwrap_or_else(default_scope),
        enabled: true,
    };
    let inserted = lexicon::upsert(lex, entry).map_err(BundleError::Format)?;
    let saved = lexicon::get(lex, term).expect("just upserted");
    let verb = if inserted { "added" } else { "updated" };
    writeln!(
        out,
        "{verb}: {}  [{}]  prio={}{}",
        saved.term,
        saved.pinyins.join("|"),
        saved.priority,
        if saved.pinned { " [PIN]" } else { "" }
    )
    .map_err(io_err)?;
    if !auto_alts.is_empty() {
        writeln!(out, "  auto-pinyin alternatives: {}", auto_alts.join(" | ")).map_err(io_err)?;
    }
    Ok(true)
}

fn exec_add_from_stdin<W: Write>(
    lex: &mut Lexicon,
    args: &AddArgs,
    dict_path: Option<&str>,
    stdin_override: Option<&str>,
    out: &mut W,
) -> Result<bool, BundleError> {
    let owned;
    let raw = match stdin_override {
        Some(text) => text,
        None => {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| BundleError::Io(format!("cannot read stdin: {e}")))?;
            owned = buf;
            &owned
        }
    };
    let ann = load_annotator(dict_path)?;
    let import_opts = ImportOptions {
        strategy: ImportStrategy::Boost,
        default_tag: args.tags.first().cloned().unwrap_or_default(),
        default_priority: args.priority.unwrap_or(DEFAULT_PRIORITY),
        dry_run: false,
    };
    let report = lexicon_import::import_into_lexicon(lex, raw, Some(&ann), &import_opts);
    if args.pinned || args.always_llm || args.tags.len() > 1 {
        for item in &report.added {
            if let Some(mut entry) = lexicon::get(lex, &item.term).cloned() {
                entry.pinned |= args.pinned;
                entry.always_llm |= args.always_llm;
                for tag in &args.tags {
                    if !entry.tags.contains(tag) {
                        entry.tags.push(tag.clone());
                    }
                }
                let _ = lexicon::upsert(lex, entry);
            }
        }
    }
    writeln!(
        out,
        "stdin import: {} row(s), {} added, {} updated(boost), {} failed",
        report.total_rows,
        report.added.len(),
        report.conflicts.len(),
        report.failed.len()
    )
    .map_err(io_err)?;
    for f in report.failed.iter().take(10) {
        writeln!(out, "  ! line {}: {} ({})", f.line, f.reason, f.raw).map_err(io_err)?;
    }
    if report.added.is_empty() && report.conflicts.is_empty() && !report.failed.is_empty() {
        return Err(BundleError::Format(format!(
            "all {} stdin row(s) failed",
            report.failed.len()
        )));
    }
    Ok(!report.added.is_empty() || !report.conflicts.is_empty())
}

pub(crate) fn exec_edit<W: Write>(
    lex: &mut Lexicon,
    args: &EditArgs,
    dict_path: Option<&str>,
    out: &mut W,
) -> Result<(), BundleError> {
    let mut entry = lexicon::get(lex, &args.term)
        .cloned()
        .ok_or_else(|| BundleError::Format(format!("lexicon entry '{}' not found", args.term)))?;
    let renamed = args.rename.is_some();
    if let Some(new_term) = &args.rename {
        entry.term = new_term.clone();
    }
    if let Some(pinyins) = &args.pinyins {
        entry.pinyins = pinyins.clone();
    } else if renamed {
        // Re-annotate on rename only when caller explicitly cleared pinyins is not set:
        // preserve existing pinyins unless empty.
        if entry.pinyins.is_empty() {
            let ann = load_annotator(dict_path)?;
            if let Some(primary) = annotator::annotate_term(&ann, &entry.term, 1).primary {
                entry.pinyins.push(primary);
            }
        }
    }
    if let Some(aliases) = &args.aliases {
        entry.aliases = aliases.clone();
    }
    for alias in &args.add_aliases {
        if !entry.aliases.contains(alias) {
            entry.aliases.push(alias.clone());
        }
    }
    for rm in &args.remove_aliases {
        entry.aliases.retain(|a| a != rm);
    }
    if let Some(tags) = &args.tags {
        entry.tags = tags.clone();
    }
    if let Some(desc) = &args.description {
        entry.description = desc.clone();
    }
    if let Some(prio) = args.priority {
        entry.priority = prio;
    }
    if let Some(pinned) = args.pinned {
        entry.pinned = pinned;
    }
    if let Some(enabled) = args.enabled {
        entry.enabled = enabled;
    }
    if let Some(always_llm) = args.always_llm {
        entry.always_llm = always_llm;
    }
    lexicon::update_entry(lex, &args.term, entry.clone()).map_err(BundleError::Format)?;
    let saved = lexicon::get(lex, &entry.term).expect("just updated");
    writeln!(
        out,
        "edited: {} -> {}  [{}]  prio={}",
        args.term,
        saved.term,
        saved.pinyins.join("|"),
        saved.priority
    )
    .map_err(io_err)
}

pub(crate) fn exec_remove<W: Write>(
    lex: &mut Lexicon,
    term: &str,
    out: &mut W,
) -> Result<(), BundleError> {
    if !lexicon::remove(lex, term) {
        return Err(BundleError::Format(format!(
            "lexicon entry '{}' not found",
            term.trim()
        )));
    }
    writeln!(out, "removed: {}", term.trim()).map_err(io_err)
}

pub(crate) fn exec_set_enabled<W: Write>(
    lex: &mut Lexicon,
    term: &str,
    enabled: bool,
    out: &mut W,
) -> Result<(), BundleError> {
    if !lexicon::set_enabled(lex, term, enabled) {
        return Err(BundleError::Format(format!(
            "lexicon entry '{}' not found",
            term.trim()
        )));
    }
    let state = if enabled { "enabled" } else { "disabled" };
    writeln!(out, "{state}: {}", term.trim()).map_err(io_err)
}

pub(crate) fn exec_export<W: Write>(
    lex: &Lexicon,
    output: &str,
    out: &mut W,
) -> Result<(), BundleError> {
    let bytes = lexicon_store::to_tsv(lex);
    if output == "-" {
        out.write_all(&bytes).map_err(io_err)?;
        return Ok(());
    }
    if let Some(parent) = Path::new(output)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|e| {
            BundleError::Io(format!("cannot create dir '{}': {e}", parent.display()))
        })?;
    }
    fs::write(output, &bytes)
        .map_err(|e| BundleError::Io(format!("cannot write '{output}': {e}")))?;
    writeln!(
        out,
        "exported {output}: {} entry(ies), {} bytes",
        lexicon::len(lex),
        bytes.len()
    )
    .map_err(io_err)
}

pub(crate) fn persist_and_reload(
    path: &Path,
    lex: &Lexicon,
    no_reload: bool,
) -> Result<(), BundleError> {
    let bytes = lexicon_store::to_tsv(lex);
    write_private_atomic(path, &bytes)
        .map_err(|e| BundleError::Io(format!("cannot write '{}': {e}", path.display())))?;
    maybe_notify_reload(no_reload);
    Ok(())
}
