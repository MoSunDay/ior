"""Offline auto-annotation, optional local LLM enrichment, and draft export.

Pure functions only. Default path is 100% offline: uses `libior_engine.so`
(`01-2` offline annotator) via `ior_lexicon_backend` to generate canonical
pinyins. Only when the user explicitly opts in (`--enrich-llm`) does it send
candidate terms + already-sanitized short snippets to the configured local
`[llm]` endpoint to suggest `description` and homophone `aliases`.
"""

from __future__ import annotations

import ipaddress
import json
import os
import re
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, Callable, Optional

from ior_lexicon_backend import (
    annotate_term,
    close_lexicon_store,
    import_text,
    notify_live_reload,
    open_lexicon_store,
)

DEFAULT_LLM_CONFIG: dict[str, Any] = {
    "enabled": True,
    "endpoint": "http://node04:8081/v1/chat/completions",
    "model": "Qwen3.8-27B",
    "api_key": "",
    "api_key_env": "IOR_LLM_API_KEY",
    "timeout_ms": 30_000,
    "disable_thinking": True,
}

ENRICH_SYSTEM_PROMPT = (
    "你是中文输入法个人词库整理助手。根据给出的候选专有名词和简短上下文，"
    "为每个词补充：1) description：不超过24字的简明中文含义；"
    "2) aliases：0到3个语音识别最常见的同音或近音误听写法（无则返回空数组）。"
    "严格只输出 JSON 数组，格式为 "
    '[{"term":"原词","description":"...","aliases":["..."]}]，不要输出任何额外解释。'
)

FENCE_RE = re.compile(r"^```(?:json)?\s*|\s*```$", re.IGNORECASE)


def _clean_field(text: str, max_len: int = 80) -> str:
    cleaned = text.replace("\t", " ").replace("\r", " ").replace("\n", " ").replace("|", " ")
    return " ".join(cleaned.split())[:max_len]


def _fallback_ascii_pinyin(term: str) -> list[str]:
    letters = "".join(ch.lower() for ch in term if ch.isascii() and ch.isalpha())
    return [letters] if letters else []


def annotate_candidates(
    candidates: list[dict[str, Any]],
    data_dir: Optional[str] = None,
    bundle_data_dir: Optional[str] = None,
    lib_path: Optional[str] = None,
) -> list[dict[str, Any]]:
    """Annotates mined terms using `libior_engine.so` (falls back cleanly if absent)."""
    store: Optional[dict[str, Any]] = None
    try:
        store = open_lexicon_store(
            data_dir=data_dir,
            bundle_data_dir=bundle_data_dir,
            lib_path=lib_path,
        )
    except Exception:
        store = None

    enriched: list[dict[str, Any]] = []
    try:
        for item in candidates:
            term = item["term"]
            pinyins: list[str] = list(item.get("pinyins") or [])
            if not pinyins:
                if store is not None:
                    cands, _err = annotate_term(store, term)
                    pinyins = cands[:2]
                if not pinyins:
                    pinyins = _fallback_ascii_pinyin(term)
            enriched.append({**item, "pinyins": pinyins})
    finally:
        if store is not None:
            close_lexicon_store(store)
    return enriched


def load_llm_config(config_path: Optional[Path] = None) -> dict[str, Any]:
    """Loads `[llm]` from user's `config.toml`, falling back to ior defaults."""
    cfg = dict(DEFAULT_LLM_CONFIG)
    path = config_path
    if path is None:
        xdg = os.environ.get("XDG_CONFIG_HOME")
        base = Path(xdg) if xdg else Path.home() / ".config"
        path = base / "ior" / "config.toml"
    if path.exists():
        try:
            parsed = tomllib.loads(path.read_text(encoding="utf-8"))
            llm = parsed.get("llm")
            if isinstance(llm, dict):
                for key in DEFAULT_LLM_CONFIG:
                    if key in llm:
                        cfg[key] = llm[key]
        except Exception:
            pass
    return cfg


def is_local_or_lan_url(url: str) -> bool:
    """Returns True for localhost, private/LAN IPs, `.local`, and bare hostnames like `node04`."""
    host = (urllib.parse.urlparse(url).hostname or "").strip().lower()
    if not host:
        return False
    if host in ("localhost", "127.0.0.1", "::1") or host.endswith(".local") or "." not in host:
        return True
    try:
        ip = ipaddress.ip_address(host)
        return ip.is_private or ip.is_loopback or ip.is_link_local
    except ValueError:
        return False


def _resolve_api_key(llm_cfg: dict[str, Any]) -> str:
    direct = str(llm_cfg.get("api_key") or "").strip()
    if direct:
        return direct
    env_name = str(llm_cfg.get("api_key_env") or "").strip()
    return os.environ.get(env_name, "").strip() if env_name else ""


def _post_chat_completion(
    llm_cfg: dict[str, Any],
    user_content: str,
) -> str:
    endpoint = str(llm_cfg["endpoint"])
    payload: dict[str, Any] = {
        "model": str(llm_cfg["model"]),
        "temperature": 0.1,
        "max_tokens": 768,
        "messages": [
            {"role": "system", "content": ENRICH_SYSTEM_PROMPT},
            {"role": "user", "content": user_content},
        ],
    }
    if llm_cfg.get("disable_thinking", True):
        payload["chat_template_kwargs"] = {"enable_thinking": False}
    headers = {"Content-Type": "application/json; charset=utf-8", "Accept": "application/json"}
    api_key = _resolve_api_key(llm_cfg)
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"
    req = urllib.request.Request(
        endpoint,
        data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        headers=headers,
        method="POST",
    )
    opener = (
        urllib.request.build_opener(urllib.request.ProxyHandler({}))
        if is_local_or_lan_url(endpoint)
        else urllib.request.build_opener()
    )
    timeout_s = max(2.0, float(llm_cfg.get("timeout_ms", 30_000)) / 1000.0)
    with opener.open(req, timeout=timeout_s) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    choices = data.get("choices") or []
    if not choices:
        return "[]"
    msg = choices[0].get("message") or {}
    return str(msg.get("content") or "[]")


def _parse_llm_items(raw_content: str) -> dict[str, tuple[str, list[str]]]:
    cleaned = FENCE_RE.sub("", raw_content.strip())
    start = cleaned.find("[")
    end = cleaned.rfind("]")
    if start < 0 or end < start:
        return {}
    try:
        parsed = json.loads(cleaned[start : end + 1])
    except json.JSONDecodeError:
        return {}
    if not isinstance(parsed, list):
        return {}
    out: dict[str, tuple[str, list[str]]] = {}
    for row in parsed:
        if not isinstance(row, dict):
            continue
        term = str(row.get("term") or "").strip()
        if not term:
            continue
        desc = _clean_field(str(row.get("description") or ""), max_len=64)
        raw_aliases = row.get("aliases") or []
        aliases: list[str] = []
        if isinstance(raw_aliases, list):
            for a in raw_aliases[:3]:
                ca = _clean_field(str(a), max_len=32)
                if ca and ca != term and ca not in aliases:
                    aliases.append(ca)
        out[term] = (desc, aliases)
    return out


def enrich_with_llm(
    candidates: list[dict[str, Any]],
    llm_cfg: dict[str, Any],
    batch_size: int = 10,
    request_fn: Optional[Callable[[dict[str, Any], str], str]] = None,
) -> tuple[list[dict[str, Any]], list[str]]:
    """Optionally enriches candidates with short descriptions & homophone aliases via LLM."""
    caller = request_fn or _post_chat_completion
    warnings: list[str] = []
    updated = [dict(c) for c in candidates]
    step = max(1, int(batch_size))
    for i in range(0, len(updated), step):
        batch = updated[i : i + step]
        prompt_items = [
            {"term": c["term"], "context": (c.get("examples") or [""])[0][:72]}
            for c in batch
        ]
        user_msg = json.dumps(prompt_items, ensure_ascii=False)
        try:
            raw = caller(llm_cfg, user_msg)
            mapping = _parse_llm_items(raw)
        except Exception as exc:
            warnings.append(f"LLM enrichment batch {i // step + 1} skipped: {exc}")
            continue
        for c in batch:
            hit = mapping.get(c["term"])
            if not hit:
                continue
            desc, aliases = hit
            if desc and not c.get("description"):
                c["description"] = desc
            if aliases:
                merged = list(c.get("aliases") or [])
                for a in aliases:
                    if a not in merged:
                        merged.append(a)
                c["aliases"] = merged
    return updated, warnings


def render_lexicon_tsv(
    candidates: list[dict[str, Any]],
    default_tag: str = "mined",
    priority: int = 100,
) -> str:
    """Renders candidates as canonical `# ior-lexicon-v1` TSV importable by `02-4`/`03-1`."""
    lines = ["# ior-lexicon-v1"]
    clean_tag = _clean_field(default_tag, max_len=32)
    for item in candidates:
        term = _clean_field(str(item["term"]), max_len=64)
        if not term:
            continue
        pinyins = "|".join(_clean_field(p, 64) for p in (item.get("pinyins") or []) if p)
        aliases = "|".join(_clean_field(a, 32) for a in (item.get("aliases") or []) if a)
        tags_list = list(item.get("tags") or [])
        if clean_tag and clean_tag not in tags_list:
            tags_list.append(clean_tag)
        tags = "|".join(_clean_field(t, 32) for t in tags_list if t)
        desc = _clean_field(str(item.get("description") or ""), max_len=80)
        flags = "enabled,pinyin,voice_asr,voice_llm"
        lines.append(f"{term}\t{pinyins}\t{aliases}\t{tags}\t{desc}\t{int(priority)}\t{flags}")
    return "\n".join(lines) + "\n"


def render_json_draft(candidates: list[dict[str, Any]], meta: dict[str, Any]) -> str:
    """Renders candidates and scan metadata as formatted UTF-8 JSON."""
    return json.dumps({"meta": meta, "candidates": candidates}, ensure_ascii=False, indent=2) + "\n"


def apply_candidates_to_lexicon(
    candidates: list[dict[str, Any]],
    data_dir: Optional[str] = None,
    bundle_data_dir: Optional[str] = None,
    default_tag: str = "mined",
    priority: int = 100,
    strategy: str = "skip",
    no_reload: bool = False,
) -> tuple[str, str]:
    """Imports candidates directly into `lexicon.tsv` via C ABI and triggers live reload."""
    tsv = render_lexicon_tsv(candidates, default_tag=default_tag, priority=priority)
    store = open_lexicon_store(data_dir=data_dir, bundle_data_dir=bundle_data_dir)
    try:
        report, err = import_text(
            store,
            tsv,
            strategy=strategy,
            default_tag=default_tag,
            default_priority=priority,
            dry_run=False,
        )
    finally:
        close_lexicon_store(store)
    if not no_reload and not err:
        notify_live_reload()
    return report, err
