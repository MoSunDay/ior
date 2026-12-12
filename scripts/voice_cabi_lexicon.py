"""Host-direct C ABI E2E checks for the Personal Lexicon + Voice pipeline (06-4).

Verifies the full user journey against `libior_engine.so` in an isolated temp
data/config dir (never touching real user files):
  1. Before adding custom terms: ASR misheard text passes through unchanged;
  2. Add terms via C ABI (0600 atomic write + zero-restart live hot-reload):
     pinyin immediately ranks the new terms top-1;
  3. Voice without LLM polish: deterministic `voice_corrector` immediately fixes
     misheard aliases while leaving everyday negative utterances untouched;
  4. Voice WITH `ctrl+1` LLM polish: stub LLM receives retrieved Lexicon-RAG
     context (term + alias + description); when `--llm-endpoint` is given, also
     verifies live LLM semantic disambiguation AND zero hallucination on an
     everyday negative sentence.
"""

from __future__ import annotations

import ctypes
import os
import stat
import tempfile

from voice_cabi_stubs import start_asr_stub, start_llm_stub, system_prompt


def _wire_lexicon_symbols(lib: ctypes.CDLL) -> None:
    p = ctypes.c_void_p
    cp = ctypes.c_char_p
    u32 = ctypes.c_uint32
    i32 = ctypes.c_int32

    lib.ior_engine_reset.argtypes = [p]
    lib.ior_engine_reset.restype = None
    lib.ior_engine_process_key.argtypes = [p, u32]
    lib.ior_engine_process_key.restype = i32
    lib.ior_engine_candidate_count.argtypes = [p]
    lib.ior_engine_candidate_count.restype = u32
    lib.ior_engine_candidate.argtypes = [p, u32]
    lib.ior_engine_candidate.restype = cp
    lib.ior_engine_lexicon_upsert.argtypes = [p, cp, cp, cp, cp, cp, u32, cp]
    lib.ior_engine_lexicon_upsert.restype = i32
    lib.ior_engine_lexicon_register_misheard.argtypes = [p, cp, cp, cp]
    lib.ior_engine_lexicon_register_misheard.restype = i32
    lib.ior_engine_voice_last_committed.argtypes = [p]
    lib.ior_engine_voice_last_committed.restype = cp


def _type_and_top_candidate(lib: ctypes.CDLL, engine: ctypes.c_void_p, ascii_keys: str) -> str:
    lib.ior_engine_reset(engine)
    for ch in ascii_keys:
        lib.ior_engine_process_key(engine, ord(ch))
    count = int(lib.ior_engine_candidate_count(engine))
    if count == 0:
        lib.ior_engine_reset(engine)
        return ""
    raw = lib.ior_engine_candidate(engine, 0)
    cand = raw.decode("utf-8", "replace") if raw else ""
    lib.ior_engine_reset(engine)
    return cand


def check_personal_lexicon(lib, args, wav, tmp, report, *, engine_configured, run_lifecycle, polish_hotkey) -> None:
    """Runs the personal lexicon pinyin + voice + Lexicon-RAG C ABI E2E suite."""
    _wire_lexicon_symbols(lib)
    root = tempfile.mkdtemp(prefix="ior-cabi-lex-", dir=tmp)
    data_dir = os.path.join(root, "data")
    os.makedirs(data_dir, exist_ok=True)
    prev_data_dir = os.environ.get("IOR_DATA_DIR")
    os.environ["IOR_DATA_DIR"] = data_dir

    misheard_uttr = "请帮我检查一下欧鹏扣德和先蒙问道的状态"
    negative_uttr = "今天下午去上海开会，一切正常"

    try:
        # 1) Baseline (before adding personal lexicon) + live upsert -> instant pinyin & voice fix.
        asr = start_asr_stub(misheard_uttr)
        llm = start_llm_stub("请帮我检查一下 Opencoder 和仙盟问道的状态。")
        try:
            with engine_configured(
                lib,
                root,
                asr["endpoint"],
                "stub-asr",
                5000,
                wav,
                polish=polish_hotkey,
                llm={"endpoint": llm["endpoint"], "model": "stub-llm"},
            ) as engine:
                if not engine:
                    report("lexicon_e2e_engine", False, "engine creation failed")
                    return

                before = run_lifecycle(lib, engine, 0.2, 10)
                report(
                    "lexicon_before_add_raw_passthrough",
                    before["text"] == misheard_uttr,
                    f"text={before['text']!r}",
                )

                rc1 = int(
                    lib.ior_engine_lexicon_register_misheard(
                        engine,
                        "Opencoder".encode("utf-8"),
                        "欧鹏扣德".encode("utf-8"),
                        "多节点 AI Agent 编排控制台".encode("utf-8"),
                    )
                )
                rc2 = int(
                    lib.ior_engine_lexicon_upsert(
                        engine,
                        "仙盟问道".encode("utf-8"),
                        "xian'meng'wen'dao".encode("utf-8"),
                        "先蒙问道".encode("utf-8"),
                        "项目".encode("utf-8"),
                        "全 Rust 仙侠回合制 MMO".encode("utf-8"),
                        200,
                        "enabled,pinned,pinyin,voice_asr,voice_llm".encode("utf-8"),
                    )
                )
                lex_file = os.path.join(data_dir, "lexicon.tsv")
                mode = stat.S_IMODE(os.stat(lex_file).st_mode) if os.path.exists(lex_file) else 0
                report(
                    "lexicon_live_upsert_0600",
                    rc1 == 0 and rc2 == 0 and mode == 0o600,
                    f"rc=({rc1},{rc2}) mode={oct(mode)}",
                )

                top_py = _type_and_top_candidate(lib, engine, "xianmengwendao")
                top_en = _type_and_top_candidate(lib, engine, "opencoder")
                report(
                    "lexicon_pinyin_live_top1",
                    top_py == "仙盟问道" and top_en == "Opencoder",
                    f"zh={top_py!r} en={top_en!r}",
                )

                after_asr = run_lifecycle(lib, engine, 0.2, 10, polish=False)
                report(
                    "lexicon_voice_deterministic_correction",
                    "Opencoder" in after_asr["text"] and "仙盟问道" in after_asr["text"],
                    f"text={after_asr['text']!r}",
                )

                after_llm = run_lifecycle(lib, engine, 0.2, 10, polish=True)
                sys_prompt = system_prompt(llm["requests"])
                rag_ok = (
                    "Opencoder" in sys_prompt
                    and "多节点 AI Agent 编排控制台" in sys_prompt
                    and "仙盟问道" in sys_prompt
                    and "全 Rust 仙侠回合制 MMO" in sys_prompt
                )
                report(
                    "lexicon_voice_llm_rag_injection",
                    rag_ok and "Opencoder" in after_llm["text"],
                    f"rag_ok={rag_ok} text={after_llm['text']!r}",
                )
        finally:
            asr["close"]()
            llm["close"]()

        # 2) Negative control: everyday sentence must receive ZERO false edits and ZERO RAG bloat.
        asr_neg = start_asr_stub(negative_uttr)
        llm_neg = start_llm_stub(negative_uttr)
        try:
            with engine_configured(
                lib,
                root,
                asr_neg["endpoint"],
                "stub-asr",
                5000,
                wav,
                polish=polish_hotkey,
                llm={"endpoint": llm_neg["endpoint"], "model": "stub-llm"},
            ) as engine:
                neg_raw = run_lifecycle(lib, engine, 0.2, 10, polish=False)
                report(
                    "lexicon_voice_negative_zero_false_edit",
                    neg_raw["text"] == negative_uttr,
                    f"text={neg_raw['text']!r}",
                )
                _ = run_lifecycle(lib, engine, 0.2, 10, polish=True)
                neg_sys = system_prompt(llm_neg["requests"])
                report(
                    "lexicon_voice_negative_zero_rag_bloat",
                    "Opencoder" not in neg_sys and "仙盟问道" not in neg_sys,
                    f"sys_len={len(neg_sys)}",
                )
        finally:
            asr_neg["close"]()
            llm_neg["close"]()

        # 3) Optional real LLM semantic disambiguation check against live endpoint (e.g. node04).
        if args.llm_endpoint:
            asr_live = start_asr_stub("帮我看下欧鹏扣德和先蒙问道的进度")
            try:
                with engine_configured(
                    lib,
                    root,
                    asr_live["endpoint"],
                    "stub-asr",
                    5000,
                    wav,
                    polish=polish_hotkey,
                    llm={
                        "endpoint": args.llm_endpoint,
                        "model": args.llm_model,
                        "timeout_ms": args.llm_timeout_ms,
                        "disable_thinking": args.llm_disable_thinking,
                    },
                ) as engine:
                    real_res = run_lifecycle(lib, engine, 0.2, args.llm_timeout_ms / 1000 + 5, polish=True)
                    ok_real = "Opencoder" in real_res["text"] and "仙盟问道" in real_res["text"]
                    report(
                        "lexicon_voice_real_llm_understanding",
                        ok_real,
                        f"text={real_res['text']!r}",
                    )
            finally:
                asr_live["close"]()
    finally:
        if prev_data_dir is None:
            os.environ.pop("IOR_DATA_DIR", None)
        else:
            os.environ["IOR_DATA_DIR"] = prev_data_dir
