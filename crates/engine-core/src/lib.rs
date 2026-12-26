//! # engine-core
//!
//! Headless core of the `ior` input method engine (M0 milestone).
//!
//! Scope of M0: full-pinyin typing -> segmentation -> dictionary candidates
//! -> selection/commit, plus user-dictionary learning. A [`Session`] ties the
//! pieces together; everything else is pure functions over plain data.
//!
//! Module map:
//! - [`syllable`]: the toneless pinyin syllable table;
//! - [`segmenter`]: all/best splits of a letter run into syllables;
//! - [`config`]: fuzzy-pinyin flags, double-pinyin mode and engine settings;
//! - [`spelling`]: query-side spelling pipeline (fuzzy variants, 简拼);
//! - [`double_pinyin`]: loadable double-pinyin key tables + transform;
//! - [`dict`]: static pinyin -> hanzi dictionary (canonical keys, initials
//!   index for 简拼);
//! - [`user_dict`]: learned frequencies;
//! - [`lm`]: character n-gram language model parsed from `.gram` bytes
//!   (P2/M2b; the format spec lives in its module docs);
//! - [`beam`]/[`beam_search`]: whole-sentence beam search over the word
//!   lattice, scored by the LM (P2/M2b);
//! - [`punct`]: Chinese punctuation mapping (data-driven, paired quotes);
//! - [`decoder`]: candidate assembly for a raw input — legacy three-step
//!   path, plus the [`decoder::candidates_with_lm`] beam routing;
//! - [`session`]: key handling, preedit, commit and learning.
//!
//! Roadmap: additional fuzzy rules with the same query-side pipeline,
//! host-installed custom double-pinyin tables (builtin natural/flypy/mspy
//! tables are already bundled, see [`double_pinyin`]), simplified/
//! traditional (U) and v-mode (V) input modes in M4; corpus-level LM data
//! to replace the word-list-derived counts (P2 follow-up).

pub mod annotator;
pub mod beam;
pub mod beam_search;
pub mod byte_store;
pub mod config;
pub mod decoder;
pub mod dict;
pub mod dict_image;
mod dict_image_build;
mod dict_v2;
pub mod double_pinyin;
pub mod lexicon;
pub mod lexicon_import;
pub mod lexicon_rag;
pub mod lexicon_store;
pub mod lm;
mod lm_format;
mod lm_image;
mod prefix_image;
mod prefix_image_build;
mod prefix_index;
pub mod punct;
pub mod reorder;
pub mod segmenter;
pub mod session;
mod session_cache;
pub mod spelling;
pub mod syllable;
pub mod user_dict;
pub mod user_dict_store;
pub mod voice_correct;
pub mod width;

pub use annotator::{
    annotate_term, build_annotator, char_readings, is_cjk_ideograph, text_char_readings,
    AnnotationResult, PinyinAnnotator, DEFAULT_ANNOTATION_LIMIT,
};
pub use beam::{
    candidates as beam_candidates, candidates_with_lexicon as beam_candidates_with_lexicon,
    BeamParams, MIN_BEAM_SYLLABLES,
};
pub use byte_store::ByteStore;
pub use config::{default_config, normalize_syllable, DoublePinyin, EngineConfig, FuzzyConfig};
pub use decoder::{
    candidates as decode_candidates, candidates_full as decode_candidates_full,
    candidates_with as decode_candidates_with,
    candidates_with_lexicon as decode_candidates_with_lexicon,
    candidates_with_lm as decode_candidates_with_lm, Candidate, LEXICON_BOOST,
};
pub use dict::Dictionary;
pub use dict_image::DictEntries;
pub use double_pinyin::{parse_tsv as dp_parse_table, to_full as dp_to_full, DpTable};
pub use lexicon::{
    add_alias as lexicon_add_alias, default_scope as default_lexicon_scope, diff as diff_lexicon,
    filter_by_tag as lexicon_filter_by_tag, from_entries as lexicon_from_entries,
    get as lexicon_get, is_empty as lexicon_is_empty, len as lexicon_len,
    list_all as lexicon_list_all, list_tags as lexicon_list_tags,
    lookup_initials as lexicon_lookup_initials, lookup_pinyin as lexicon_lookup_pinyin,
    lookup_prefix as lexicon_lookup_prefix, merge as merge_lexicon, new as new_lexicon,
    new_entry as new_lexicon_entry, normalize_entry as normalize_lexicon_entry,
    normalize_pinyin_key as normalize_lexicon_pinyin, remove as lexicon_remove,
    remove_alias as lexicon_remove_alias, search as lexicon_search,
    set_enabled as lexicon_set_enabled, set_priority as lexicon_set_priority,
    stats as lexicon_stats, update_entry as lexicon_update_entry, upsert as lexicon_upsert,
    voice_asr_entries as lexicon_voice_asr_entries, voice_llm_entries as lexicon_voice_llm_entries,
    Lexicon, LexiconDiff, LexiconEntry, LexiconScope, LexiconStats,
    DEFAULT_PRIORITY as LEXICON_DEFAULT_PRIORITY,
};
pub use lexicon_import::{
    clean_text as lexicon_import_clean_text, detect_format as lexicon_detect_import_format,
    import_into_lexicon, parse_external_entries, ImportConflict, ImportFailure, ImportFormat,
    ImportOptions, ImportReport, ImportStrategy, ImportedItem, BOOST_PRIORITY_STEP,
    LARGE_IMPORT_THRESHOLD,
};
pub use lexicon_rag::{
    build_rag_index, build_rag_index_from_entries, estimate_rendered_chars,
    is_empty as rag_index_is_empty, retrieve_relevant_entries, LexiconRagIndex, RagBudget,
    RetrievalReason, RetrievedEntry, DEFAULT_RAG_MAX_ALWAYS, DEFAULT_RAG_MAX_CHARS,
    DEFAULT_RAG_MAX_ENTRIES,
};
pub use lexicon_store::{from_tsv as lexicon_from_tsv, to_tsv as lexicon_to_tsv, LEXICON_HEADER};
pub use lm::{from_gram_bytes, GramModel, BACKOFF_PENALTY, GRAM_MAGIC, GRAM_ORDER, GRAM_VERSION};
pub use punct::{map as punct_map, new as new_punct, reset as punct_reset, PunctOut, PunctState};
pub use reorder::{
    move_flat as reorder_move_flat, promote_flat as reorder_promote_flat, ReorderOutcome,
};
pub use segmenter::{best_segmentation, segmentations};
pub use session::{
    candidates as session_candidates, current_page, delete_flat, move_flat, new_session,
    new_session_with, next_page, normalized_key, page_count, preedit, prev_page, process_key,
    process_shift, promote_flat, reset as reset_session, select_flat, set_double_pinyin,
    set_lexicon, toggle_ascii_punct, DeleteOutcome, ProcessResult, Session,
};
pub use spelling::{initials_prefix, key_variants, syllable_variants};
pub use syllable::{is_syllable, SYLLABLES};
pub use user_dict::{
    absorb as absorb_user, decay as decay_user, forget as forget_user,
    is_empty as user_dict_is_empty, learn as learn_user, len as user_dict_len,
    lookup as lookup_user, new as new_user_dict, recommend_promotions, PromotionCandidate,
    UserDict, DEFAULT_PROMOTE_MIN_FREQ, SNAPSHOT_HEADER as USERDB_SNAPSHOT_HEADER,
};
pub use user_dict_store::{
    compact as compact_userdb, export_tsv as export_user_tsv,
    from_snapshot as userdb_from_snapshot, import_tsv as import_user_tsv,
    log_line as userdb_log_line, replay as replay_userdb, to_snapshot as userdb_to_snapshot,
};
pub use voice_correct::{
    build_corrector, build_corrector_with, correct_transcript, default_voice_fuzzy,
    is_empty as corrector_is_empty, CorrectionHit, CorrectionResult, MatchKind, VoiceCorrector,
    DEFAULT_COMMON_WORD_FREQ,
};
