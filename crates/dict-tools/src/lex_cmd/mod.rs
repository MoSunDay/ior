//! `dict-tools lex` — ergonomic terminal CLI for inspecting, adding, editing,
//! toggling, removing, searching, importing, and exporting personal vocabulary
//! (`lexicon.tsv`) with automatic offline pinyin annotation (`01-2`) and live
//! input-method hot-reload notification.

mod alias;
mod backup;
mod mutate;
pub(crate) mod parse;
mod recommend;
mod sync;

use std::io::Write;
use std::process::Command as ProcessCommand;

use engine_core::lexicon::{self, Lexicon, LexiconEntry, LexiconScope};
use engine_core::lexicon_import::ImportOptions;

use crate::bundle::BundleError;
use crate::import_cmd::{
    self, load_existing_lexicon, resolve_lexicon_path, run_import, ImportCliOptions,
};

pub use alias::AliasArgs;
pub use parse::parse_lex;
pub use sync::{BackupArgs, MergeArgs, RestoreArgs};

/// Usage text for `dict-tools lex --help`.
pub const LEX_USAGE: &str = "\
ior personal lexicon CLI (`dict-tools lex` / `ior-lex`)

USAGE:
    dict-tools lex <ACTION> [ARGS] [--lexicon <path>] [--dict <core.ior>] [--no-reload]

ACTIONS:
    add <term> [--pinyin p1,p2] [--alias a,b] [--desc TEXT] [--tag t1,t2]
               [--priority N] [--pin] [--always-llm] [--scope s1,s2]
               [--from-stdin]
    edit <term> [--rename NEW] [--pinyin p1,p2] [--alias a,b] [--add-alias A]
                [--rm-alias A] [--desc TEXT] [--tag t1,t2] [--priority N]
                [--pin|--unpin] [--enable|--disable] [--always-llm|--no-always-llm]
    rm <term>                       remove an entry
    enable <term>                   enable an entry
    disable <term>                  disable an entry without deleting it
    list [--tag TAG]                list supplemented entries
    search <query> [--tag TAG]      search term/pinyin/alias/tag/description
    show <term>                     inspect all fields of one entry
    stats                           show lexicon counts and tag summary
    import <file> [--strategy skip|overwrite|boost] [--tag TAG]
                  [--priority N] [--dry-run]
    export <out_file|->             export lexicon TSV (or stdout with '-')
    alias <term> <misheard> [--desc TEXT] [--tag TAG]
                                    register voice misheard alias (creates term if new)
    merge <remote.tsv> [--base B] [--policy union|local|remote] [--dry-run]
                                    2-way / 3-way semantic merge across devices
    backup <out_file> [--include-config] [--config PATH] [--userdb PATH]
                                    create 0600 backup bundle (secrets stripped)
    restore <backup> [--merge|--replace] [--restore-config PATH] [--dry-run]
                                    restore lexicon/userdb safely from backup
    recommend [--min-freq N] [--userdb PATH] [--promote]
                                    list/promote high-freq self-learned words";

/// Parsed `lex add` options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddArgs {
    pub term: Option<String>,
    pub pinyins: Vec<String>,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub description: String,
    pub priority: Option<u32>,
    pub pinned: bool,
    pub always_llm: bool,
    pub scope: Option<LexiconScope>,
    pub from_stdin: bool,
}

/// Parsed `lex edit` options (unspecified fields preserve existing values).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditArgs {
    pub term: String,
    pub rename: Option<String>,
    pub pinyins: Option<Vec<String>>,
    pub aliases: Option<Vec<String>>,
    pub add_aliases: Vec<String>,
    pub remove_aliases: Vec<String>,
    pub tags: Option<Vec<String>>,
    pub description: Option<String>,
    pub priority: Option<u32>,
    pub pinned: Option<bool>,
    pub enabled: Option<bool>,
    pub always_llm: Option<bool>,
}

/// Parsed `lex recommend` options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendArgs {
    pub min_freq: u32,
    pub userdb_path: Option<String>,
    pub promote: bool,
}

/// Sub-action inside `dict-tools lex`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LexAction {
    Help,
    Add(AddArgs),
    Edit(EditArgs),
    Remove {
        term: String,
    },
    SetEnabled {
        term: String,
        enabled: bool,
    },
    List {
        tag: Option<String>,
    },
    Search {
        query: String,
        tag: Option<String>,
    },
    Show {
        term: String,
    },
    Stats,
    Import {
        file: String,
        options: ImportOptions,
    },
    Export {
        output: String,
    },
    Alias(AliasArgs),
    Merge(MergeArgs),
    Backup(BackupArgs),
    Restore(RestoreArgs),
    Recommend(RecommendArgs),
}

/// Top-level parsed `dict-tools lex` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexCliOptions {
    pub lexicon_path: Option<String>,
    pub dict_path: Option<String>,
    pub no_reload: bool,
    pub action: LexAction,
}

/// Executes a `dict-tools lex` command, reading optional piped stdin from
/// `stdin_text` (when `None`, reads real process stdin for `--from-stdin`).
pub fn run_lex<W: Write>(
    opts: &LexCliOptions,
    stdin_text: Option<&str>,
    out: &mut W,
) -> Result<(), BundleError> {
    if opts.action == LexAction::Help {
        writeln!(out, "{LEX_USAGE}").map_err(io_err)?;
        return Ok(());
    }
    if let LexAction::Import { file, options } = &opts.action {
        let cli_opts = ImportCliOptions {
            input: file.clone(),
            lexicon_path: opts.lexicon_path.clone(),
            to_ior: None,
            dict_path: opts.dict_path.clone(),
            import: options.clone(),
        };
        run_import(&cli_opts, out)?;
        if !options.dry_run {
            maybe_notify_reload(opts.no_reload);
        }
        return Ok(());
    }

    let path = resolve_lexicon_path(opts.lexicon_path.as_deref())?;
    let mut lex = load_existing_lexicon(&path)?;
    match &opts.action {
        LexAction::Help | LexAction::Import { .. } => unreachable!(),
        LexAction::Add(args) => {
            let changed =
                mutate::exec_add(&mut lex, args, opts.dict_path.as_deref(), stdin_text, out)?;
            if changed {
                mutate::persist_and_reload(&path, &lex, opts.no_reload)?;
            }
        }
        LexAction::Edit(args) => {
            mutate::exec_edit(&mut lex, args, opts.dict_path.as_deref(), out)?;
            mutate::persist_and_reload(&path, &lex, opts.no_reload)?;
        }
        LexAction::Remove { term } => {
            mutate::exec_remove(&mut lex, term, out)?;
            mutate::persist_and_reload(&path, &lex, opts.no_reload)?;
        }
        LexAction::SetEnabled { term, enabled } => {
            mutate::exec_set_enabled(&mut lex, term, *enabled, out)?;
            mutate::persist_and_reload(&path, &lex, opts.no_reload)?;
        }
        LexAction::List { tag } => print_list(&lex, tag.as_deref(), out)?,
        LexAction::Search { query, tag } => print_search(&lex, query, tag.as_deref(), out)?,
        LexAction::Show { term } => print_show(&lex, term, out)?,
        LexAction::Stats => print_stats(&path.display().to_string(), &lex, out)?,
        LexAction::Export { output } => mutate::exec_export(&lex, output, out)?,
        LexAction::Alias(args) => alias::exec_alias(&path, &mut lex, opts, args, out)?,
        LexAction::Merge(args) => sync::exec_merge(&path, &mut lex, opts, args, out)?,
        LexAction::Backup(args) => sync::exec_backup(&path, &lex, args, out)?,
        LexAction::Restore(args) => sync::exec_restore(&path, &mut lex, opts, args, out)?,
        LexAction::Recommend(args) => {
            recommend::exec_recommend(&path, &mut lex, opts, args, out)?;
        }
    }
    Ok(())
}

fn print_list<W: Write>(lex: &Lexicon, tag: Option<&str>, out: &mut W) -> Result<(), BundleError> {
    let entries: Vec<&LexiconEntry> = match tag {
        Some(t) if !t.trim().is_empty() => lexicon::filter_by_tag(lex, t),
        _ => lexicon::list_all(lex),
    };
    if entries.is_empty() {
        writeln!(out, "(no personal lexicon entries)").map_err(io_err)?;
        return Ok(());
    }
    for entry in &entries {
        write_entry_row(entry, out)?;
    }
    writeln!(out, "--- {} entry(ies) ---", entries.len()).map_err(io_err)?;
    Ok(())
}

fn print_search<W: Write>(
    lex: &Lexicon,
    query: &str,
    tag: Option<&str>,
    out: &mut W,
) -> Result<(), BundleError> {
    let mut hits = lexicon::search(lex, query);
    if let Some(t) = tag.map(str::trim).filter(|s| !s.is_empty()) {
        hits.retain(|e| e.tags.iter().any(|x| x.eq_ignore_ascii_case(t)));
    }
    if hits.is_empty() {
        writeln!(out, "(no matches for '{query}')").map_err(io_err)?;
        return Ok(());
    }
    for entry in &hits {
        write_entry_row(entry, out)?;
    }
    writeln!(out, "--- {} match(es) ---", hits.len()).map_err(io_err)?;
    Ok(())
}

fn print_show<W: Write>(lex: &Lexicon, term: &str, out: &mut W) -> Result<(), BundleError> {
    let Some(entry) = lexicon::get(lex, term) else {
        return Err(BundleError::Format(format!(
            "lexicon entry '{}' not found",
            term.trim()
        )));
    };
    let mut scopes = Vec::new();
    if entry.scope.pinyin {
        scopes.push("pinyin");
    }
    if entry.scope.voice_asr {
        scopes.push("voice_asr");
    }
    if entry.scope.voice_llm {
        scopes.push("voice_llm");
    }
    writeln!(out, "term:        {}", entry.term).map_err(io_err)?;
    writeln!(out, "pinyins:     {}", entry.pinyins.join(" | ")).map_err(io_err)?;
    writeln!(out, "aliases:     {}", entry.aliases.join(" | ")).map_err(io_err)?;
    writeln!(out, "tags:        {}", entry.tags.join(", ")).map_err(io_err)?;
    writeln!(out, "description: {}", entry.description).map_err(io_err)?;
    writeln!(out, "priority:    {}", entry.priority).map_err(io_err)?;
    writeln!(out, "enabled:     {}", entry.enabled).map_err(io_err)?;
    writeln!(out, "pinned:      {}", entry.pinned).map_err(io_err)?;
    writeln!(out, "always_llm:  {}", entry.always_llm).map_err(io_err)?;
    writeln!(out, "scope:       {}", scopes.join(", ")).map_err(io_err)?;
    Ok(())
}

fn print_stats<W: Write>(path: &str, lex: &Lexicon, out: &mut W) -> Result<(), BundleError> {
    let s = lexicon::stats(lex);
    let tags = lexicon::list_tags(lex);
    writeln!(out, "lexicon:     {path}").map_err(io_err)?;
    writeln!(
        out,
        "entries:     total={} enabled={} pinned={} pinyin={} voice_asr={} voice_llm={}",
        s.total, s.enabled, s.pinned, s.pinyin_active, s.voice_asr_active, s.voice_llm_active
    )
    .map_err(io_err)?;
    writeln!(
        out,
        "tags ({}):    {}",
        tags.len(),
        if tags.is_empty() {
            "(none)".to_string()
        } else {
            tags.join(", ")
        }
    )
    .map_err(io_err)?;
    Ok(())
}

fn write_entry_row<W: Write>(entry: &LexiconEntry, out: &mut W) -> Result<(), BundleError> {
    let state = if entry.enabled { "ON " } else { "OFF" };
    let pin = if entry.pinned { " [PIN]" } else { "" };
    let llm = if entry.always_llm { " [LLM]" } else { "" };
    let tags = if entry.tags.is_empty() {
        String::new()
    } else {
        format!(" #{}", entry.tags.join(","))
    };
    let aliases = if entry.aliases.is_empty() {
        String::new()
    } else {
        format!(" alias={}", entry.aliases.join("|"))
    };
    let desc = if entry.description.is_empty() {
        String::new()
    } else {
        format!(" — {}", entry.description)
    };
    writeln!(
        out,
        "[{state}] {}  [{}]  prio={}{pin}{llm}{tags}{aliases}{desc}",
        entry.term,
        entry.pinyins.join("|"),
        entry.priority
    )
    .map_err(io_err)
}

/// Triggers live input-method hot-reload after persisting `lexicon.tsv` and
/// prints a clear status line on stderr.
pub(crate) fn maybe_notify_reload(no_reload: bool) {
    if no_reload {
        return;
    }
    let status = notify_live_reload();
    eprintln!("ior-lex: {status}");
}

fn notify_live_reload() -> String {
    #[cfg(target_os = "linux")]
    {
        let ok = ProcessCommand::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.fcitx.Fcitx5",
                "--object-path",
                "/controller",
                "--method",
                "org.fcitx.Fcitx.Controller1.ReloadAddonConfig",
                "ior",
            ])
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            return "live reload signaled to fcitx5 (D-Bus ReloadAddonConfig(\"ior\"))".to_string();
        }
        "saved atomically (fcitx5 D-Bus not active; running engine auto-syncs within 250ms)"
            .to_string()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ProcessCommand::new("true");
        "saved atomically (running input method auto-syncs lexicon.tsv within 250ms)".to_string()
    }
}

pub(crate) fn io_err(err: std::io::Error) -> BundleError {
    BundleError::Io(err.to_string())
}

pub(crate) use import_cmd::{load_annotator, write_private_atomic};
