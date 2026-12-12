#!/usr/bin/env python3
"""Pure-function unit & integration tests for `corpus_miner` and `ior-mine`."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

from corpus_miner import (  # noqa: E402
    annotate_candidates,
    apply_candidates_to_lexicon,
    collect_corpus_lines,
    enrich_with_llm,
    is_sensitive_line,
    load_known_terms,
    mine_corpus_terms,
    render_json_draft,
    render_lexicon_tsv,
    sanitize_line,
)
from ior_lexicon_backend import (  # noqa: E402
    close_lexicon_store,
    import_text,
    list_entries,
    open_lexicon_store,
)


def test_secret_and_credential_sanitization() -> None:
    sensitive_samples = [
        "api_key = sk-proj-1234567890abcdefghijklmnop",
        "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload",
        "DATABASE_URL=postgres://admin:SuperSecret99@10.0.0.5:5432/prod",
        "https://alice:hunter2@git.internal.local/org/repo.git",
        "token: ghp_1234567890abcdefABCDEF123456",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "db_password = MyRealPassword2026!",
        "raw_blob = aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7bC9dE",
    ]
    for line in sensitive_samples:
        assert is_sensitive_line(line), f"expected sensitive: {line}"
        assert sanitize_line(line) is None, f"must drop: {line}"

    # Benign documentation placeholders & normal prose must survive with URLs/paths scrubbed.
    benign = "参考 [Opencoder文档](https://example.com/docs) 在 /home/m/ior 中配置 api_key = <unset>"
    assert not is_sensitive_line(benign)
    cleaned = sanitize_line(benign)
    assert cleaned is not None
    assert "Opencoder文档" in cleaned
    assert "https://example.com" not in cleaned
    assert "/home/m/ior" not in cleaned


def test_file_walker_skips_secret_files_and_extracts_comments() -> None:
    with tempfile.TemporaryDirectory(prefix="ior-mine-walk-") as tmp:
        root = Path(tmp)
        (root / ".env").write_text("SECRET_KEY=supersecretvalue12345\n", encoding="utf-8")
        (root / "id_rsa").write_text("-----BEGIN RSA PRIVATE KEY-----\n", encoding="utf-8")
        (root / "notes.md").write_text(
            "# 仙盟问道\n\n仙盟问道支持 Opencoder 协作。\n"
            "token = sk-abcdef1234567890abcdef\n"
            "```python\n# 仙盟问道注释\nprint('ignored_code_line')\n```\n",
            encoding="utf-8",
        )
        (root / "worker.rs").write_text(
            "// 仙盟问道后端引擎采用 Opencoder 调度。\nfn raw_code() {}\n",
            encoding="utf-8",
        )
        collected = collect_corpus_lines([root])
        assert collected["file_count"] == 2, collected
        assert collected["skipped_sensitive"] == 1, collected
        joined = "\n".join(collected["lines"])  # type: ignore[arg-type]
        assert "仙盟问道" in joined and "Opencoder" in joined
        assert "supersecretvalue" not in joined
        assert "raw_code" not in joined


def test_mining_diff_set_and_export_compatible_with_02_4_importer() -> None:
    with tempfile.TemporaryDirectory(prefix="ior-mine-diff-") as tmp:
        tmp_path = Path(tmp)
        dict_tsv = tmp_path / "base.tsv"
        dict_tsv.write_text("shu'ru'fa\t输入法\t5000\nci'ku\t词库\t4000\n", encoding="utf-8")
        known_exact, known_lower = load_known_terms([dict_tsv], existing_lexicon_terms=["已录入词"])

        lines = [
            "今天讨论仙盟问道的新版本，仙盟问道在输入法里总是打不出来。",
            "我们用仙盟问道做测试，另外仙盟问道和已录入词都需要统计。",
            "团队日常使用 Opencoder 配合 Qwen3-ASR 做语音转写。",
            "在词库中补充 Opencoder 和 Qwen3-ASR 后，语音转写准确率大幅提升。",
            "另外 Qwen3模型 与 SenseVoice 在离线词库场景也很常用。",
            "离线词库需要配合 Qwen3模型 与 SenseVoice 进行端到端测试。",
        ]
        mined = mine_corpus_terms(lines, known_exact, known_lower, min_freq=2, top_n=25, min_pmi=1.0)
        terms = [c["term"] for c in mined]

        assert "仙盟问道" in terms, terms
        assert "Opencoder" in terms or "Qwen3-ASR" in terms, terms
        assert "Qwen3-ASR" in terms, terms
        assert "SenseVoice" in terms, terms
        # Known dict words & already-recorded lexicon entries must be excluded.
        assert "输入法" not in terms, terms
        assert "词库" not in terms, terms
        assert "已录入词" not in terms, terms

        # Annotate via real libior_engine.so and verify round-trip through 02-4 C ABI importer.
        bundle_dir = str(ROOT / "data" / "dicts") if (ROOT / "data" / "dicts" / "core.ior").exists() else None
        annotated = annotate_candidates(mined, data_dir=tmp, bundle_data_dir=bundle_dir)
        by_term = {c["term"]: c for c in annotated}
        assert by_term["仙盟问道"]["pinyins"], by_term["仙盟问道"]

        # Stub LLM enrichment attaches descriptions + aliases without touching network.
        def fake_llm(_cfg: dict, user_msg: str) -> str:
            items = json.loads(user_msg)
            out = []
            for row in items:
                if row["term"] == "仙盟问道":
                    out.append({"term": "仙盟问道", "description": "自创修仙游戏名", "aliases": ["先蒙问道"]})
                elif row["term"] == "Qwen3-ASR":
                    out.append({"term": "Qwen3-ASR", "description": "通义千问语音识别模型", "aliases": ["千问语音"]})
            return f"```json\n{json.dumps(out, ensure_ascii=False)}\n```"

        enriched, warnings = enrich_with_llm(annotated, {"endpoint": "http://stub"}, request_fn=fake_llm)
        assert not warnings, warnings
        by_term = {c["term"]: c for c in enriched}
        assert by_term["仙盟问道"]["description"] == "自创修仙游戏名"
        assert by_term["仙盟问道"]["aliases"] == ["先蒙问道"]

        tsv = render_lexicon_tsv(enriched, default_tag="笔记", priority=120)
        assert tsv.startswith("# ior-lexicon-v1\n")
        assert "仙盟问道\t" in tsv and "先蒙问道" in tsv and "自创修仙游戏名" in tsv

        draft_json = json.loads(render_json_draft(enriched, {"files_scanned": 1}))
        assert draft_json["meta"]["files_scanned"] == 1
        assert len(draft_json["candidates"]) == len(enriched)

        # Direct import into C ABI store (`02-4`) + live apply helper must succeed cleanly.
        store = open_lexicon_store(data_dir=tmp, bundle_data_dir=bundle_dir)
        try:
            rep, err = import_text(store, tsv, strategy="skip", dry_run=True)
            assert not err and "dry_run=1" in rep, (rep, err)
        finally:
            close_lexicon_store(store)

        rep, err = apply_candidates_to_lexicon(
            enriched,
            data_dir=tmp,
            bundle_data_dir=bundle_dir,
            default_tag="笔记",
            priority=120,
            no_reload=True,
        )
        assert not err, err
        store2 = open_lexicon_store(data_dir=tmp, bundle_data_dir=bundle_dir)
        try:
            saved = {e["term"]: e for e in list_entries(store2)}
            assert "仙盟问道" in saved and "Qwen3-ASR" in saved, saved
            assert saved["仙盟问道"]["aliases"] == "先蒙问道"
        finally:
            close_lexicon_store(store2)


def test_cli_runs_on_repo_readme_against_real_core_ior() -> None:
    readme = ROOT / "README.md"
    proc = subprocess.run(
        [sys.executable, str(SCRIPTS / "ior-mine"), str(readme), "--top", "15", "--min-freq", "2"],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.startswith("# ior-lexicon-v1\n"), proc.stdout
    rows = [ln for ln in proc.stdout.splitlines() if ln and not ln.startswith("#")]
    assert len(rows) >= 5, proc.stdout
    # Must surface project-specific OOV tech terms from README while filtering core.ior words.
    terms = {ln.split("\t")[0] for ln in rows}
    assert any(t in terms for t in ("fcitx5", "SenseVoice", "Wayland", "IMK", "macOS", "sherpa-onnx")), terms


def main() -> int:
    test_secret_and_credential_sanitization()
    test_file_walker_skips_secret_files_and_extracts_comments()
    test_mining_diff_set_and_export_compatible_with_02_4_importer()
    test_cli_runs_on_repo_readme_against_real_core_ior()
    print("test_corpus_miner.py: OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
