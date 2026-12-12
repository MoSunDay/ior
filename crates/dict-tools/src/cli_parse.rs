//! Argument parsers for extended `dict-tools` subcommands (`train`, `bundle`).

use crate::bundle::BundleOptions;
use crate::cli::Command;
use crate::gram::TrainOptions;

/// Parses `train <in> <out.gram> [--extra <dict>] [--corpus <txt>] [--corpus-weight N] [--min-bigram N] [--min-trigram N]`.
pub(crate) fn parse_train(args: &[String]) -> Result<Command, String> {
    let usage = "train <in> <out.gram> [--extra <dict>] [--corpus <txt>] [--corpus-weight N] [--min-bigram N] [--min-trigram N]";
    let mut pos = Vec::new();
    let mut opts = TrainOptions::default();
    let mut i = 0;
    while i < args.len() {
        let next_val = |flag: &str, idx: usize| -> Result<&String, String> {
            args.get(idx + 1)
                .ok_or_else(|| format!("{flag} needs a value: dict-tools {usage}"))
        };
        match args[i].as_str() {
            "--extra" => {
                opts.extra_dicts.push(next_val("--extra", i)?.clone());
                i += 2;
            }
            "--corpus" => {
                opts.corpora.push(next_val("--corpus", i)?.clone());
                i += 2;
            }
            "--corpus-weight" => {
                let raw = next_val("--corpus-weight", i)?;
                opts.corpus_weight = raw
                    .parse()
                    .map_err(|_| format!("invalid --corpus-weight '{raw}'"))?;
                i += 2;
            }
            "--min-bigram" => {
                let raw = next_val("--min-bigram", i)?;
                opts.min_bigram = raw
                    .parse()
                    .map_err(|_| format!("invalid --min-bigram '{raw}'"))?;
                i += 2;
            }
            "--min-trigram" => {
                let raw = next_val("--min-trigram", i)?;
                opts.min_trigram = raw
                    .parse()
                    .map_err(|_| format!("invalid --min-trigram '{raw}'"))?;
                i += 2;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}': dict-tools {usage}"));
            }
            other => {
                pos.push(other.to_string());
                i += 1;
            }
        }
    }
    let [input, output] = match pos.as_slice() {
        [a, b] => [a.clone(), b.clone()],
        _ => return Err(format!("expected: dict-tools {usage}")),
    };
    Ok(Command::Train {
        input,
        output,
        options: opts,
    })
}

/// Parses `bundle <in1> [in2 ...] -o <out.ior> [--simplify] [--lenient] [--max-len N] [--min-freq N] [--max-phrase-freq N] [--scale N]`.
pub(crate) fn parse_bundle(args: &[String]) -> Result<Command, String> {
    let usage = "bundle <in1> [in2 ...] -o <out.ior> [--simplify] [--lenient] [--max-len N] [--min-freq N] [--max-phrase-freq N] [--scale N]";
    let mut inputs = Vec::new();
    let mut output: Option<String> = None;
    let mut opts = BundleOptions::default();
    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "-o" | "--output" => {
                output = Some(
                    args.get(idx + 1)
                        .ok_or_else(|| format!("-o needs a value: dict-tools {usage}"))?
                        .clone(),
                );
                idx += 2;
            }
            "--simplify" => {
                opts.simplify = true;
                idx += 1;
            }
            "--lenient" => {
                opts.lenient = true;
                idx += 1;
            }
            "--max-len" => {
                let raw = args
                    .get(idx + 1)
                    .ok_or_else(|| format!("--max-len needs a number: dict-tools {usage}"))?;
                opts.max_len = raw
                    .parse()
                    .map_err(|_| format!("invalid --max-len '{raw}'"))?;
                idx += 2;
            }
            "--min-freq" => {
                let raw = args
                    .get(idx + 1)
                    .ok_or_else(|| format!("--min-freq needs a number: dict-tools {usage}"))?;
                opts.min_freq = raw
                    .parse()
                    .map_err(|_| format!("invalid --min-freq '{raw}'"))?;
                idx += 2;
            }
            "--max-phrase-freq" => {
                let raw = args.get(idx + 1).ok_or_else(|| {
                    format!("--max-phrase-freq needs a number: dict-tools {usage}")
                })?;
                opts.max_phrase_freq = raw
                    .parse()
                    .map_err(|_| format!("invalid --max-phrase-freq '{raw}'"))?;
                idx += 2;
            }
            "--scale" => {
                let raw = args
                    .get(idx + 1)
                    .ok_or_else(|| format!("--scale needs a number: dict-tools {usage}"))?;
                opts.scale = raw
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n >= 1)
                    .ok_or_else(|| format!("invalid --scale '{raw}' (expected >= 1)"))?;
                idx += 2;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}': dict-tools {usage}"));
            }
            other => {
                inputs.push(other.to_string());
                idx += 1;
            }
        }
    }
    if inputs.is_empty() {
        return Err(format!("expected at least one input: dict-tools {usage}"));
    }
    let output =
        output.ok_or_else(|| format!("missing required -o <out.ior>: dict-tools {usage}"))?;
    Ok(Command::Bundle {
        inputs,
        output,
        options: opts,
    })
}

/// Parses `import <in> [--lexicon <path>] [--to-ior <out.ior>] [--dict <core.ior>] [--strategy skip|overwrite|boost] [--tag <tag>] [--priority N] [--dry-run]`.
pub(crate) fn parse_import(args: &[String]) -> Result<Command, String> {
    let usage = "import <in> [--lexicon <path>] [--to-ior <out.ior>] [--dict <core.ior>] [--strategy skip|overwrite|boost] [--tag <tag>] [--priority N] [--dry-run]";
    let mut input: Option<String> = None;
    let mut lexicon_path: Option<String> = None;
    let mut to_ior: Option<String> = None;
    let mut dict_path: Option<String> = None;
    let mut import = engine_core::lexicon_import::ImportOptions::default();
    let mut idx = 0;
    while idx < args.len() {
        let next_val = |flag: &str, i: usize| -> Result<&String, String> {
            args.get(i + 1)
                .ok_or_else(|| format!("{flag} needs a value: dict-tools {usage}"))
        };
        match args[idx].as_str() {
            "--lexicon" => {
                lexicon_path = Some(next_val("--lexicon", idx)?.clone());
                idx += 2;
            }
            "--to-ior" => {
                to_ior = Some(next_val("--to-ior", idx)?.clone());
                idx += 2;
            }
            "--dict" => {
                dict_path = Some(next_val("--dict", idx)?.clone());
                idx += 2;
            }
            "--strategy" => {
                let raw = next_val("--strategy", idx)?;
                import.strategy = engine_core::lexicon_import::ImportStrategy::parse(raw)?;
                idx += 2;
            }
            "--tag" => {
                import.default_tag = next_val("--tag", idx)?.clone();
                idx += 2;
            }
            "--priority" => {
                let raw = next_val("--priority", idx)?;
                import.default_priority = raw
                    .parse()
                    .map_err(|_| format!("invalid --priority '{raw}'"))?;
                idx += 2;
            }
            "--dry-run" => {
                import.dry_run = true;
                idx += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}': dict-tools {usage}"));
            }
            other => {
                if input.replace(other.to_string()).is_some() {
                    return Err(format!(
                        "unexpected extra argument '{other}': dict-tools {usage}"
                    ));
                }
                idx += 1;
            }
        }
    }
    if lexicon_path.is_some() && to_ior.is_some() {
        return Err(format!(
            "--lexicon and --to-ior are mutually exclusive: dict-tools {usage}"
        ));
    }
    let input = input.ok_or_else(|| format!("expected: dict-tools {usage}"))?;
    Ok(Command::Import(crate::import_cmd::ImportCliOptions {
        input,
        lexicon_path,
        to_ior,
        dict_path,
        import,
    }))
}
