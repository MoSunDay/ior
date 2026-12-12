//! `dict-tools import` — local external wordlist importer & private `.ior`
//! pack converter (`TSV`, `Rime .dict.yaml`, `ior-lexicon-v1`, plain-text /
//! Markdown wordlists).
//!
//! Shares parsing, BOM/CRLF cleanup, `01-2` offline auto-annotation, conflict
//! strategies (`skip`/`overwrite`/`boost`), `--dry-run`, and the `>2000`
//! large-list advisory with `ior-ffi` via `engine_core::lexicon_import`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use engine_core::annotator::{self, PinyinAnnotator};
use engine_core::dict::Dictionary;
use engine_core::lexicon;
use engine_core::lexicon_import::{self, ImportOptions, ImportReport};
use engine_core::lexicon_store;

use crate::bundle::BundleError;
use crate::format::{self, Entry};

/// Maximum preview items printed per section (added / conflicts / failed).
const PREVIEW_LIMIT: usize = 20;

/// Parsed CLI options for `dict-tools import`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportCliOptions {
    pub input: String,
    pub lexicon_path: Option<String>,
    pub to_ior: Option<String>,
    pub dict_path: Option<String>,
    pub import: ImportOptions,
}

/// Runs `dict-tools import` and writes a human-readable report to `out`.
pub fn run_import<W: Write>(opts: &ImportCliOptions, out: &mut W) -> Result<(), BundleError> {
    let raw_bytes = fs::read(&opts.input)
        .map_err(|err| BundleError::Io(format!("cannot read '{}': {err}", opts.input)))?;
    let raw_text = String::from_utf8(raw_bytes)
        .map_err(|err| BundleError::Format(format!("{}: invalid UTF-8: {err}", opts.input)))?;

    let annotator = load_annotator(opts.dict_path.as_deref())?;
    if let Some(ior_out) = opts.to_ior.as_deref() {
        return run_to_ior(&raw_text, ior_out, &annotator, &opts.import, out);
    }

    let target_path = resolve_lexicon_path(opts.lexicon_path.as_deref())?;
    let mut lex = load_existing_lexicon(&target_path)?;
    let report =
        lexicon_import::import_into_lexicon(&mut lex, &raw_text, Some(&annotator), &opts.import);

    if report.added.is_empty() && report.conflicts.is_empty() && !report.failed.is_empty() {
        print_report(
            out,
            &report,
            &target_path.display().to_string(),
            opts.import.dry_run,
        )?;
        return Err(BundleError::Format(format!(
            "{}: all {} row(s) failed to import",
            opts.input,
            report.failed.len()
        )));
    }

    if !opts.import.dry_run {
        let bytes = lexicon_store::to_tsv(&lex);
        write_private_atomic(&target_path, &bytes).map_err(|err| {
            BundleError::Io(format!("cannot write '{}': {err}", target_path.display()))
        })?;
    }
    print_report(
        out,
        &report,
        &target_path.display().to_string(),
        opts.import.dry_run,
    )
}

fn run_to_ior<W: Write>(
    raw_text: &str,
    ior_out: &str,
    annotator: &PinyinAnnotator,
    opts: &ImportOptions,
    out: &mut W,
) -> Result<(), BundleError> {
    let (entries, report) = lexicon_import::parse_external_entries(raw_text, Some(annotator), opts);
    if entries.is_empty() && !report.failed.is_empty() {
        print_ior_report(out, &report, ior_out, 0, opts.dry_run)?;
        return Err(BundleError::Format(format!(
            "all {} row(s) failed to parse for .ior export",
            report.failed.len()
        )));
    }
    let mut flat: Vec<Entry> = Vec::new();
    for (_, entry) in &entries {
        for py in &entry.pinyins {
            flat.push(Entry {
                pinyin: py.clone(),
                hanzi: entry.term.clone(),
                freq: entry.priority.max(1),
            });
        }
    }
    let normalized = format::normalize(flat);
    let encoded = format::serialize(&normalized);
    if !opts.dry_run {
        if let Some(parent) = Path::new(ior_out)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(|err| {
                BundleError::Io(format!("cannot create dir '{}': {err}", parent.display()))
            })?;
        }
        fs::write(ior_out, &encoded)
            .map_err(|err| BundleError::Io(format!("cannot write '{ior_out}': {err}")))?;
    }
    print_ior_report(out, &report, ior_out, normalized.len(), opts.dry_run)
}

pub(crate) fn load_annotator(explicit_dict: Option<&str>) -> Result<PinyinAnnotator, BundleError> {
    if let Some(path) = explicit_dict {
        let bytes = fs::read(path)
            .map_err(|err| BundleError::Io(format!("cannot read dict '{path}': {err}")))?;
        let dict = if bytes.starts_with(format::MAGIC) {
            Dictionary::from_ior_bytes(&bytes)
                .map_err(|err| BundleError::Format(format!("{path}: {err}")))?
        } else {
            let text = String::from_utf8(bytes)
                .map_err(|err| BundleError::Format(format!("{path}: invalid UTF-8: {err}")))?;
            Dictionary::from_tsv(&text)
                .map_err(|err| BundleError::Format(format!("{path}: {err}")))?
        };
        return Ok(annotator::build_annotator(&dict));
    }
    for candidate in default_dict_candidates() {
        if let Ok(bytes) = fs::read(&candidate) {
            if let Ok(dict) = Dictionary::from_ior_bytes(&bytes) {
                return Ok(annotator::build_annotator(&dict));
            }
        }
    }
    Ok(annotator::build_annotator(&Dictionary::builtin()))
}

fn default_dict_candidates() -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("data/dicts/core.ior")];
    if let Some(dir) = default_user_data_dir() {
        out.push(dir.join("core.ior"));
    }
    out.push(PathBuf::from("/usr/share/fcitx5/ior/core.ior"));
    out
}

/// Resolves the platform user data dir (`$XDG_DATA_HOME/fcitx5/ior` on Linux,
/// `~/Library/Application Support/ior` on macOS).
pub fn default_user_data_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME")?;
        return Some(PathBuf::from(home).join("Library/Application Support/ior"));
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("fcitx5/ior"));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".local/share/fcitx5/ior"))
}

pub(crate) fn resolve_lexicon_path(explicit: Option<&str>) -> Result<PathBuf, BundleError> {
    if let Some(p) = explicit {
        return Ok(PathBuf::from(p));
    }
    default_user_data_dir()
        .map(|d| d.join("lexicon.tsv"))
        .ok_or_else(|| {
            BundleError::Io("cannot determine default lexicon path (pass --lexicon <path>)".into())
        })
}

pub(crate) fn load_existing_lexicon(path: &Path) -> Result<lexicon::Lexicon, BundleError> {
    if !path.exists() {
        return Ok(lexicon::new());
    }
    let bytes = fs::read(path)
        .map_err(|err| BundleError::Io(format!("cannot read '{}': {err}", path.display())))?;
    lexicon_store::from_tsv(&bytes)
        .map_err(|err| BundleError::Format(format!("{}: {err}", path.display())))
}

pub(crate) fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    let tmp = path.with_extension(format!("tsv.tmp.{}", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp).map_err(|e| format!("open temp: {e}"))?;
    file.write_all(bytes)
        .map_err(|e| format!("write temp: {e}"))?;
    file.sync_all().map_err(|e| format!("sync temp: {e}"))?;
    drop(file);
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename: {e}")
    })
}

fn print_report<W: Write>(
    out: &mut W,
    report: &ImportReport,
    dest: &str,
    dry_run: bool,
) -> Result<(), BundleError> {
    let mode = if dry_run {
        "dry-run import"
    } else {
        "imported"
    };
    let fmt = report.format.map_or("unknown", |f| f.name());
    writeln!(
        out,
        "{mode} ({fmt}) -> {dest}: {} row(s), {} added, {} conflict(s), {} failed",
        report.total_rows,
        report.added.len(),
        report.conflicts.len(),
        report.failed.len()
    )
    .map_err(io_err)?;
    if dry_run {
        for item in report.added.iter().take(PREVIEW_LIMIT) {
            writeln!(
                out,
                "  + line {}: {} [{}] (prio={})",
                item.line,
                item.term,
                item.pinyins.join("|"),
                item.priority
            )
            .map_err(io_err)?;
        }
        for c in report.conflicts.iter().take(PREVIEW_LIMIT) {
            writeln!(out, "  ~ line {}: {} ({})", c.line, c.term, c.action.name())
                .map_err(io_err)?;
        }
    }
    for f in report.failed.iter().take(PREVIEW_LIMIT) {
        writeln!(out, "  ! line {}: {} ({})", f.line, f.reason, f.raw).map_err(io_err)?;
    }
    if let Some(warn) = &report.large_list_warning {
        writeln!(out, "warning: {warn}").map_err(io_err)?;
    }
    Ok(())
}

fn print_ior_report<W: Write>(
    out: &mut W,
    report: &ImportReport,
    ior_out: &str,
    compiled_entries: usize,
    dry_run: bool,
) -> Result<(), BundleError> {
    let mode = if dry_run {
        "dry-run private .ior"
    } else {
        "compiled private .ior"
    };
    let fmt = report.format.map_or("unknown", |f| f.name());
    writeln!(
        out,
        "{mode} ({fmt}) -> {ior_out}: {} row(s), {compiled_entries} .ior entry(ies), {} failed",
        report.total_rows,
        report.failed.len()
    )
    .map_err(io_err)?;
    for f in report.failed.iter().take(PREVIEW_LIMIT) {
        writeln!(out, "  ! line {}: {} ({})", f.line, f.reason, f.raw).map_err(io_err)?;
    }
    Ok(())
}

fn io_err(err: std::io::Error) -> BundleError {
    BundleError::Io(err.to_string())
}
