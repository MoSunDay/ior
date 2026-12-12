"""Fast pure-Python known-vocabulary loader for `.ior` (v1/v2) and `.tsv` dicts."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Iterable


def _read_varint(buf: memoryview, pos: int) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        byte = buf[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if (byte & 0x80) == 0:
            return result, pos
        shift += 7


def _load_ior_words(path: Path) -> set[str]:
    raw = path.read_bytes()
    if len(raw) < 9 or raw[:4] != b"IORD":
        raise ValueError(f"{path}: invalid .ior magic")
    version = raw[4]
    mv = memoryview(raw)
    words: set[str] = set()
    if version == 2:
        _entry_count, key_count = struct.unpack_from("<II", raw, 5)
        pos = 13
        vlens: list[int] = []
        for _ in range(key_count):
            klen, pos = _read_varint(mv, pos)
            pos += klen  # Skip decoding pinyin keys for speed.
            vlen, pos = _read_varint(mv, pos)
            vlens.append(vlen)
        for vlen in vlens:
            for _ in range(vlen):
                hlen, pos = _read_varint(mv, pos)
                words.add(bytes(mv[pos : pos + hlen]).decode("utf-8", errors="ignore"))
                pos += hlen
                _freq, pos = _read_varint(mv, pos)
        return words
    if version == 1:
        (entry_count,) = struct.unpack_from("<I", raw, 5)
        pos = 9
        for _ in range(entry_count):
            klen, pos = _read_varint(mv, pos)
            pos += klen
            hlen, pos = _read_varint(mv, pos)
            words.add(bytes(mv[pos : pos + hlen]).decode("utf-8", errors="ignore"))
            pos += hlen
            _freq, pos = _read_varint(mv, pos)
        return words
    raise ValueError(f"{path}: unsupported .ior version {version}")


def _load_tsv_words(path: Path) -> set[str]:
    words: set[str] = set()
    for line in path.read_text(encoding="utf-8", errors="ignore").splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        cols = s.split("\t")
        if len(cols) >= 2 and cols[1].strip():
            words.add(cols[1].strip())
        elif cols and cols[0].strip():
            words.add(cols[0].strip())
    return words


def load_known_terms(
    dict_paths: Iterable[Path],
    existing_lexicon_terms: Iterable[str] = (),
) -> tuple[set[str], set[str]]:
    """Returns `(exact_terms, lower_ascii_terms)` from `.ior`/`.tsv` dicts + lexicon."""
    exact: set[str] = set()
    for p in dict_paths:
        if not p.exists():
            continue
        if p.suffix.lower() == ".ior":
            exact.update(_load_ior_words(p))
        else:
            exact.update(_load_tsv_words(p))
    for term in existing_lexicon_terms:
        t = term.strip()
        if t:
            exact.add(t)
    lower_ascii = {t.lower() for t in exact if t.isascii()}
    return exact, lower_ascii


def is_known_term(term: str, exact: set[str], lower_ascii: set[str]) -> bool:
    """Checks exact match for CJK/mixed terms or case-insensitive match for ASCII."""
    if term in exact:
        return True
    if term.isascii() and term.lower() in lower_ascii:
        return True
    return False
