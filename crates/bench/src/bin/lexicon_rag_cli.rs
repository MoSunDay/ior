//! Headless evaluation bridge for `scripts/lexicon_rag_eval.py` (`05-3`).
//!
//! Runs the EXACT production Rust pipeline (`voice_correct::correct_transcript`,
//! `lexicon_rag::retrieve_relevant_entries`, and
//! `llm::prompt::build_system_prompt_with_lexicon`) against a real `.ior`
//! dictionary and `lexicon.tsv`, emitting one tab-separated escaped record per
//! stdin line so Python benchmarks evaluate the exact production prompts.

use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::time::Instant;

use engine_core::annotator::build_annotator;
use engine_core::config::FuzzyConfig;
use engine_core::dict::Dictionary;
use engine_core::lexicon_rag::{
    build_rag_index, retrieve_relevant_entries, RagBudget, DEFAULT_RAG_MAX_ALWAYS,
};
use engine_core::lexicon_store;
use engine_core::voice_correct::{build_corrector, correct_transcript};
use llm::prompt::{build_system_prompt_with_lexicon, LexiconHint, SYSTEM_PROMPT};

fn escape_field(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "")
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: lexicon_rag_cli <dict.ior> <lexicon.tsv> [max_entries] [max_chars]");
        std::process::exit(1);
    }
    let dict_bytes = fs::read(&args[1]).expect("read dict.ior");
    let dict = Dictionary::from_ior_bytes(&dict_bytes).expect("parse dict.ior");
    let lex_bytes = fs::read(&args[2]).expect("read lexicon.tsv");
    let lex = lexicon_store::from_tsv(&lex_bytes).expect("parse lexicon.tsv");
    let max_entries: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(24);
    let max_chars: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1_200);

    let ann = build_annotator(&dict);
    let corrector = build_corrector(&lex, &ann, FuzzyConfig::default());
    let rag = build_rag_index(&lex, &ann, FuzzyConfig::default());
    let budget = RagBudget {
        max_entries,
        max_chars,
        max_always_entries: DEFAULT_RAG_MAX_ALWAYS.min(max_entries),
    };

    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout());
    for line in stdin.lock().lines() {
        let raw = line.expect("stdin line");
        let t0 = Instant::now();
        let corrected = correct_transcript(&corrector, &dict, &ann, &raw);
        let corr_us = t0.elapsed().as_micros();

        let t1 = Instant::now();
        let retrieved = retrieve_relevant_entries(&corrected.text, &rag, &ann, budget);
        let rag_us = t1.elapsed().as_micros();

        let hints: Vec<LexiconHint<'_>> = retrieved
            .iter()
            .map(|r| LexiconHint {
                term: &r.entry.term,
                aliases: &r.entry.aliases,
                description: &r.entry.description,
            })
            .collect();
        let prompt = build_system_prompt_with_lexicon(SYSTEM_PROMPT, &hints);
        let terms: Vec<&str> = retrieved.iter().map(|r| r.entry.term.as_str()).collect();
        writeln!(
            stdout,
            "{}\t{}\t{}\t{}\t{}\t{}",
            escape_field(&corrected.text),
            corr_us,
            rag_us,
            retrieved.len(),
            escape_field(&terms.join("|")),
            escape_field(&prompt),
        )
        .expect("write stdout");
    }
    stdout.flush().expect("flush");
}
