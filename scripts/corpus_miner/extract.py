"""Statistical Chinese n-gram + technical/mixed-script term miner.

Pure functions only. Loads known vocabulary from `.ior` (v1/v2) or `.tsv`
dictionaries plus existing `lexicon.tsv`, extracts out-of-vocabulary Chinese
multi-character terms via PMI + neighbor branching entropy + substring
dominance pruning, extracts CamelCase / hyphenated / mixed-script / acronym
terms, and collects sanitized short context snippets.
"""

from __future__ import annotations

import math
import re
from collections import Counter, defaultdict
from typing import Any

from corpus_miner.known import is_known_term, load_known_terms

CJK_RUN_RE = re.compile(r"[\u4e00-\u9fff]+")

# Mixed CJK + ASCII/digit compounds like "Qwen3模型", "A100显卡", "C++插件".
MIXED_TERM_RE = re.compile(
    r"(?:[A-Za-z][A-Za-z0-9.+#-]{1,14}[\u4e00-\u9fff]{1,6}|"
    r"[\u4e00-\u9fff]{1,4}[A-Z][A-Za-z0-9.+#-]{1,12})"
)

# CamelCase / PascalCase / hyphenated-tech / letter+digit product names
# (skips CLI `--flag` names and preserves decimal versions like Qwen3-ASR-1.7B).
TECH_TERM_RE = re.compile(
    r"(?<![A-Za-z0-9_-])(?:"
    r"[A-Za-z][A-Za-z0-9]*(?:-[A-Za-z0-9]+(?:\.[0-9]+[A-Za-z]*)?){1,3}|"
    r"[A-Z][a-z]+[A-Z][A-Za-z0-9]*|"
    r"[a-z]{2,}[A-Z][A-Za-z0-9]*|"
    r"[A-Za-z]{2,}[0-9]+(?:\.[0-9]+)?[A-Za-z0-9]*|"
    r"[A-Z]{2,8}"
    r")(?![A-Za-z0-9_-])"
)

# Functional Chinese edge characters that rarely start/end a real noun/term.
CJK_EDGE_STOPS: frozenset[str] = frozenset(
    "的了在是和与或将把被从到对为于中上下不也都就可"
    "能会要这那该其以及等如若并且但而很更最每各"
    "个种些无有用使让给由按经向已正再还只非未所之"
    "吗呢吧啊呀哦嗯嘛着过把得地仍需仅均即待本此某"
    "他她它我你们前后内外里时处者"
)

# Functional particles/conjunctions that split clauses rather than glue a term.
CJK_INNER_STOPS: frozenset[str] = frozenset("的了和与或并且仍需仅把被")

ASCII_STOPWORDS: frozenset[str] = frozenset(
    {
        "THE",
        "AND",
        "FOR",
        "NOT",
        "ALL",
        "GET",
        "SET",
        "ADD",
        "RUN",
        "USE",
        "NEW",
        "OLD",
        "END",
        "OUT",
        "ERR",
        "OK",
        "NO",
        "YES",
        "ON",
        "OFF",
        "IN",
        "TO",
        "OF",
        "BY",
        "AS",
        "IF",
        "OR",
        "IS",
        "BE",
        "DO",
        "AT",
        "TODO",
        "NOTE",
        "FIXME",
        "WARN",
        "INFO",
        "DEBUG",
        "ERROR",
        "TRUE",
        "FALSE",
        "NONE",
        "NULL",
        "HTTP",
        "HTTPS",
        "JSON",
        "HTML",
        "TEXT",
        "FILE",
        "PATH",
        "DIR",
        "ARGS",
        "UTF",
        "UTF8",
        "SHA256",
        "MD5",
        "README",
        "LICENSE",
        "PASS",
        "FAIL",
        "SKIP",
        "HEAD",
        "MAIN",
        "EXIT",
    }
)


def _neighbor_entropy(counts: dict[str, int]) -> float:
    total = sum(counts.values())
    if total <= 0:
        return 0.0
    # Treat boundary sentinel '\0' occurrences as modestly diverse so terms that
    # repeatedly appear in headings/bullet lists are not crushed to 0 entropy.
    boundary = counts.get("\0", 0)
    non_boundary = [(k, v) for k, v in counts.items() if k != "\0"]
    ent = 0.0
    for _, v in non_boundary:
        p = v / total
        ent -= p * math.log2(p)
    if boundary > 0:
        # Spread boundary occurrences across up to 4 virtual boundary slots.
        slots = min(boundary, 4)
        p_slot = (boundary / slots) / total
        ent -= slots * p_slot * math.log2(p_slot)
    return ent


def _mine_cjk_terms(
    lines: list[str],
    exact: set[str],
    min_freq: int,
    min_pmi: float,
    max_len: int = 6,
) -> list[dict[str, Any]]:
    counts: Counter[str] = Counter()
    left_nb: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    right_nb: dict[str, dict[str, int]] = defaultdict(lambda: defaultdict(int))
    total_chars = 0

    for line in lines:
        for run in CJK_RUN_RE.findall(line):
            rlen = len(run)
            total_chars += rlen
            for i in range(rlen):
                counts[run[i]] += 1
                upper = min(max_len, rlen - i)
                for n in range(2, upper + 1):
                    gram = run[i : i + n]
                    counts[gram] += 1
                    lch = run[i - 1] if i > 0 else "\0"
                    rch = run[i + n] if i + n < rlen else "\0"
                    left_nb[gram][lch] += 1
                    right_nb[gram][rch] += 1

    if total_chars == 0:
        return []

    raw_cands: list[dict[str, Any]] = []
    for gram, freq in counts.items():
        n = len(gram)
        if n < 2 or freq < min_freq:
            continue
        if gram in exact:
            continue
        if gram[0] in CJK_EDGE_STOPS or gram[-1] in CJK_EDGE_STOPS:
            continue
        if any(ch in CJK_INNER_STOPS for ch in gram[1:-1]):
            continue
        # Reject trivial repeated single characters like "哈哈哈哈".
        if len(set(gram)) == 1:
            continue

        min_split_pmi = float("inf")
        for k in range(1, n):
            left_c = counts[gram[:k]]
            right_c = counts[gram[k:]]
            if left_c == 0 or right_c == 0:
                min_split_pmi = 0.0
                break
            pmi = math.log2((freq * total_chars) / (left_c * right_c))
            if pmi < min_split_pmi:
                min_split_pmi = pmi
        if min_split_pmi < min_pmi:
            continue

        h_left = _neighbor_entropy(left_nb[gram])
        h_right = _neighbor_entropy(right_nb[gram])
        min_ent = min(h_left, h_right)
        avg_ent = 0.5 * (h_left + h_right)
        if min_ent < 0.25 and avg_ent < 0.55:
            continue

        score = (
            math.log2(freq + 1.0)
            * (1.0 + 0.20 * min(min_split_pmi, 10.0))
            * (0.5 + 0.5 * min(min_ent, 2.5))
        )
        raw_cands.append(
            {
                "term": gram,
                "kind": "cjk",
                "freq": freq,
                "pmi": round(min_split_pmi, 2),
                "entropy": round(min_ent, 2),
                "score": round(score, 3),
            }
        )

    # Substring dominance pruning: drop fragments shadowed by a longer phrase of ~same freq.
    by_len_desc = sorted(raw_cands, key=lambda c: (-len(c["term"]), -c["freq"], -c["score"]))
    kept: list[dict[str, Any]] = []
    for cand in by_len_desc:
        term = cand["term"]
        freq = cand["freq"]
        shadowed = any(
            term in longer["term"] and freq <= longer["freq"] * 1.25 for longer in kept
        )
        if not shadowed:
            kept.append(cand)

    # Also prune noisy superstrings whose internal core is already kept at higher frequency
    # and whose extra edge adds no cohesion.
    pruned: list[dict[str, Any]] = []
    kept_map = {c["term"]: c for c in kept}
    for cand in kept:
        t = cand["term"]
        if len(t) >= 4:
            sub_hit = any(
                t[a:b] in kept_map
                and kept_map[t[a:b]]["freq"] >= cand["freq"] * 2.0
                and cand["pmi"] < kept_map[t[a:b]]["pmi"] * 0.65
                for a in range(len(t))
                for b in range(a + 2, len(t) + 1)
                if (b - a) < len(t)
            )
            if sub_hit:
                continue
        pruned.append(cand)
    return pruned


def _is_valid_tech_token(tok: str) -> bool:
    if len(tok) < 2 or len(tok) > 28:
        return False
    upper = tok.upper()
    if upper in ASCII_STOPWORDS:
        return False
    # Reject pure version tags like "v1", "v2", "01-1", or pure hex strings.
    if re.fullmatch(r"[vV]\d+(?:\.\d+)*", tok):
        return False
    if re.fullmatch(r"[0-9a-fA-F]{6,}", tok):
        return False
    if tok.startswith("-") or tok.endswith("-"):
        return False
    # Reject plain all-lowercase hyphenated English noise unless contains digits or tech markers.
    if "-" in tok and tok.islower() and not any(ch.isdigit() for ch in tok):
        parts = tok.split("-")
        if len(parts) > 3 or any(len(p) < 2 for p in parts):
            return False
    return True


def _mine_tech_terms(
    lines: list[str],
    exact: set[str],
    lower_ascii: set[str],
    min_freq: int,
) -> list[dict[str, Any]]:
    counts: Counter[str] = Counter()
    kinds: dict[str, str] = {}
    for line in lines:
        for m in MIXED_TERM_RE.finditer(line):
            tok = m.group(0).strip("-._+")
            if 2 <= len(tok) <= 20 and not is_known_term(tok, exact, lower_ascii):
                counts[tok] += 1
                kinds[tok] = "mixed"
        for m in TECH_TERM_RE.finditer(line):
            tok = m.group(0)
            if _is_valid_tech_token(tok) and not is_known_term(tok, exact, lower_ascii):
                counts[tok] += 1
                kinds.setdefault(tok, "tech")

    # Collapse case-variant duplicates while keeping the most frequent casing.
    by_lower: dict[str, list[tuple[str, int]]] = defaultdict(list)
    for tok, freq in counts.items():
        by_lower[tok.lower()].append((tok, freq))

    out: list[dict[str, Any]] = []
    for variants in by_lower.values():
        variants.sort(key=lambda item: (-item[1], item[0]))
        canonical = variants[0][0]
        total_freq = sum(f for _, f in variants)
        if total_freq < min_freq:
            continue
        kind = kinds.get(canonical, "tech")
        has_shape = any(c.isupper() for c in canonical) or "-" in canonical or any(c.isdigit() for c in canonical)
        weight = 3.6 if kind == "mixed" else (3.1 if has_shape else 2.2)
        score = math.log2(total_freq + 1.0) * weight
        out.append(
            {
                "term": canonical,
                "kind": kind,
                "freq": total_freq,
                "pmi": 0.0,
                "entropy": 0.0,
                "score": round(score, 3),
            }
        )
    return out


def _collect_examples(
    lines: list[str],
    terms: list[str],
    max_examples: int = 2,
    snippet_chars: int = 72,
) -> dict[str, list[str]]:
    examples: dict[str, list[str]] = {t: [] for t in terms}
    remaining = set(terms)
    for line in lines:
        if not remaining:
            break
        for term in list(remaining):
            pos = line.find(term)
            if pos < 0:
                continue
            half = max(12, (snippet_chars - len(term)) // 2)
            start = max(0, pos - half)
            end = min(len(line), pos + len(term) + half)
            snippet = line[start:end].strip()
            if start > 0:
                snippet = "…" + snippet
            if end < len(line):
                snippet = snippet + "…"
            if snippet not in examples[term]:
                examples[term].append(snippet)
                if len(examples[term]) >= max_examples:
                    remaining.discard(term)
    return examples


def mine_corpus_terms(
    lines: list[str],
    known_exact: set[str],
    known_lower_ascii: set[str],
    min_freq: int = 2,
    top_n: int = 60,
    min_pmi: float = 1.5,
) -> list[dict[str, Any]]:
    """Mines ranked out-of-vocabulary CJK and tech/mixed terms with context snippets."""
    cjk = _mine_cjk_terms(lines, known_exact, min_freq=min_freq, min_pmi=min_pmi)
    tech = _mine_tech_terms(lines, known_exact, known_lower_ascii, min_freq=min_freq)
    combined = cjk + tech
    combined.sort(key=lambda c: (-c["score"], -c["freq"], c["term"]))
    selected = combined[: max(1, top_n)]
    examples = _collect_examples(lines, [c["term"] for c in selected])
    result: list[dict[str, Any]] = []
    for item in selected:
        result.append(
            {
                **item,
                "examples": examples.get(item["term"], []),
                "pinyins": [],
                "aliases": [],
                "description": "",
                "tags": [],
            }
        )
    return result
