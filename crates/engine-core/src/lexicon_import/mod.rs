//! Shared external vocabulary importer for personal lexicons and private `.ior`
//! packs (`TSV`, `Rime .dict.yaml`, `ior-lexicon-v1`, and plain-text / Markdown
//! wordlists).
//!
//! Pure, I/O-free logic living in `engine-core` so both `dict-tools` CLI and
//! `ior-ffi` (Linux GTK3 / macOS IMK settings UI) share identical parsing,
//! UTF-8 BOM / CRLF tolerance, `01-2` offline auto-annotation, conflict
//! strategies (`skip` / `overwrite` / `boost`), `--dry-run` previews, and the
//! `> 2000` large-wordlist advisory.

mod parse;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use crate::annotator::PinyinAnnotator;
use crate::lexicon::{self, Lexicon, LexiconEntry, DEFAULT_PRIORITY};

pub use parse::{clean_text, detect_format, parse_external_entries};

/// Above this entry count, recommend compiling a private `.ior` layer mounted
/// under `[dict].layers` instead of bloating the hot personal lexicon.
pub const LARGE_IMPORT_THRESHOLD: usize = 2_000;

/// Priority increment added when [`ImportStrategy::Boost`] merges an existing term.
pub const BOOST_PRIORITY_STEP: u32 = 50;

/// Detected input format of an external vocabulary file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportFormat {
    /// Existing `ior` personal lexicon (`# ior-lexicon-v1` / 7-column TSV).
    IorLexicon,
    /// Rime `.dict.yaml` (table starts after a standalone `...` marker line).
    RimeYaml,
    /// Tab-separated `pinyin<TAB>term[<TAB>freq]` (ior TSV convention).
    TsvPinyinFirst,
    /// Tab-separated `term<TAB>pinyin[<TAB>freq]` (or `term<TAB>freq`).
    TsvTermFirst,
    /// Plain-text or Markdown bulleted wordlist (one term per line, auto-annotated).
    PlainWordlist,
}

impl ImportFormat {
    /// Short human-readable label for CLI/UI reports.
    pub const fn name(self) -> &'static str {
        match self {
            ImportFormat::IorLexicon => "ior-lexicon-v1",
            ImportFormat::RimeYaml => "rime-dict.yaml",
            ImportFormat::TsvPinyinFirst => "tsv-pinyin-first",
            ImportFormat::TsvTermFirst => "tsv-term-first",
            ImportFormat::PlainWordlist => "plain-wordlist",
        }
    }
}

/// Merge behavior when an imported term already exists in the target [`Lexicon`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImportStrategy {
    /// Keep the existing entry unchanged.
    #[default]
    Skip,
    /// Replace the existing entry with the imported one.
    Overwrite,
    /// Keep existing metadata, union pinyins, and bump priority.
    Boost,
}

impl ImportStrategy {
    /// Parses `"skip"`, `"overwrite"`, or `"boost"` (case-insensitive).
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "skip" => Ok(ImportStrategy::Skip),
            "overwrite" => Ok(ImportStrategy::Overwrite),
            "boost" => Ok(ImportStrategy::Boost),
            other => Err(format!(
                "invalid import strategy '{other}' (expected skip, overwrite, or boost)"
            )),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            ImportStrategy::Skip => "skip",
            ImportStrategy::Overwrite => "overwrite",
            ImportStrategy::Boost => "boost",
        }
    }
}

/// Configuration for [`import_into_lexicon`] and [`parse_external_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOptions {
    pub strategy: ImportStrategy,
    /// Optional tag attached to every imported entry (e.g. `"imported"`).
    pub default_tag: String,
    /// Fallback priority when a row specifies no frequency (`0` -> [`DEFAULT_PRIORITY`]).
    pub default_priority: u32,
    /// Preview additions, conflicts, and failures without mutating target lexicon.
    pub dry_run: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            strategy: ImportStrategy::Skip,
            default_tag: String::new(),
            default_priority: DEFAULT_PRIORITY,
            dry_run: false,
        }
    }
}

/// One parsed candidate entry ready for lexicon merge or private `.ior` build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedItem {
    pub line: usize,
    pub term: String,
    pub pinyins: Vec<String>,
    pub priority: u32,
}

/// One conflict against an existing entry in the target lexicon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportConflict {
    pub line: usize,
    pub term: String,
    pub action: ImportStrategy,
}

/// One line that could not be parsed or annotated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFailure {
    pub line: usize,
    pub raw: String,
    pub reason: String,
}

/// Complete report returned by [`import_into_lexicon`] and [`parse_external_entries`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub format: Option<ImportFormat>,
    pub total_rows: usize,
    pub added: Vec<ImportedItem>,
    pub conflicts: Vec<ImportConflict>,
    pub failed: Vec<ImportFailure>,
    pub large_list_warning: Option<String>,
}

/// Parses `raw` and merges entries into `target` according to `opts`.
/// When `opts.dry_run` is `true`, `target` is never mutated.
pub fn import_into_lexicon(
    target: &mut Lexicon,
    raw: &str,
    annotator: Option<&PinyinAnnotator>,
    opts: &ImportOptions,
) -> ImportReport {
    let (parsed, mut report) = parse_external_entries(raw, annotator, opts);
    let mut seen_terms: BTreeSet<String> = BTreeSet::new();

    for (lineno, entry) in parsed {
        let term = entry.term.clone();
        let existed = lexicon::get(target, &term).is_some() || seen_terms.contains(&term);
        if existed {
            report.conflicts.push(ImportConflict {
                line: lineno,
                term: term.clone(),
                action: opts.strategy,
            });
            if !opts.dry_run {
                apply_conflict(target, entry, opts.strategy);
            }
            continue;
        }
        seen_terms.insert(term.clone());
        report.added.push(ImportedItem {
            line: lineno,
            term,
            pinyins: entry.pinyins.clone(),
            priority: entry.priority,
        });
        if !opts.dry_run {
            let _ = lexicon::upsert(target, entry);
        }
    }
    report
}

fn apply_conflict(target: &mut Lexicon, incoming: LexiconEntry, strategy: ImportStrategy) {
    match strategy {
        ImportStrategy::Skip => {}
        ImportStrategy::Overwrite => {
            let _ = lexicon::upsert(target, incoming);
        }
        ImportStrategy::Boost => {
            if let Some(mut existing) = lexicon::get(target, &incoming.term).cloned() {
                for py in incoming.pinyins {
                    if !existing.pinyins.contains(&py) {
                        existing.pinyins.push(py);
                    }
                }
                for tag in incoming.tags {
                    if !existing.tags.contains(&tag) {
                        existing.tags.push(tag);
                    }
                }
                existing.priority = existing
                    .priority
                    .max(incoming.priority)
                    .saturating_add(BOOST_PRIORITY_STEP);
                let _ = lexicon::upsert(target, existing);
            } else {
                let _ = lexicon::upsert(target, incoming);
            }
        }
    }
}
