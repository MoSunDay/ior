#!/usr/bin/env python3
"""3-tier Lexicon-RAG evaluation runner against live `node04:8081` (`05-3`).

Pure functions only (no classes). Calls the REAL compiled Rust helper
(`target/release/lexicon_rag_cli` over `data/dicts/core.ior`) so Tier 2
(`voice_corrector`) and Tier 3 (`lexicon_rag` + `llm::prompt`) use the exact
production algorithms, then benchmarks:
  - Tier 1: Raw ASR transcript baseline
  - Tier 2: ASR + deterministic `voice_corrector` (`04-3`)
  - Tier 3a: Tier 2 + LLM polish WITHOUT Lexicon-RAG (latency baseline)
  - Tier 3b: Tier 2 + LLM polish WITH Lexicon-RAG (`05-1` + `05-2`)
  - Tier 3c: Zero-hallucination stress test on 10 unrelated negative sentences
             WITH `always_llm` core terms injected in the prompt!
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from lexicon_rag_dataset import (  # noqa: E402
    ALL_LEXICON_TERMS,
    LEXICON_TSV_BASE,
    LEXICON_TSV_WITH_ALWAYS,
    NEGATIVE_CASES,
    POSITIVE_CASES,
)

BASE_SYSTEM_PROMPT = (
    "你是 ior 输入法的语音润色助手，负责把本次语音转写整理成可直接上屏的文本。\n"
    "规则：\n"
    "1. 去掉口语中的语气词、停顿词、重复和口误（如“嗯”“啊”“那个”“就是说”），不改变原意。\n"
    "2. 理顺语序并补全标点，输出完整、流畅的中文文本；保留用户所说的专有名词、数字和中英混排。\n"
    "3. 保留原意：不补充信息、不臆造事实、不作答——即使转写是问句，也只整理问句本身。\n"
    "4. 只输出整理后的文本：不解释、不加引号、不加任何前缀或后缀。"
)

PUNCT_RE = re.compile(r"[^0-9A-Za-z\u4e00-\u9fff]+")


def normalize_for_cer(text: str) -> str:
    return PUNCT_RE.sub("", text).lower()


def levenshtein(a: str, b: str) -> int:
    if a == b:
        return 0
    if not a:
        return len(b)
    if not b:
        return len(a)
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def unescape_field(s: str) -> str:
    out: list[str] = []
    i = 0
    while i < len(s):
        if s[i] == "\\" and i + 1 < len(s):
            nxt = s[i + 1]
            out.append("\n" if nxt == "n" else "\t" if nxt == "t" else nxt)
            i += 2
        else:
            out.append(s[i])
            i += 1
    return "".join(out)


def run_rust_pipeline(
    bin_path: Path,
    dict_path: Path,
    lexicon_tsv: str,
    raw_lines: list[str],
    max_entries: int,
    max_chars: int,
) -> list[dict[str, Any]]:
    with tempfile.NamedTemporaryFile("w", suffix=".tsv", encoding="utf-8", delete=False) as tf:
        tf.write(lexicon_tsv)
        lex_path = Path(tf.name)
    try:
        proc = subprocess.run(
            [str(bin_path), str(dict_path), str(lex_path), str(max_entries), str(max_chars)],
            input="\n".join(raw_lines) + "\n",
            capture_output=True,
            text=True,
            check=True,
        )
    finally:
        lex_path.unlink(missing_ok=True)
    rows: list[dict[str, Any]] = []
    for line in proc.stdout.splitlines():
        cols = line.split("\t")
        rows.append(
            {
                "tier2": unescape_field(cols[0]),
                "corr_us": int(cols[1]),
                "rag_us": int(cols[2]),
                "rag_count": int(cols[3]),
                "rag_terms": [t for t in unescape_field(cols[4]).split("|") if t],
                "system_prompt": unescape_field(cols[5]),
            }
        )
    return rows


def call_llm(
    endpoint: str,
    model: str,
    system_prompt: str,
    transcript: str,
    timeout_s: float = 30.0,
) -> tuple[float, str]:
    payload = {
        "model": model,
        "temperature": 0.0,
        "max_tokens": 256,
        "chat_template_kwargs": {"enable_thinking": False},
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": transcript},
        ],
    }
    req = urllib.request.Request(
        endpoint,
        data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        headers={"Content-Type": "application/json; charset=utf-8"},
        method="POST",
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    t0 = time.monotonic()
    with opener.open(req, timeout=timeout_s) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    ms = (time.monotonic() - t0) * 1000.0
    content = (data.get("choices") or [{}])[0].get("message", {}).get("content", "")
    return ms, str(content).strip()


def percentile(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    idx = min(len(ordered) - 1, max(0, int(round((p / 100.0) * (len(ordered) - 1)))))
    return round(ordered[idx], 1)


def score_tier(cases: tuple[dict[str, Any], ...], outputs: list[str]) -> dict[str, Any]:
    total_terms = 0
    hit_terms = 0
    ref_chars = 0
    edit_errs = 0
    by_kind: dict[str, list[int]] = {}
    for case, hyp in zip(cases, outputs):
        ref = str(case["ref"])
        r_norm = normalize_for_cer(ref)
        h_norm = normalize_for_cer(hyp)
        ref_chars += len(r_norm)
        edit_errs += levenshtein(r_norm, h_norm)
        kind = str(case.get("kind", "all"))
        by_kind.setdefault(kind, [0, 0])
        for term in case.get("terms", []):
            total_terms += 1
            by_kind[kind][1] += 1
            if str(term) in hyp:
                hit_terms += 1
                by_kind[kind][0] += 1
    return {
        "term_hits": hit_terms,
        "term_total": total_terms,
        "term_recall": round(hit_terms / max(1, total_terms), 4),
        "cer": round(edit_errs / max(1, ref_chars), 4),
        "by_kind": {k: f"{v[0]}/{v[1]}" for k, v in by_kind.items()},
    }


def check_hallucinations(cases: tuple[dict[str, Any], ...], outputs: list[str]) -> list[dict[str, Any]]:
    bad: list[dict[str, Any]] = []
    for case, hyp in zip(cases, outputs):
        raw = str(case["raw"])
        inserted = [t for t in ALL_LEXICON_TERMS if t in hyp and t not in raw]
        if inserted:
            bad.append({"id": case["id"], "raw": raw, "hyp": hyp, "inserted": inserted})
    return bad


def resolve_model(endpoint: str, explicit_model: str) -> str:
    if explicit_model and explicit_model != "auto":
        return explicit_model
    models_url = endpoint.split("/v1/")[0] + "/v1/models"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(models_url, timeout=10) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    return str(data["data"][0]["id"])


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--endpoint", default="http://node04:8081/v1/chat/completions")
    parser.add_argument("--model", default="auto")
    parser.add_argument("--dict", default=str(REPO_ROOT / "data" / "dicts" / "core.ior"))
    parser.add_argument("--bin", default=str(REPO_ROOT / "target" / "release" / "lexicon_rag_cli"))
    parser.add_argument("--max-entries", type=int, default=24)
    parser.add_argument("--max-chars", type=int, default=1200)
    parser.add_argument("--out", default=None)
    args = parser.parse_args()

    model = resolve_model(args.endpoint, args.model)
    bin_path = Path(args.bin)
    dict_path = Path(args.dict)

    pos_raw = [str(c["raw"]) for c in POSITIVE_CASES]
    neg_raw = [str(c["raw"]) for c in NEGATIVE_CASES]

    pos_rust = run_rust_pipeline(bin_path, dict_path, LEXICON_TSV_BASE, pos_raw, args.max_entries, args.max_chars)
    neg_rust_base = run_rust_pipeline(bin_path, dict_path, LEXICON_TSV_BASE, neg_raw, args.max_entries, args.max_chars)
    neg_rust_stress = run_rust_pipeline(
        bin_path, dict_path, LEXICON_TSV_WITH_ALWAYS, neg_raw, args.max_entries, args.max_chars
    )

    # Warmup call so llama.cpp KV/GPU state is warm before timing.
    call_llm(args.endpoint, model, BASE_SYSTEM_PROMPT, "你好。")

    tier3a_pos, lat_3a = [], []
    tier3b_pos, lat_3b = [], []
    details: list[dict[str, Any]] = []
    for case, rr in zip(POSITIVE_CASES, pos_rust):
        ms_a, out_a = call_llm(args.endpoint, model, BASE_SYSTEM_PROMPT, rr["tier2"])
        ms_b, out_b = call_llm(args.endpoint, model, rr["system_prompt"], rr["tier2"])
        lat_3a.append(ms_a)
        lat_3b.append(ms_b)
        tier3a_pos.append(out_a)
        tier3b_pos.append(out_b)
        details.append(
            {
                "id": case["id"],
                "kind": case["kind"],
                "raw": case["raw"],
                "tier2": rr["tier2"],
                "tier3a_base_llm": out_a,
                "tier3b_rag_llm": out_b,
                "ref": case["ref"],
                "rag_terms": rr["rag_terms"],
                "ms_3a": round(ms_a, 1),
                "ms_3b": round(ms_b, 1),
            }
        )

    neg_3b, neg_3c = [], []
    lat_neg_b, lat_neg_c = [], []
    for rr_b, rr_c in zip(neg_rust_base, neg_rust_stress):
        ms_b, out_b = call_llm(args.endpoint, model, rr_b["system_prompt"], rr_b["tier2"])
        ms_c, out_c = call_llm(args.endpoint, model, rr_c["system_prompt"], rr_c["tier2"])
        lat_neg_b.append(ms_b)
        lat_neg_c.append(ms_c)
        neg_3b.append(out_b)
        neg_3c.append(out_c)

    summary = {
        "endpoint": args.endpoint,
        "model": model,
        "budget": {"max_entries": args.max_entries, "max_chars": args.max_chars},
        "rust_local_us": {
            "corr_avg": round(sum(r["corr_us"] for r in pos_rust) / len(pos_rust), 1),
            "rag_avg": round(sum(r["rag_us"] for r in pos_rust) / len(pos_rust), 1),
        },
        "tier1_raw": score_tier(POSITIVE_CASES, pos_raw),
        "tier2_corrector": score_tier(POSITIVE_CASES, [r["tier2"] for r in pos_rust]),
        "tier3a_llm_no_rag": score_tier(POSITIVE_CASES, tier3a_pos),
        "tier3b_llm_rag": score_tier(POSITIVE_CASES, tier3b_pos),
        "latency_ms": {
            "tier3a_p50": percentile(lat_3a, 50),
            "tier3a_p95": percentile(lat_3a, 95),
            "tier3b_p50": percentile(lat_3b, 50),
            "tier3b_p95": percentile(lat_3b, 95),
            "delta_p50_ms": round(percentile(lat_3b, 50) - percentile(lat_3a, 50), 1),
            "delta_p95_ms": round(percentile(lat_3b, 95) - percentile(lat_3a, 95), 1),
            "neg_stress_p50": percentile(lat_neg_c, 50),
            "neg_stress_p95": percentile(lat_neg_c, 95),
        },
        "negatives": {
            "tier2_hallucinations": check_hallucinations(NEGATIVE_CASES, [r["tier2"] for r in neg_rust_base]),
            "tier3b_zero_rag_hallucinations": check_hallucinations(NEGATIVE_CASES, neg_3b),
            "tier3c_always_llm_stress_hallucinations": check_hallucinations(NEGATIVE_CASES, neg_3c),
            "tier3b_neg_cer": score_tier(NEGATIVE_CASES, neg_3b)["cer"],
            "tier3c_neg_cer": score_tier(NEGATIVE_CASES, neg_3c)["cer"],
        },
    }
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    if args.out:
        Path(args.out).write_text(
            json.dumps({"summary": summary, "details": details, "neg_3b": neg_3b, "neg_3c": neg_3c}, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
