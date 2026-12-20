"""Pure-function ctypes bridge to `ior_lexicon_store_*` inside `libior_engine.so`.

Used by both the lightweight quick-add dialog (`ior_quick_add.py`) and the full
Linux GTK 3 personal lexicon settings page (`06-1`) so annotation, validation,
0600 atomic writes, import preview, and real-time reload stay single-sourced
with Rust `engine-core` / `ior-ffi`.
"""

from __future__ import annotations

import ctypes
from pathlib import Path
from typing import Any, Optional

from ior_settings_backend import find_engine_lib, reload_fcitx5_addon, reload_ior_daemon


def _bind_lexicon_lib(path: Path) -> ctypes.CDLL:
    lib = ctypes.CDLL(str(path))
    vp = ctypes.c_void_p
    cp = ctypes.c_char_p
    i32 = ctypes.c_int32
    u32 = ctypes.c_uint32

    lib.ior_lexicon_store_open.argtypes = [cp, cp]
    lib.ior_lexicon_store_open.restype = vp
    lib.ior_lexicon_store_free.argtypes = [vp]
    lib.ior_lexicon_store_free.restype = None
    lib.ior_lexicon_store_reload.argtypes = [vp]
    lib.ior_lexicon_store_reload.restype = i32
    lib.ior_lexicon_store_count.argtypes = [vp]
    lib.ior_lexicon_store_count.restype = u32

    for getter in (
        "ior_lexicon_store_path",
        "ior_lexicon_store_last_error",
        "ior_lexicon_store_tags",
        "ior_lexicon_store_stats",
    ):
        fn = getattr(lib, getter)
        fn.argtypes = [vp]
        fn.restype = cp

    lib.ior_lexicon_store_list_tsv.argtypes = [vp, cp, cp]
    lib.ior_lexicon_store_list_tsv.restype = cp
    lib.ior_lexicon_store_annotate.argtypes = [vp, cp]
    lib.ior_lexicon_store_annotate.restype = cp

    lib.ior_lexicon_store_upsert.argtypes = [vp, cp, cp, cp, cp, cp, u32, cp]
    lib.ior_lexicon_store_upsert.restype = i32
    lib.ior_lexicon_store_update.argtypes = [vp, cp, cp, cp, cp, cp, cp, u32, cp]
    lib.ior_lexicon_store_update.restype = i32
    lib.ior_lexicon_store_remove.argtypes = [vp, cp]
    lib.ior_lexicon_store_remove.restype = i32
    lib.ior_lexicon_store_set_enabled.argtypes = [vp, cp, u32]
    lib.ior_lexicon_store_set_enabled.restype = i32
    lib.ior_lexicon_store_add_alias.argtypes = [vp, cp, cp]
    lib.ior_lexicon_store_add_alias.restype = i32
    lib.ior_lexicon_store_register_misheard.argtypes = [vp, cp, cp, cp]
    lib.ior_lexicon_store_register_misheard.restype = i32
    lib.ior_lexicon_store_import_text.argtypes = [vp, cp, cp, cp, u32, u32]
    lib.ior_lexicon_store_import_text.restype = cp
    lib.ior_lexicon_store_recommendations.argtypes = [vp, u32]
    lib.ior_lexicon_store_recommendations.restype = cp
    return lib


def _dec(raw: Optional[bytes]) -> str:
    return raw.decode("utf-8", errors="replace") if raw else ""


def _enc(text: Optional[str]) -> Optional[bytes]:
    return text.encode("utf-8") if text is not None else None


def open_lexicon_store(
    data_dir: Optional[str] = None,
    bundle_data_dir: Optional[str] = None,
    lib_path: Optional[str] = None,
) -> dict[str, Any]:
    """Opens a standalone `IorLexiconStoreC` handle wrapped in a plain dict."""
    resolved = find_engine_lib(lib_path)
    lib = _bind_lexicon_lib(resolved)
    handle = lib.ior_lexicon_store_open(_enc(data_dir), _enc(bundle_data_dir))
    if not handle:
        raise RuntimeError("ior_lexicon_store_open returned NULL")
    return {"lib": lib, "handle": handle, "lib_path": resolved}


def close_lexicon_store(store: dict[str, Any]) -> None:
    handle = store.get("handle")
    if handle:
        store["lib"].ior_lexicon_store_free(handle)
        store["handle"] = None


def lexicon_path(store: dict[str, Any]) -> str:
    return _dec(store["lib"].ior_lexicon_store_path(store["handle"]))


def last_error(store: dict[str, Any]) -> str:
    return _dec(store["lib"].ior_lexicon_store_last_error(store["handle"]))


def reload_store(store: dict[str, Any]) -> int:
    return int(store["lib"].ior_lexicon_store_reload(store["handle"]))


def annotate_term(store: dict[str, Any], term: str) -> tuple[list[str], str]:
    """Returns `(candidate_pinyins, error_or_warning)` for `term`."""
    raw = _dec(store["lib"].ior_lexicon_store_annotate(store["handle"], _enc(term)))
    cands = [part.strip() for part in raw.split("|") if part.strip()]
    return cands, last_error(store)


def upsert_entry(
    store: dict[str, Any],
    term: str,
    pinyins_pipe: str = "",
    aliases_pipe: str = "",
    tags_pipe: str = "",
    description: str = "",
    priority: int = 100,
    flags_csv: str = "enabled,pinyin,voice_asr,voice_llm",
) -> tuple[int, str]:
    rc = int(
        store["lib"].ior_lexicon_store_upsert(
            store["handle"],
            _enc(term),
            _enc(pinyins_pipe),
            _enc(aliases_pipe),
            _enc(tags_pipe),
            _enc(description),
            max(0, int(priority)),
            _enc(flags_csv),
        )
    )
    return rc, last_error(store)


def update_entry(
    store: dict[str, Any],
    old_term: str,
    new_term: str,
    pinyins_pipe: str = "",
    aliases_pipe: str = "",
    tags_pipe: str = "",
    description: str = "",
    priority: int = 100,
    flags_csv: str = "enabled,pinyin,voice_asr,voice_llm",
) -> tuple[int, str]:
    rc = int(
        store["lib"].ior_lexicon_store_update(
            store["handle"],
            _enc(old_term),
            _enc(new_term),
            _enc(pinyins_pipe),
            _enc(aliases_pipe),
            _enc(tags_pipe),
            _enc(description),
            max(0, int(priority)),
            _enc(flags_csv),
        )
    )
    return rc, last_error(store)


def remove_entry(store: dict[str, Any], term: str) -> tuple[int, str]:
    rc = int(store["lib"].ior_lexicon_store_remove(store["handle"], _enc(term)))
    return rc, last_error(store)


def set_entry_enabled(store: dict[str, Any], term: str, enabled: bool) -> tuple[int, str]:
    rc = int(
        store["lib"].ior_lexicon_store_set_enabled(
            store["handle"], _enc(term), 1 if enabled else 0
        )
    )
    return rc, last_error(store)


def list_entries(store: dict[str, Any], query: str = "", tag: str = "") -> list[dict[str, Any]]:
    raw = _dec(
        store["lib"].ior_lexicon_store_list_tsv(
            store["handle"], _enc(query), _enc(tag)
        )
    )
    entries: list[dict[str, Any]] = []
    for line in raw.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        cols = line.split("\t")
        if len(cols) < 7:
            continue
        flags = {f.strip() for f in cols[6].split(",") if f.strip()}
        entries.append(
            {
                "term": cols[0],
                "pinyins": cols[1],
                "aliases": cols[2],
                "tags": cols[3],
                "description": cols[4],
                "priority": int(cols[5]) if cols[5].isdigit() else 100,
                "flags": cols[6],
                "enabled": "enabled" in flags,
                "pinned": "pinned" in flags,
                "always_llm": "always_llm" in flags,
            }
        )
    return entries


def list_tags(store: dict[str, Any]) -> list[str]:
    raw = _dec(store["lib"].ior_lexicon_store_tags(store["handle"]))
    return [t for t in raw.split("|") if t]


def lexicon_stats(store: dict[str, Any]) -> dict[str, int]:
    raw = _dec(store["lib"].ior_lexicon_store_stats(store["handle"]))
    out: dict[str, int] = {}
    for pair in raw.split("\t"):
        if "=" in pair:
            k, v = pair.split("=", 1)
            if v.isdigit():
                out[k] = int(v)
    return out


def import_text(
    store: dict[str, Any],
    raw_text: str,
    strategy: str = "skip",
    default_tag: str = "",
    default_priority: int = 100,
    dry_run: bool = False,
) -> tuple[str, str]:
    out = _dec(
        store["lib"].ior_lexicon_store_import_text(
            store["handle"],
            _enc(raw_text),
            _enc(strategy),
            _enc(default_tag),
            max(0, int(default_priority)),
            1 if dry_run else 0,
        )
    )
    return out, last_error(store)


def list_recommendations(store: dict[str, Any], min_freq: int = 3) -> list[dict[str, Any]]:
    raw = _dec(
        store["lib"].ior_lexicon_store_recommendations(
            store["handle"], max(0, int(min_freq))
        )
    )
    items: list[dict[str, Any]] = []
    for line in raw.splitlines():
        cols = line.split("\t")
        if len(cols) >= 3 and cols[2].isdigit():
            items.append({"term": cols[0], "pinyin": cols[1], "freq": int(cols[2])})
    return items


def register_misheard(
    store: dict[str, Any],
    term: str,
    misheard: str,
    description: str = "",
) -> tuple[int, str]:
    """Registers a confirmed voice misrecognition (`misheard -> term`) atomically."""
    rc = int(
        store["lib"].ior_lexicon_store_register_misheard(
            store["handle"], _enc(term), _enc(misheard), _enc(description)
        )
    )
    return rc, last_error(store)


def promote_recommendations(
    store: dict[str, Any],
    items: list[dict[str, Any]],
    tag: str = "auto-promoted",
    pinned: bool = False,
) -> tuple[int, list[str]]:
    """Promotes selected high-frequency self-learned words to pinyin + voice lexicon."""
    flags = "enabled,pinned,pinyin,voice_asr,voice_llm" if pinned else "enabled,pinyin,voice_asr,voice_llm"
    promoted = 0
    errors: list[str] = []
    for item in items:
        term = str(item.get("term", "")).strip()
        pinyin = str(item.get("pinyin", "")).strip()
        if not term:
            continue
        rc, err = upsert_entry(store, term, pinyin, "", tag, "", 100, flags)
        if rc == 0:
            promoted += 1
        else:
            errors.append(f"{term}: {err}")
    return promoted, errors


def export_tsv_text(store: dict[str, Any]) -> str:
    """Exports the complete personal lexicon in canonical `# ior lexicon v1` TSV."""
    return _dec(store["lib"].ior_lexicon_store_list_tsv(store["handle"], _enc(""), _enc("")))


def parse_flags_set(flags_csv: str) -> set[str]:
    return {tok.strip() for tok in flags_csv.split(",") if tok.strip()}


def build_entry_flags(
    enabled: bool,
    pinned: bool,
    always_llm: bool,
    pinyin: bool,
    voice_asr: bool,
    voice_llm: bool,
) -> str:
    flags: list[str] = []
    if enabled:
        flags.append("enabled")
    if pinned:
        flags.append("pinned")
    if pinyin:
        flags.append("pinyin")
    if voice_asr:
        flags.append("voice_asr")
    if voice_llm:
        flags.append("voice_llm")
    if always_llm:
        flags.append("always_llm")
    return ",".join(flags) if flags else "none"


def format_scope_badges(flags_csv: str) -> str:
    flags = parse_flags_set(flags_csv)
    badges: list[str] = []
    if "pinyin" in flags:
        badges.append("拼")
    if "voice_asr" in flags:
        badges.append("语")
    if "voice_llm" in flags:
        badges.append("润")
    if "always_llm" in flags:
        badges.append("常驻")
    return "·".join(badges) if badges else "停用"


def format_size_human(size_bytes: int) -> str:
    if size_bytes <= 0:
        return "未安装"
    if size_bytes >= 1024 * 1024:
        return f"{size_bytes / (1024 * 1024):.1f} MB"
    if size_bytes >= 1024:
        return f"{size_bytes / 1024:.1f} KB"
    return f"{size_bytes} B"


def notify_live_reload() -> tuple[bool, str]:
    """Notifies standalone `ior-daemon` first, falling back to legacy fcitx5 D-Bus."""
    ok, _ = reload_ior_daemon()
    if ok:
        return True, ""
    return reload_fcitx5_addon("ior")
