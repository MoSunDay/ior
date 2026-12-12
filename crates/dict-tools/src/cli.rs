//! Hand-rolled command-line parsing and dispatch for the `dict-tools`
//! binary (no clap). Exit codes: 0 ok, 1 usage error, 2 io error,
//! 3 format error.

use std::fs;
use std::io::Write;

use crate::format::{self, Entry};

/// Parsed subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `build <in.tsv> <out.ior>`
    Build { input: String, output: String },
    /// `inspect <in.ior>`
    Inspect { input: String },
    /// `export <in.ior> <out.tsv>`
    Export { input: String, output: String },
    /// `merge <a.ior> <b.ior> -o <out.ior>`
    Merge {
        input_a: String,
        input_b: String,
        output: String,
    },
    /// `compile <in> <out.ior> [--vocabulary <path>] [--simplify]`
    Compile {
        input: String,
        output: String,
        vocabulary: Option<String>,
        simplify: bool,
    },
    /// `validate <in> [--dump-syllables]`
    Validate { input: String, dump_syllables: bool },
    /// `train <in> <out.gram> [--extra <dict>]... [--corpus <txt>]... [--corpus-weight N] [--min-bigram N] [--min-trigram N]`
    Train {
        input: String,
        output: String,
        options: crate::gram::TrainOptions,
    },
    /// `lminspect <in.gram>`
    LmInspect { input: String },
    /// `bundle <in1> [in2 ...] -o <out.ior> [--simplify] [--lenient] [--max-len N] [--min-freq N] [--scale N]`
    Bundle {
        inputs: Vec<String>,
        output: String,
        options: crate::bundle::BundleOptions,
    },
    /// `import <in> [--lexicon <path>] [--to-ior <out.ior>] [--dict <core.ior>] [--strategy skip|overwrite|boost] [--tag <tag>] [--priority N] [--dry-run]`
    Import(crate::import_cmd::ImportCliOptions),
    /// `lex <action> [args]` — inspect, add, edit, toggle, remove, search, import/export personal lexicon
    Lex(crate::lex_cmd::LexCliOptions),
    /// `-h` / `--help`
    Help,
}

/// Usage text printed for `--help`, `-h`, and usage errors.
pub const USAGE: &str = "\
ior dictionary tool

USAGE:
    dict-tools <SUBCOMMAND> [ARGS]

SUBCOMMANDS:
    build   <in.tsv> <out.ior>          parse TSV, normalize, write .ior binary
    inspect <in.ior>                    print entry count, top entries, samples
    export <in.ior> <out.tsv>           dump .ior binary back to TSV
    merge   <a.ior> <b.ior> -o <out.ior>
                                        merge two .ior files (freq-sum, sorted)
    compile <in> <out.ior> [--vocabulary <path>] [--simplify]
                                        parse+validate+normalize (ior TSV or
                                        rime dict.yaml), write .ior v2;
                                        rime headers with use_preset_vocabulary
                                        load essay.txt from the input's folder;
                                        --simplify converts hanzi with bundled
                                        OpenCC t2s tables
    validate <in> [--dump-syllables]    structural check only; optionally list
                                        the distinct syllables of the input
    train   <in> <out.gram> [--extra <dict>]... [--corpus <txt>]...
            [--corpus-weight N] [--min-bigram N] [--min-trigram N]
                                        train character n-grams (.ior, TSV, or
                                        rime dict.yaml + optional Chinese corpus)
    lminspect <in.gram>                 print counts, total weight and top keys
    bundle  <in1> [in2 ...] -o <out.ior> [--simplify] [--lenient]
            [--max-len N] [--min-freq N] [--max-phrase-freq N] [--scale N]
                                        merge/clean multiple .ior, TSV, or rime
                                        dict.yaml sources into one .ior v2
    import  <in> [--lexicon <path> | --to-ior <out.ior>] [--dict <core.ior>]
            [--strategy skip|overwrite|boost] [--tag <tag>] [--priority N]
            [--dry-run]                 import TSV, rime dict.yaml, or plain/MD
                                        wordlists into personal lexicon or a
                                        private .ior pack (auto-annotates pinyin)
    lex     <add|edit|rm|enable|disable|list|search|show|stats|import|export>
                                        manage personal lexicon with live reload
                                        (try `dict-tools lex --help`)

OPTIONS:
    -h, --help                          print this help

NOTES:
    'compile'/'validate' auto-detect the input: ior TSV lines are
    'pinyin<TAB>hanzi<TAB>freq'; rime dict.yaml tables start after a line
    containing exactly '...' with 'hanzi<TAB>pinyin<TAB>weight' rows.
    build/compile lowercase pinyin; spaces or quotes separate syllables.
    'train' counts only the entries present in its input; compile + export
    first (as scripts/install-core-dict.sh does) to include preset phrases.

EXIT CODES:
    0 ok   1 usage error   2 io error   3 format error";

/// How many top-frequency entries `inspect` prints.
const TOP_COUNT: usize = 20;

/// How many file-order sample lines `inspect` prints.
const SAMPLE_COUNT: usize = 5;

/// Exit code: successful run.
pub const EXIT_OK: i32 = 0;
/// Exit code: bad command line.
pub const EXIT_USAGE: i32 = 1;
/// Exit code: file read/write failure.
pub const EXIT_IO: i32 = 2;
/// Exit code: TSV or .ior parsing failure.
pub const EXIT_FORMAT: i32 = 3;

/// Errors surfaced by command execution.
enum Error {
    Io(String),
    Format(String),
}

/// Parse raw arguments (without the program name) into a [`Command`].
pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let Some(sub) = args.first() else {
        return Err("missing subcommand (try --help)".to_string());
    };
    let rest = &args[1..];
    match sub.as_str() {
        "-h" | "--help" => Ok(Command::Help),
        "build" => {
            let [input, output] = two_positional(rest, "build <in.tsv> <out.ior>")?;
            Ok(Command::Build { input, output })
        }
        "inspect" => {
            let [input] = one_positional(rest, "inspect <in.ior>")?;
            Ok(Command::Inspect { input })
        }
        "export" => {
            let [input, output] = two_positional(rest, "export <in.ior> <out.tsv>")?;
            Ok(Command::Export { input, output })
        }
        "merge" => parse_merge(rest),
        "compile" => parse_compile(rest),
        "validate" => parse_validate(rest),
        "train" => crate::cli_parse::parse_train(rest),
        "lminspect" => {
            let [input] = one_positional(rest, "lminspect <in.gram>")?;
            Ok(Command::LmInspect { input })
        }
        "bundle" => crate::cli_parse::parse_bundle(rest),
        "import" => crate::cli_parse::parse_import(rest),
        "lex" => crate::lex_cmd::parse_lex(rest).map(Command::Lex),
        other => Err(format!("unknown subcommand '{other}' (try --help)")),
    }
}

/// Parse `validate <in> [--dump-syllables]` (flag order is free).
fn parse_validate(args: &[String]) -> Result<Command, String> {
    let usage_line = "validate <in> [--dump-syllables]";
    let mut input: Option<String> = None;
    let mut dump_syllables = false;
    for arg in args {
        match arg.as_str() {
            "--dump-syllables" => dump_syllables = true,
            other if !other.starts_with('-') => {
                if input.replace(other.to_string()).is_some() {
                    return Err(format!(
                        "unexpected extra argument '{other}': dict-tools {usage_line}"
                    ));
                }
            }
            other => {
                return Err(format!("unknown flag '{other}': dict-tools {usage_line}"));
            }
        }
    }
    let Some(input) = input else {
        return Err(format!("expected: dict-tools {usage_line}"));
    };
    Ok(Command::Validate {
        input,
        dump_syllables,
    })
}

/// Require exactly one positional argument.
fn one_positional(args: &[String], usage_line: &str) -> Result<[String; 1], String> {
    let [only] = args else {
        return Err(format!("expected: dict-tools {usage_line}"));
    };
    Ok([only.clone()])
}

/// Require exactly two positional arguments.
fn two_positional(args: &[String], usage_line: &str) -> Result<[String; 2], String> {
    let [first, second] = args else {
        return Err(format!("expected: dict-tools {usage_line}"));
    };
    Ok([first.clone(), second.clone()])
}

/// Parse `compile <in> <out.ior> [--vocabulary <path>] [--simplify]`.
fn parse_compile(args: &[String]) -> Result<Command, String> {
    let usage_line = "compile <in> <out.ior> [--vocabulary <path>] [--simplify]";
    let mut positional: Vec<String> = Vec::new();
    let mut vocabulary: Option<String> = None;
    let mut simplify = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--vocabulary" | "--vocab" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(format!(
                        "--vocabulary needs a path: dict-tools {usage_line}"
                    ));
                };
                vocabulary = Some(value.clone());
                index += 2;
            }
            "--simplify" => {
                simplify = true;
                index += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}': dict-tools {usage_line}"));
            }
            other => {
                positional.push(other.to_string());
                index += 1;
            }
        }
    }
    if positional.len() != 2 {
        return Err(format!("expected: dict-tools {usage_line}"));
    }
    let mut inputs = positional.into_iter();
    let input = inputs.next().expect("checked len");
    let output = inputs.next().expect("checked len");
    Ok(Command::Compile {
        input,
        output,
        vocabulary,
        simplify,
    })
}

/// Parse `merge <a.ior> <b.ior> -o <out.ior>` (flag order is free).
fn parse_merge(args: &[String]) -> Result<Command, String> {
    let usage_line = "merge <a.ior> <b.ior> -o <out.ior>";
    let mut positional: Vec<String> = Vec::new();
    let mut output: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-o" | "--output" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(format!("-o needs a value: dict-tools {usage_line}"));
                };
                output = Some(value.clone());
                index += 2;
            }
            other => {
                positional.push(other.to_string());
                index += 1;
            }
        }
    }
    if positional.len() != 2 {
        return Err(format!("expected: dict-tools {usage_line}"));
    }
    let Some(output) = output else {
        return Err(format!(
            "missing required -o <out.ior>: dict-tools {usage_line}"
        ));
    };
    let mut inputs = positional.into_iter();
    let (Some(input_a), Some(input_b)) = (inputs.next(), inputs.next()) else {
        return Err(format!("expected: dict-tools {usage_line}"));
    };
    Ok(Command::Merge {
        input_a,
        input_b,
        output,
    })
}

/// Run the parsed command, writing reports to `out`; returns the exit code.
pub fn run<W: Write>(args: &[String], out: &mut W) -> i32 {
    let command = match parse_args(args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("dict-tools: {message}\n");
            eprintln!("{USAGE}");
            return EXIT_USAGE;
        }
    };
    match execute(&command, out) {
        Ok(()) => EXIT_OK,
        Err(Error::Io(message)) => {
            eprintln!("dict-tools: io error: {message}");
            EXIT_IO
        }
        Err(Error::Format(message)) => {
            eprintln!("dict-tools: format error: {message}");
            EXIT_FORMAT
        }
    }
}

/// Dispatch one parsed command.
fn execute<W: Write>(command: &Command, out: &mut W) -> Result<(), Error> {
    match command {
        Command::Help => {
            writeln!(out, "{USAGE}").map_err(io_error)?;
            Ok(())
        }
        Command::Build { input, output } => {
            let text = read_text(input)?;
            let entries =
                format::parse_tsv(&text).map_err(|err| Error::Format(format!("{input}: {err}")))?;
            let entries = format::normalize(entries);
            let bytes = format::serialize(&entries);
            write_bytes(output, &bytes)?;
            report(
                out,
                &format!(
                    "built {output}: {} entries, {} bytes",
                    entries.len(),
                    bytes.len()
                ),
            )
        }
        Command::Inspect { input } => {
            let entries = load_ior(input)?;
            writeln!(out, "file: {input}").map_err(io_error)?;
            writeln!(out, "entries: {}", entries.len()).map_err(io_error)?;
            write_top_entries(out, &entries)?;
            write_sample_entries(out, &entries)
        }
        Command::Export { input, output } => {
            let entries = load_ior(input)?;
            write_bytes(output, format::to_tsv(&entries).as_bytes())?;
            report(
                out,
                &format!("exported {output}: {} entries", entries.len()),
            )
        }
        Command::Merge {
            input_a,
            input_b,
            output,
        } => {
            let mut combined = load_ior(input_a)?;
            let extra = load_ior(input_b)?;
            combined.extend(extra);
            let entries = format::normalize(combined);
            let bytes = format::serialize(&entries);
            write_bytes(output, &bytes)?;
            report(
                out,
                &format!(
                    "merged into {output}: {} entries, {} bytes",
                    entries.len(),
                    bytes.len()
                ),
            )
        }
        Command::Compile {
            input,
            output,
            vocabulary,
            simplify,
        } => {
            let text = read_text(input)?;
            let settings = crate::source::rime_settings(&text);
            if vocabulary.is_some() && !crate::source::is_rime_dict(&text) {
                return Err(Error::Format(format!(
                    "--vocabulary only applies to rime dict.yaml input: {input}"
                )));
            }
            let mut preset_info: Option<(String, usize)> = None;
            let preset = if settings.preset_enabled() || vocabulary.is_some() {
                let path = vocabulary.clone().unwrap_or_else(|| {
                    let name = settings.vocabulary_name();
                    let parent = std::path::Path::new(input)
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."));
                    parent
                        .join(format!("{name}.txt"))
                        .to_string_lossy()
                        .into_owned()
                });
                let vocab_text = read_text(&path)?;
                let vocab = crate::preset::PresetVocab::parse(&vocab_text)
                    .map_err(|err| Error::Format(format!("{path}: {err}")))?;
                preset_info = Some((path, vocab.len()));
                Some(vocab)
            } else {
                None
            };
            let source = crate::source::load_source_with_preset(&text, preset.as_ref())
                .map_err(|err| Error::Format(format!("{input}: {err}")))?;
            let mut entries = format::normalize(source.entries);
            let mut preset_entries = 0;
            if let Some(vocab) = preset.as_ref() {
                let extra = vocab.encode(
                    &entries,
                    settings.max_phrase_length,
                    settings.min_phrase_weight,
                );
                preset_entries = extra.len();
                entries.extend(extra);
                entries = format::normalize(entries);
            }
            let mut simplified = 0;
            if *simplify {
                let simplifier = crate::simplify::bundled()
                    .map_err(|err| Error::Format(format!("bundled OpenCC data: {err}")))?;
                simplified = crate::simplify::simplify_entries(&mut entries, &simplifier);
                // A phrase and its character form can collapse onto the same
                // (pinyin, hanzi) row after conversion; merge those now.
                entries = format::normalize(entries);
            }
            let bytes = format::serialize(&entries);
            write_bytes(output, &bytes)?;
            let keys = distinct_keys(&entries);
            report(
                out,
                &format!(
                    "compiled {output} from {} source: {keys} keys, {} entries, {} bytes (.ior v{})",
                    source.format.name(),
                    entries.len(),
                    bytes.len(),
                    format::VERSION
                ),
            )?;
            if let Some((path, words)) = preset_info {
                report(
                    out,
                    &format!(
                        "preset vocabulary {path}: {words} phrase(s), {preset_entries} encoded entrie(s)"
                    ),
                )?;
            }
            if *simplify {
                report(
                    out,
                    &format!("simplified {simplified} entrie(s) with bundled OpenCC t2s tables"),
                )?;
            }
            report_duplicate_note(out, source.duplicate_pairs)
        }
        Command::Validate {
            input,
            dump_syllables,
        } => {
            let text = read_text(input)?;
            let source = crate::source::load_source(&text)
                .map_err(|err| Error::Format(format!("{input}: {err}")))?;
            let keys = distinct_keys(&source.entries);
            writeln!(
                out,
                "ok: {input}: {} source, {keys} keys, {} entries, {} distinct syllables",
                source.format.name(),
                source.entries.len(),
                source.syllables.len()
            )
            .map_err(io_error)?;
            report_duplicate_note(out, source.duplicate_pairs)?;
            if *dump_syllables {
                write!(
                    out,
                    "{}",
                    crate::source::render_syllables(&source.syllables)
                )
                .map_err(io_error)?;
            }
            Ok(())
        }
        Command::Train {
            input,
            output,
            options,
        } => {
            let stats =
                crate::gram::train_from_files(input, output, options).map_err(|err| match err {
                    crate::bundle::BundleError::Io(msg) => Error::Io(msg),
                    crate::bundle::BundleError::Format(msg) => Error::Format(msg),
                })?;
            report(
                out,
                &format!(
                    "trained {output}: {} unigram / {} bigram / {} trigram keys (pruned {}/{}), \
                     total weight {}, {} bytes",
                    stats.unigrams,
                    stats.bigrams,
                    stats.trigrams,
                    stats.dropped_bigrams,
                    stats.dropped_trigrams,
                    stats.raw_total_weight,
                    stats.bytes
                ),
            )
        }
        Command::LmInspect { input } => {
            let bytes = read_bytes(input)?;
            let counts = crate::gram::parse_gram(&bytes)
                .map_err(|err| Error::Format(format!("{input}: {err}")))?;
            writeln!(out, "file: {input}").map_err(io_error)?;
            writeln!(
                out,
                "unigrams: {}, bigrams: {}, trigrams: {}, total weight: {}",
                crate::gram::unigrams(&counts).len(),
                crate::gram::bigrams(&counts).len(),
                crate::gram::trigrams(&counts).len(),
                crate::gram::total_weight(&counts),
            )
            .map_err(io_error)?;
            write_top_grams(out, "unigram", crate::gram::unigrams(&counts))?;
            write_top_grams(out, "bigram", crate::gram::bigrams(&counts))
        }
        Command::Bundle {
            inputs,
            output,
            options,
        } => {
            let stats =
                crate::bundle::bundle_files(inputs, output, options).map_err(|err| match err {
                    crate::bundle::BundleError::Io(msg) => Error::Io(msg),
                    crate::bundle::BundleError::Format(msg) => Error::Format(msg),
                })?;
            report(
                out,
                &format!(
                    "bundled {output} from {} file(s): {} keys, {} entries, {} bytes (.ior v{}); \
                     skipped {} malformed, filtered {} out-of-policy, clamped {}, simplified {}",
                    stats.files,
                    stats.keys,
                    stats.kept_entries,
                    stats.bytes,
                    format::VERSION,
                    stats.skipped_rows,
                    stats.filtered_entries,
                    stats.clamped_entries,
                    stats.simplified
                ),
            )?;
            for warning in &stats.common_warnings {
                report(out, &format!("warning (common-anchor): {warning}"))?;
            }
            Ok(())
        }
        Command::Import(opts) => {
            crate::import_cmd::run_import(opts, out).map_err(|err| match err {
                crate::bundle::BundleError::Io(msg) => Error::Io(msg),
                crate::bundle::BundleError::Format(msg) => Error::Format(msg),
            })
        }
        Command::Lex(opts) => crate::lex_cmd::run_lex(opts, None, out).map_err(|err| match err {
            crate::bundle::BundleError::Io(msg) => Error::Io(msg),
            crate::bundle::BundleError::Format(msg) => Error::Format(msg),
        }),
    }
}

/// How many top keys `lminspect` prints per section.
const TOP_GRAMS: usize = 10;

/// Print the highest-count n-grams of one section (tiebreak on key).
fn write_top_grams<W: Write>(
    out: &mut W,
    name: &str,
    section: &std::collections::BTreeMap<String, u64>,
) -> Result<(), Error> {
    writeln!(out, "top {name}s by count:").map_err(io_error)?;
    if section.is_empty() {
        return writeln!(out, "  (none)").map_err(io_error);
    }
    let mut ranked: Vec<(&String, &u64)> = section.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    for (rank, (key, count)) in ranked.iter().take(TOP_GRAMS).enumerate() {
        writeln!(out, "{:>4}. {:>6}  {}", rank + 1, count, key).map_err(io_error)?;
    }
    Ok(())
}

/// Count distinct pinyin keys among `entries` (normalize output is sorted,
/// so equal keys are adjacent).
fn distinct_keys(entries: &[Entry]) -> usize {
    entries
        .windows(2)
        .filter(|pair| pair[0].pinyin != pair[1].pinyin)
        .count()
        + usize::from(!entries.is_empty())
}

/// Print the duplicate-aggregation note when there is anything to report.
fn report_duplicate_note<W: Write>(out: &mut W, duplicate_pairs: usize) -> Result<(), Error> {
    if duplicate_pairs > 0 {
        report(
            out,
            &format!(
                "note: {duplicate_pairs} duplicate (pinyin,hanzi) pair(s) aggregated by freq sum"
            ),
        )?;
    }
    Ok(())
}

/// Print the highest-frequency entries (stable tiebreak on pinyin, hanzi).
fn write_top_entries<W: Write>(out: &mut W, entries: &[Entry]) -> Result<(), Error> {
    writeln!(out, "top {TOP_COUNT} by freq:").map_err(io_error)?;
    if entries.is_empty() {
        return writeln!(out, "  (none)").map_err(io_error);
    }
    let mut ranked: Vec<&Entry> = entries.iter().collect();
    ranked.sort_by(|a, b| {
        b.freq
            .cmp(&a.freq)
            .then_with(|| a.pinyin.cmp(&b.pinyin))
            .then_with(|| a.hanzi.cmp(&b.hanzi))
    });
    for (rank, entry) in ranked.iter().take(TOP_COUNT).enumerate() {
        writeln!(
            out,
            "{:>4}. {:>6}  {}\t{}",
            rank + 1,
            entry.freq,
            entry.pinyin,
            entry.hanzi
        )
        .map_err(io_error)?;
    }
    Ok(())
}

/// Print a few entries in file order as sample TSV lines.
fn write_sample_entries<W: Write>(out: &mut W, entries: &[Entry]) -> Result<(), Error> {
    let shown = entries.len().min(SAMPLE_COUNT);
    writeln!(out, "first {shown} entries (file order):").map_err(io_error)?;
    for entry in entries.iter().take(SAMPLE_COUNT) {
        writeln!(out, "  {}\t{}\t{}", entry.pinyin, entry.hanzi, entry.freq).map_err(io_error)?;
    }
    Ok(())
}

/// Read and deserialize a `.ior` file.
fn load_ior(path: &str) -> Result<Vec<Entry>, Error> {
    let bytes = read_bytes(path)?;
    format::deserialize(&bytes).map_err(|err| Error::Format(format!("{path}: {err}")))
}

fn read_text(path: &str) -> Result<String, Error> {
    fs::read_to_string(path).map_err(|err| Error::Io(format!("cannot read '{path}': {err}")))
}

fn read_bytes(path: &str) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|err| Error::Io(format!("cannot read '{path}': {err}")))
}

fn write_bytes(path: &str, bytes: &[u8]) -> Result<(), Error> {
    fs::write(path, bytes).map_err(|err| Error::Io(format!("cannot write '{path}': {err}")))
}

fn report<W: Write>(out: &mut W, line: &str) -> Result<(), Error> {
    writeln!(out, "{line}").map_err(io_error)
}

fn io_error(err: std::io::Error) -> Error {
    Error::Io(err.to_string())
}
