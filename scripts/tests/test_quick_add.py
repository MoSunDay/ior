#!/usr/bin/env python3
"""Pure-function smoke tests for `ior_lexicon_backend` and `ior_quick_add`."""

from __future__ import annotations

import os
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

from ior_lexicon_backend import (  # noqa: E402
    annotate_term,
    close_lexicon_store,
    import_text,
    lexicon_stats,
    list_entries,
    list_recommendations,
    open_lexicon_store,
    promote_recommendations,
    register_misheard,
    remove_entry,
    set_entry_enabled,
    update_entry,
    upsert_entry,
)
from ior_quick_add import (  # noqa: E402
    build_flags_csv,
    extract_clipboard_term,
    normalize_pipe_field,
    validate_fix_voice_inputs,
)


def test_quick_add_pure_helpers() -> None:
    assert extract_clipboard_term("  「仙盟问道」 \n") == "仙盟问道"
    assert extract_clipboard_term("line1\nline2") == ""
    assert extract_clipboard_term("x" * 33) == ""
    assert extract_clipboard_term(None) == ""
    assert build_flags_csv(True, False) == "enabled,pinned,pinyin,voice_asr,voice_llm"
    assert build_flags_csv(False, True) == "enabled,pinyin,voice_asr,voice_llm,always_llm"
    assert normalize_pipe_field("欧朋扣德，先蒙 | 测试") == "欧朋扣德|先蒙|测试"
    assert validate_fix_voice_inputs("Opencoder", "欧鹏扣德") is None
    assert validate_fix_voice_inputs("", "欧鹏扣德") is not None
    assert validate_fix_voice_inputs("Opencoder", "") is not None
    assert validate_fix_voice_inputs("Opencoder", "Opencoder") is not None


def test_lexicon_backend_roundtrip_over_cabi() -> None:
    with tempfile.TemporaryDirectory(prefix="ior-py-lex-") as tmp:
        store = open_lexicon_store(data_dir=tmp)
        try:
            cands, err = annotate_term(store, "Opencoder")
            assert cands == ["opencoder"], (cands, err)

            rc, err = upsert_entry(
                store,
                "Opencoder",
                "",
                "欧朋扣德",
                "AI|工具",
                "AI coding platform",
                200,
                build_flags_csv(True, True),
            )
            assert rc == 0, err
            entries = list_entries(store, query="欧朋")
            assert len(entries) == 1 and entries[0]["term"] == "Opencoder"
            assert entries[0]["pinned"] and entries[0]["always_llm"]

            rc, err = update_entry(
                store,
                "Opencoder",
                "OpencoderFleet",
                "opencoder",
                "欧朋扣德",
                "AI",
                "updated",
                300,
                build_flags_csv(True, False),
            )
            assert rc == 0, err
            assert not list_entries(store, query="OpencoderFleet")[0]["always_llm"]

            rc, _ = set_entry_enabled(store, "OpencoderFleet", False)
            assert rc == 0
            assert not list_entries(store)[0]["enabled"]

            stats = lexicon_stats(store)
            assert stats.get("total") == 1 and stats.get("enabled") == 0

            rep, err = import_text(store, "- Qwen3\n", strategy="skip", dry_run=True)
            assert "added=1" in rep and "dry_run=1" in rep, (rep, err)

            rc, _ = remove_entry(store, "OpencoderFleet")
            assert rc == 0
            assert list_entries(store) == []

            # Recommendation bridge reads userdb.tsv in the same data_dir.
            (Path(tmp) / "userdb.tsv").write_text(
                "# ior userdb v1\nxian'meng'wen'dao\t仙盟问道\t4\n",
                encoding="utf-8",
            )
            recs = list_recommendations(store, min_freq=3)
            assert recs == [{"term": "仙盟问道", "pinyin": "xian'meng'wen'dao", "freq": 4}], recs
            promoted, errs = promote_recommendations(store, recs)
            assert promoted == 1 and errs == [], (promoted, errs)
            assert list_recommendations(store, min_freq=3) == []

            # Voice misrecognition feedback bridge creates & appends aliases atomically.
            rc, err = register_misheard(store, "Opencoder", "欧鹏扣德", "多节点编排控制台")
            assert rc == 0, err
            rc, err = register_misheard(store, "Opencoder", "欧朋扣得", "")
            assert rc == 0, err
            found = list_entries(store, query="Opencoder")
            assert len(found) == 1
            assert "欧鹏扣德" in found[0]["aliases"] and "欧朋扣得" in found[0]["aliases"]
            assert found[0]["description"] == "多节点编排控制台"
            rc_bad, _ = register_misheard(store, "Opencoder", "Opencoder", "")
            assert rc_bad == 1
        finally:
            close_lexicon_store(store)


def main() -> int:
    test_quick_add_pure_helpers()
    test_lexicon_backend_roundtrip_over_cabi()
    print("test_quick_add.py: OK")
    return 0


if __name__ == "__main__":
    os.environ.setdefault("NO_AT_BRIDGE", "1")
    raise SystemExit(main())
