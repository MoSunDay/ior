//! dict-tools: standalone dictionary toolchain for the ior input method.
//!
//! This crate intentionally does NOT depend on engine-core; it owns its own
//! entry type and file formats. Later milestone glue (M1) will convert the
//! built dictionaries into the engine-core `Dictionary` representation.
//!
//! Layout:
//! - [`format`]: `Entry`, TSV parsing/rendering, `.ior` binary
//!   (de)serialization (v2 writer, v1+v2 reader), and deterministic
//!   normalization.
//! - [`varint`]: LEB128 u32 varints used by the `.ior` v2 layout.
//! - [`source`]: input auto-detection (ior TSV vs rime dict.yaml tables)
//!   and structural validation for `compile`/`validate`.
//! - [`cli`]: hand-rolled argument parsing (no clap) and command dispatch
//!   with stable exit codes (0 ok, 2 io, 3 format).

pub mod bundle;
pub mod cli;
mod cli_parse;
pub mod format;
pub mod gram;
pub mod import_cmd;
pub mod lex_cmd;
pub mod preset;
pub mod simplify;
pub mod source;
pub mod syllables;
pub mod varint;

pub use bundle::{bundle_files, BundleError, BundleOptions, BundleStats};
pub use cli::{parse_args, run, Command, USAGE};
pub use format::{deserialize, normalize, parse_tsv, serialize, to_tsv, Entry, MAGIC, VERSION};
pub use gram::{
    add_corpus_text, add_entries, bigrams, parse_gram, prune_rare, total_weight, train_counts,
    train_from_files, trigrams, unigrams, GramCounts, TrainOptions, TrainStats,
};
pub use import_cmd::{run_import, ImportCliOptions};
pub use lex_cmd::{parse_lex, run_lex, LexAction, LexCliOptions, LEX_USAGE};
pub use preset::{PresetVocab, WEIGHT_SCALE};
pub use simplify::{simplify_entries, simplify_text, Simplifier};
pub use source::{load_source, load_source_with_preset, rime_settings, RimeSettings};
