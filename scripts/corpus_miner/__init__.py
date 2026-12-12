"""Offline privacy-first personal corpus vocabulary miner for ior.

Pure-function package (no classes): walks local notes/docs/code comments,
strips sensitive lines and credentials, mines out-of-vocabulary Chinese
and technical/mixed terms against `core.ior` + existing `lexicon.tsv`,
auto-annotates via `libior_engine.so`, and optionally enriches short
descriptions/aliases using the user's configured local `[llm]` endpoint.
"""

from corpus_miner.enrich import (
    annotate_candidates,
    apply_candidates_to_lexicon,
    enrich_with_llm,
    load_llm_config,
    render_json_draft,
    render_lexicon_tsv,
)
from corpus_miner.extract import (
    load_known_terms,
    mine_corpus_terms,
)
from corpus_miner.sanitize import (
    collect_corpus_lines,
    extract_text_from_file,
    is_sensitive_line,
    sanitize_line,
    walk_corpus_files,
)

__all__ = [
    "annotate_candidates",
    "apply_candidates_to_lexicon",
    "collect_corpus_lines",
    "enrich_with_llm",
    "extract_text_from_file",
    "is_sensitive_line",
    "load_known_terms",
    "load_llm_config",
    "mine_corpus_terms",
    "render_json_draft",
    "render_lexicon_tsv",
    "sanitize_line",
    "walk_corpus_files",
]
