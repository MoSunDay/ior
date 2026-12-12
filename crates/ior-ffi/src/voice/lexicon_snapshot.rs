//! Immutable voice-pipeline snapshot of the personal lexicon (`04-4`).
//!
//! Cloned via a single `Arc::clone` when a recording starts so live preview
//! rounds, final ASR/post-processing, and future Lexicon-RAG (`05-1`) never
//! contend on main-thread engine state and never interrupt an in-flight
//! recording when `lexicon.tsv` reloads.

use std::sync::Arc;

use engine_core::annotator::{self, PinyinAnnotator};
use engine_core::config::FuzzyConfig;
use engine_core::dict::Dictionary;
use engine_core::lexicon::{self, Lexicon, LexiconEntry};
use engine_core::lexicon_rag::{self, LexiconRagIndex, RagBudget, DEFAULT_RAG_MAX_ALWAYS};
use engine_core::voice_correct::{self, MatchKind, VoiceCorrector};
use llm::prompt::LexiconHint;

use crate::engine_state::IorEngine;

use super::settings::VoiceSettings;
use super::worker;

/// Frozen read-only lexicon bundle shared across live & final worker threads.
#[derive(Debug)]
pub struct VoiceLexiconSnapshot {
    /// Ordered hotword terms eligible for `voice_asr` (pinned & highest priority first).
    pub hotwords: Vec<String>,
    /// Pre-compiled L1 alias + L2 phonetic/fuzzy deterministic corrector.
    pub corrector: VoiceCorrector,
    /// Shared static dictionary used for word-boundary & common-word guards.
    pub static_dict: Arc<Dictionary>,
    /// Shared offline pinyin annotator built from `static_dict`.
    pub annotator: Arc<PinyinAnnotator>,
    /// Personal entries eligible for LLM polish semantic retrieval (`05-1`).
    pub llm_entries: Vec<LexiconEntry>,
    /// Pre-compiled Lexicon-RAG index over `llm_entries` for `< 2 ms` Top-K lookup.
    pub rag_index: LexiconRagIndex,
}

/// Builds a fresh immutable snapshot from `lex` + shared dictionary/annotator.
/// Returns `None` when the personal lexicon has no enabled voice entries so
/// out-of-the-box sessions incur zero extra work.
pub fn build_snapshot(
    lex: &Lexicon,
    static_dict: Arc<Dictionary>,
    annotator: Arc<PinyinAnnotator>,
    user_fuzzy: FuzzyConfig,
) -> Option<Arc<VoiceLexiconSnapshot>> {
    let asr_entries = lexicon::voice_asr_entries(lex);
    let llm_entries: Vec<LexiconEntry> = lexicon::voice_llm_entries(lex)
        .into_iter()
        .cloned()
        .collect();
    if asr_entries.is_empty() && llm_entries.is_empty() {
        return None;
    }
    let hotwords: Vec<String> = asr_entries.into_iter().map(|e| e.term.clone()).collect();
    let corrector = voice_correct::build_corrector(lex, &annotator, user_fuzzy);
    let rag_index = lexicon_rag::build_rag_index_from_entries(&llm_entries, &annotator, user_fuzzy);
    Some(Arc::new(VoiceLexiconSnapshot {
        hotwords,
        corrector,
        static_dict,
        annotator,
        llm_entries,
        rag_index,
    }))
}

/// Rebuilds the immutable [`VoiceLexiconSnapshot`] from `engine.session.lexicon`
/// and hot-swaps it onto `engine.voice` without interrupting an in-flight
/// recording (upcoming sessions pick it up immediately).
pub fn sync_engine_voice_lexicon(engine: &mut IorEngine) {
    if !engine.user_config.dict.personal_lexicon || lexicon::is_empty(&engine.session.lexicon) {
        super::set_lexicon_snapshot(&mut engine.voice, None);
        return;
    }
    let dict_arc = Arc::clone(
        engine
            .voice_dict_arc
            .get_or_insert_with(|| Arc::new(engine.session.dict.clone())),
    );
    let ann_arc = Arc::clone(
        engine
            .lexicon_annotator
            .get_or_insert_with(|| Arc::new(annotator::build_annotator(&dict_arc))),
    );
    let snap = build_snapshot(
        &engine.session.lexicon,
        dict_arc,
        ann_arc,
        engine.session.config.fuzzy,
    );
    super::set_lexicon_snapshot(&mut engine.voice, snap);
}

/// Returns the ordered hotwords slice for remote/local ASR requests.
pub fn hotwords_slice(settings: &VoiceSettings) -> &[String] {
    settings
        .lexicon
        .as_deref()
        .map_or(&[], |snap| snap.hotwords.as_slice())
}

/// Cached rendered polish system prompt keyed by the ordered retrieved terms
/// so consecutive live rounds with an unchanged RAG set skip re-formatting and
/// maximize llama.cpp KV-cache prefix reuse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptCache {
    pub terms: Vec<String>,
    pub prompt: String,
}

/// Retrieves relevant personal-lexicon entries for `transcript` via local
/// Lexicon-RAG (`05-1`) and injects them into `base_system` via `05-2`'s
/// anti-hallucination prompt protocol (zero prompt bloat when nothing matches).
pub fn build_polish_system_prompt(
    base_system: &str,
    snapshot: Option<&VoiceLexiconSnapshot>,
    transcript: &str,
    max_entries: usize,
    max_chars: usize,
) -> String {
    let mut none = None;
    build_polish_system_prompt_cached(
        base_system,
        snapshot,
        transcript,
        max_entries,
        max_chars,
        &mut none,
    )
}

/// Like [`build_polish_system_prompt`], reusing `cache` when the retrieved
/// ordered term set matches the previous live round.
pub fn build_polish_system_prompt_cached(
    base_system: &str,
    snapshot: Option<&VoiceLexiconSnapshot>,
    transcript: &str,
    max_entries: usize,
    max_chars: usize,
    cache: &mut Option<PromptCache>,
) -> String {
    let Some(snap) = snapshot else {
        return llm::prompt::build_system_prompt_with_lexicon(base_system, &[]);
    };
    if max_entries == 0 || max_chars == 0 || lexicon_rag::is_empty(&snap.rag_index) {
        return llm::prompt::build_system_prompt_with_lexicon(base_system, &[]);
    }
    let budget = RagBudget {
        max_entries,
        max_chars,
        max_always_entries: DEFAULT_RAG_MAX_ALWAYS.min(max_entries),
    };
    let retrieved = lexicon_rag::retrieve_relevant_entries(
        transcript,
        &snap.rag_index,
        &snap.annotator,
        budget,
    );
    let terms: Vec<String> = retrieved.iter().map(|r| r.entry.term.clone()).collect();
    if let Some(prev) = cache.as_ref() {
        if prev.terms == terms {
            return prev.prompt.clone();
        }
    }
    let rendered = if retrieved.is_empty() {
        llm::prompt::build_system_prompt_with_lexicon(base_system, &[])
    } else {
        eprintln!(
            "ior: voice lexicon-rag: injected {} entry(ies) into polish prompt",
            retrieved.len()
        );
        let hints: Vec<LexiconHint<'_>> = retrieved
            .iter()
            .map(|r| LexiconHint {
                term: &r.entry.term,
                aliases: &r.entry.aliases,
                description: &r.entry.description,
            })
            .collect();
        llm::prompt::build_system_prompt_with_lexicon(base_system, &hints)
    };
    *cache = Some(PromptCache {
        terms,
        prompt: rendered.clone(),
    });
    rendered
}

/// Applies `t2s` simplification followed by optional deterministic personal
/// lexicon correction, logging ONLY privacy-safe hit counts (never full text).
pub fn postprocess_transcript(settings: &VoiceSettings, raw: &str, stage: &str) -> String {
    postprocess_transcript_with(
        settings.lexicon_correction,
        settings.lexicon.as_deref(),
        raw,
        stage,
    )
}

/// Pure helper usable by background live threads holding an `Arc` snapshot.
pub fn postprocess_transcript_with(
    lexicon_correction: bool,
    snapshot: Option<&VoiceLexiconSnapshot>,
    raw: &str,
    stage: &str,
) -> String {
    let simplified = worker::simplify_transcript(raw);
    if !lexicon_correction {
        return simplified;
    }
    let Some(snap) = snapshot else {
        return simplified;
    };
    if voice_correct::is_empty(&snap.corrector) {
        return simplified;
    }
    let res = voice_correct::correct_transcript(
        &snap.corrector,
        &snap.static_dict,
        &snap.annotator,
        &simplified,
    );
    if !res.hits.is_empty() {
        let mut alias = 0usize;
        let mut exact = 0usize;
        let mut fuzzy = 0usize;
        for hit in &res.hits {
            match hit.kind {
                MatchKind::Alias => alias += 1,
                MatchKind::ExactPinyin => exact += 1,
                MatchKind::FuzzyPinyin => fuzzy += 1,
            }
        }
        eprintln!(
            "ior: voice lexicon ({stage}): corrected {} span(s) \
             (alias={alias}, exact={exact}, fuzzy={fuzzy})",
            res.hits.len()
        );
    }
    res.text
}
