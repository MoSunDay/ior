#!/usr/bin/env python3
"""Host-direct C ABI driver for the ior voice pipeline (toggle hotkey).

Loads the cdylib (`target/release/libior_engine.so`) via ctypes and drives
the 17 exported voice symbols exactly like the C++ thin shell does, against
a hermetic XDG_CONFIG_HOME. No fcitx5, no GUI, no real microphone: the
capture command cats a stub wav (or replays it in real time for the live
checks); the ASR endpoint is real, or a stub / deliberately broken one for
the polish, auth-header and error-channel checks.

The hotkey is a toggle, one press = one step. `voice_start` (the first
press) begins capture; `voice_finish` (the second press) stops capture,
transcribes the FULL audio, runs ONE polish round when armed and commits;
`poll` reports the text once, `take_text` hands it out, `voice_cancel`
aborts. Polish is opt-in per recording (`voice_polish` = the ctrl+1 tap):
unarmed, the chat endpoint is never called and the raw transcript commits.
`voice_start` keeps its (surrounding, cursor) arguments but the engine
ignores them: no cursor context in the prompt.

Checks (exit code 0 iff every check passes): null engine safety, hotkey
metadata, model=auto journal, lifecycle, cancel, press-again finish,
capture errors, error state + dismiss, Authorization header (api_key /
env / none), polish round (raw transcript in, stub answer out, no cursor
context), LLM fallback, real LLM round (--llm-endpoint), disabled polish
hotkey, live preview + full-audio final, live polish preview / off clears
it / no polish = no chat request, corpus transcription.

Usage:
  voice_cabi_driver.py [--engine PATH] [--endpoint URL] [--llm-endpoint URL]
                       [--llm-model ID] [--llm-timeout-ms N]
                       [--llm-disable-thinking] [--wav PATH] [--keep]
  --wav may be a directory of .wav files (transcription corpus; optional
  <stem>.keywords sidecars drive the keyword hit-rate report).
"""
import argparse
import ctypes
import json
import math
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from voice_cabi_stubs import (authorization, start_asr_stub, start_llm_stub,
                              system_prompt, user_content)
from voice_cabi_media import (direct_transcribe, ensure_wav, normalize_text,
                              write_replay_script)
from voice_cabi_lexicon import check_personal_lexicon

VOICE_SYMBOLS = (
    "ior_engine_voice_hotkey_keysym",
    "ior_engine_voice_hotkey_mods",
    "ior_engine_voice_hotkey_name",
    "ior_engine_voice_polish_hotkey_keysym",
    "ior_engine_voice_polish_hotkey_mods",
    "ior_engine_voice_polish_hotkey_name",
    "ior_engine_voice_polish",
    "ior_engine_voice_polish_armed",
    "ior_engine_voice_state",
    "ior_engine_voice_start",
    "ior_engine_voice_finish",
    "ior_engine_voice_cancel",
    "ior_engine_voice_poll",
    "ior_engine_voice_take_text",
    "ior_engine_voice_partial_text",
    "ior_engine_voice_transcript_text",
    "ior_engine_voice_last_error",
)
STATE_IDLE, STATE_RECORDING, STATE_FINALIZING, STATE_ERROR = 0, 1, 2, 3
DEFAULT_LLM_MODEL = "Qwen3.8-27B"  # live network: node04 llama-server
ASR_KEY_ENV = "IOR_ASR_API_KEY"  # default api_key_env written by config_tree
LLM_KEY_ENV = "IOR_LLM_API_KEY"
POLISH_HOTKEY = "ctrl+1"  # voice.polish_hotkey; "none" disables the toggle
DEAD_LLM_ENDPOINT = "http://127.0.0.1:9/v1/chat/completions"  # nothing listens
LLM_DEFAULTS = {"enabled": False, "protocol": "openai", "endpoint": DEAD_LLM_ENDPOINT,
                "model": "stub-llm", "api_key": "", "api_key_env": LLM_KEY_ENV,
                "timeout_ms": 30000, "max_tokens": 512, "system_prompt": "", "disable_thinking": False}
# Filler words and a repeated clause: what the live/final ASR hands the
# polish round, and what must reach the chat endpoint verbatim.
RAW_WITH_FILLERS = "嗯那个今天天气今天天气很好啊就是说"
# Handed to voice_start as surrounding text: the engine must ignore it.
DECOY_CONTEXT = "DECOY-CTX-必须被忽略的前后文"
# Keyword hints for the standard espeak corpus; sidecars override them.
KEYWORD_HINTS = {"say1": ("天气", "公园"), "say2": ("首都",), "say3": ("晚上", "吃"),
                 "say4": ("润色",)}


def c_str(ptr):
    """Copies a borrowed C string (valid until the next ior_* call)."""
    return ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8", "replace")


def wire_prototypes(lib):
    """Restypes/argtypes for every symbol the shell can call (suffix
    rules: *_keysym/_mods/_state + polish toggles -> u32, *_name -> string)."""
    u32 = ctypes.c_uint32
    p = ctypes.c_void_p
    table = {
        "ior_engine_new": (ctypes.POINTER(p), []),
        "ior_engine_free": (None, [p]),
        "ior_engine_abi_version": (u32, []),
    }
    for name in VOICE_SYMBOLS:
        if name.endswith(("_keysym", "_mods", "_state")):
            table[name] = (u32, [p])
        elif name.endswith(("_name", "_take_text", "_partial_text",
                            "_transcript_text", "_last_error")):
            table[name] = (p, [p])
        elif name.endswith("_start"):
            table[name] = (u32, [p, ctypes.c_char_p, u32])
        else:  # finish/cancel/poll/polish/polish_armed take the engine
            table[name] = (u32, [p])
    for name, (res, args) in table.items():
        fn = getattr(lib, name)
        fn.restype, fn.argtypes = res, args
    return lib


def toml_string(value):
    """JSON string escaping is a valid TOML basic string."""
    return json.dumps(value, ensure_ascii=False)


def toml_value(value):
    """TOML literal for a str (quoted), bool (lowercase) or number."""
    return toml_string(value) if isinstance(value, str) else str(value).lower()


def config_tree(root, endpoint, model, timeout_ms, wav, *, asr_engine="remote",
                live=False, interval_ms=2000, llm=None, max_duration_ms=60000,
                context_chars=0, capture_command=None, polish=None,
                asr_api_key="", asr_api_key_env=ASR_KEY_ENV):
    """Writes <root>/fcitx5/ior/config.toml; returns the XDG root dir.

    `[asr]` is top-level (the deprecated `[llm.asr]` alias is no longer
    written); `[llm]` carries neither `live` nor `surrounding_chars`.
    `polish` None writes `polish_hotkey = "none"` (the test never reaches
    the LLM); pass POLISH_HOTKEY to make `voice_polish` available.
    `asr_api_key` / `asr_api_key_env` feed the Authorization header check.
    """
    d = os.path.join(root, "fcitx5", "ior")
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, "config.toml")
    capture = capture_command or f"cat {wav}"
    llm = {**LLM_DEFAULTS, "enabled": llm is not None, **(llm or {})}
    lines = [
        "[voice]",
        "enabled = true",
        'hotkey = "ctrl+grave"',
        f"polish_hotkey = {toml_string(polish or 'none')}",
        f"context_chars = {context_chars}",
        f"capture_command = {toml_string(capture)}",
        "sample_rate = 16000",
        f"max_duration_ms = {max_duration_ms}",
        f"live = {str(live).lower()}",
        f"live_interval_ms = {interval_ms}",
        "[voice.asr]",
        f'engine = "{asr_engine}"',
        "fallback = true",
        "[asr]",
        'protocol = "openai"',
        f"endpoint = {toml_string(endpoint)}",
        f"model = {toml_string(model)}",
        f"api_key = {toml_string(asr_api_key)}",
        f"api_key_env = {toml_string(asr_api_key_env)}",
        'language = "zh"',
        f"timeout_ms = {timeout_ms}",
        "[llm]",
        *[f"{key} = {toml_value(value)}" for key, value in llm.items()],
    ]
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    return root


def capture_stderr(fn):
    """Runs fn() with fd 2 redirected to a temp file; returns (result, text).

    Journal lines go through eprintln on fd 2 of this process. A file (not
    a pipe) is used because the recorder child inherits fd 2 and would
    keep a pipe's write end open, blocking the drain until it exits.
    """
    sys.stderr.flush()
    fd, path = tempfile.mkstemp(prefix="ior-cabi-journal-", suffix=".log")
    saved = os.dup(2)
    try:
        os.dup2(fd, 2)
        result = fn()
    finally:
        os.dup2(saved, 2)
        os.close(fd)
        os.close(saved)
    with open(path, encoding="utf-8", errors="replace") as f:
        text = f.read()
    os.unlink(path)
    return result, text


def spin_state(lib, engine, want, budget_s):
    """Polls until the state is `want` (or error); returns the last state."""
    deadline = time.monotonic() + budget_s
    while True:
        state = lib.ior_engine_voice_state(engine)
        if state == want:
            return state
        if want != STATE_ERROR and state == STATE_ERROR:
            return state  # unexpected error surfaces immediately
        if time.monotonic() >= deadline:
            return state
        lib.ior_engine_voice_poll(engine)
        time.sleep(0.05)


def new_engine(lib, config_root):
    """Creates an engine under `config_root`; returns (engine, journal)."""
    os.environ["XDG_CONFIG_HOME"] = config_root
    os.environ["IOR_CONFIG_DIR"] = os.path.join(config_root, "fcitx5", "ior")
    return capture_stderr(lambda: lib.ior_engine_new())


def free_engine(lib, engine):
    if engine:
        lib.ior_engine_free(engine)


@contextmanager
def engine_configured(lib, root, *config_args, **config_kwargs):
    """config_tree(root, ...) + an engine under it, freed on exit (the
    yielded handle is falsy when creation failed; the caller reports)."""
    config_tree(root, *config_args, **config_kwargs)
    engine, _journal = new_engine(lib, root)
    try:
        yield engine
    finally:
        free_engine(lib, engine)


def settle(lib, engine, want, budget_s):
    """Polls to `want` and returns (state, journal captured meanwhile)."""
    return capture_stderr(lambda: spin_state(lib, engine, want, budget_s))


def run_lifecycle(lib, engine, recording_s, budget_s, *, polish=False, context=None):
    """start -> record -> finish -> settle -> poll/take; returns a dict.
    `polish` arms the polish round right after the start (the ctrl+1 tap)
    and records `(voice_polish(), voice_polish_armed())` as `armed`;
    `context` (bytes) goes to `voice_start` as the ignored surrounding
    text. Everything runs under stderr capture (the worker's lines may
    precede `finish` returning)."""
    def body():
        s0 = lib.ior_engine_voice_state(engine)
        s1 = lib.ior_engine_voice_start(engine, context, len(context or b""))
        armed = None
        if polish:
            armed = (lib.ior_engine_voice_polish(engine),
                     lib.ior_engine_voice_polish_armed(engine))
        time.sleep(recording_s)
        s2 = lib.ior_engine_voice_finish(engine)
        end = spin_state(lib, engine, STATE_IDLE, budget_s)
        ready = lib.ior_engine_voice_poll(engine)
        text = c_str(lib.ior_engine_voice_take_text(engine))
        return (s0, s1, s2, end), ready, text, armed

    (states, ready, text, armed), journal = capture_stderr(body)
    return {"states": states, "ready": ready, "text": text, "journal": journal,
            "armed": armed}


def live_spin(lib, engine, want_answer, budget_s, min_s=0.0):
    """Polls while recording until a live transcript shows (plus a live
    polish answer when `want_answer`), the state leaves 1 or the budget
    runs out; never before `min_s` (lets a replay stream the whole
    fixture). Returns ((transcript, answer, state), journal)."""
    def body():
        transcript = answer = ""
        started = time.monotonic()
        while True:
            lib.ior_engine_voice_poll(engine)
            state = lib.ior_engine_voice_state(engine)
            transcript = c_str(lib.ior_engine_voice_transcript_text(engine)) or transcript
            answer = c_str(lib.ior_engine_voice_partial_text(engine)) or answer
            elapsed = time.monotonic() - started
            shown = bool(answer.strip()) if want_answer else bool(transcript.strip())
            if state != STATE_RECORDING or elapsed >= budget_s \
                    or (shown and elapsed >= min_s):
                return transcript, answer, state
            time.sleep(0.1)

    return capture_stderr(body)


def check_null_engine(lib, report):
    """All 17 voice symbols tolerate a null engine (0 / "")."""
    bad = []
    for name in VOICE_SYMBOLS:
        fn = getattr(lib, name)
        value = fn(None, None, 0) if name.endswith("_start") else fn(None)
        if name.endswith(("_name", "_take_text", "_partial_text",
                          "_transcript_text", "_last_error")):
            if c_str(value) != "":
                bad.append(f"{name}={value!r}")
        elif value != 0:
            bad.append(f"{name}={value}")
    report("null_engine_all_symbols", not bad, ", ".join(bad))


def check_main(lib, args, wav, tmp, report):
    """Hotkey metadata, model=auto journal, lifecycle and cancel."""
    root = os.path.join(tmp, "main")
    config_tree(root, args.endpoint, "auto", 15000, wav)
    engine, journal = new_engine(lib, root)
    try:
        report("engine_created", bool(engine),
               journal.strip().splitlines()[-1] if journal.strip() else "no journal")
        if not engine:
            return
        keysym = lib.ior_engine_voice_hotkey_keysym(engine)
        mods = lib.ior_engine_voice_hotkey_mods(engine)
        name = c_str(lib.ior_engine_voice_hotkey_name(engine))
        report("hotkey_metadata", keysym == 0x60 and mods != 0 and "ctrl" in name,
               f"keysym=0x{keysym:x} mods={mods} name={name!r}")

        line = next((l for l in journal.splitlines() if "asr model auto" in l), "")
        report("model_auto_journal", " -> " in line and "/v1/models" in line,
               line.strip())

        result = run_lifecycle(lib, engine, 0.4, 20)
        report("lifecycle", result["states"] == (0, 1, 2, 0),
               f"states {result['states']}, text={result['text']!r}")
        report("poll_event_text_ready", result["ready"] == 1,
               f"poll={result['ready']}")
        report("transcript_non_empty", len(result["text"].strip()) > 0,
               f"{len(result['text'])} chars")
        if result["ready"] == 1:
            report("take_text_is_one_shot", lib.ior_engine_voice_poll(engine) == 0)
        else:
            report("take_text_is_one_shot", False, "no text ready to take")

        c1 = lib.ior_engine_voice_start(engine, b"", 0)
        c2 = lib.ior_engine_voice_cancel(engine)
        c3 = lib.ior_engine_voice_poll(engine)
        # `take_text` is only defined after poll == 1; poll == 0 after a
        # cancel is the contract that proves nothing was committed.
        report("cancel_discards", (c1, c2, c3) == (1, 0, 0),
               f"states {c1}->{c2}, poll={c3}")
    finally:
        free_engine(lib, engine)


def check_press_to_finish(lib, args, wav, tmp, report):
    """The second press while recording ENDS the session: start -> 1,
    finish -> 2, settle -> 0 with the full-audio transcript committed."""
    stub = start_asr_stub("再按一次结束", delay=0.3)
    try:
        with engine_configured(lib, os.path.join(tmp, "press-finish"), stub["endpoint"],
                               "stub-asr", 5000, wav) as engine:
            if not engine:
                report("press_again_finishes", False, "engine not created")
                return
            result = run_lifecycle(lib, engine, 0.4, 20)
            states = result["states"]
            report("press_again_finishes",
                   states == (0, STATE_RECORDING, STATE_FINALIZING, STATE_IDLE)
                   and result["ready"] == 1 and result["text"] == "再按一次结束",
                   f"states {states} poll={result['ready']} text={result['text']!r}")
    finally:
        stub["close"]()


def check_capture_errors(lib, args, wav, tmp, report):
    """Empty capture and a missing recorder both land in state 3."""
    stub = start_asr_stub("unused")
    try:
        for name, command, needle in (
            ("empty_capture", "cat /dev/null", "captured no audio"),
            ("missing_recorder", "ior-voice-missing-recorder", "capture spawn"),
        ):
            with engine_configured(lib, os.path.join(tmp, name), stub["endpoint"], "stub-asr",
                                   5000, wav, capture_command=command) as engine:
                if not engine:
                    report(name, False, "engine not created")
                    continue
                lib.ior_engine_voice_start(engine, None, 0)
                lib.ior_engine_voice_finish(engine)
                state, _ = settle(lib, engine, STATE_ERROR, 10)
                error = c_str(lib.ior_engine_voice_last_error(engine))
                ready = lib.ior_engine_voice_poll(engine)
                text = c_str(lib.ior_engine_voice_take_text(engine))
                report(name, state == STATE_ERROR and needle in error and not text,
                       f"state={state} poll={ready} text={text!r} error={error.strip()[:100]!r}")
    finally:
        stub["close"]()


def check_error_channel(lib, args, wav, tmp, report):
    """Unreachable ASR endpoint -> state 3 + last_error; press restarts."""
    with engine_configured(lib, os.path.join(tmp, "bad-endpoint"), "http://127.0.0.9:1/x",
                           "auto", 1500, wav) as engine:
        if not engine:
            report("error_state_3", False, "engine not created")
            return
        lib.ior_engine_voice_start(engine, None, 0)
        time.sleep(0.4)
        lib.ior_engine_voice_finish(engine)
        state, _ = settle(lib, engine, STATE_ERROR, 12)
        error = c_str(lib.ior_engine_voice_last_error(engine))
        report("error_state_3", state == STATE_ERROR, f"state={state}")
        report("last_error_non_empty", len(error.strip()) > 0, error.strip()[:120])

        after = lib.ior_engine_voice_start(engine, None, 0)
        gone = c_str(lib.ior_engine_voice_last_error(engine))
        lib.ior_engine_voice_cancel(engine)
        report("error_dismiss_restart", after == STATE_RECORDING and gone == "",
               f"after-start={after} last_error={gone!r}")


def check_auth_header(lib, args, wav, tmp, report):
    """`[asr]` api_key / api_key_env reach the wire as `Authorization:
    Bearer ...`; neither set sends no header. Reports set/unset only."""
    unset_env, env_name = "IOR_TEST_UNSET_VAR", "IOR_TEST_ENV_VAR"
    os.environ.pop(unset_env, None)
    stub = start_asr_stub("鉴权转写")
    try:
        cases = (  # name, api_key, api_key_env, env value (None = unset), expected header
            ("auth_header_config_key", "test-key-123", unset_env, None, "Bearer test-key-123"),
            ("auth_header_env", "", env_name, "env-key-456", "Bearer env-key-456"),
            ("auth_header_absent", "", unset_env, None, ""),
        )
        for name, key, env, env_value, expected in cases:
            if env_value is not None:
                os.environ[env] = env_value
            try:
                with engine_configured(lib, os.path.join(tmp, name), stub["endpoint"], "stub-asr",
                                       5000, wav, asr_api_key=key, asr_api_key_env=env) as engine:
                    if not engine:
                        report(name, False, "engine not created")
                        continue
                    result = run_lifecycle(lib, engine, 0.4, 20)
                    header = authorization(stub["requests"][-1][1]) if stub["requests"] else None
                    # set/unset only -- the value never reaches the report
                    report(name, header == expected and result["ready"] == 1,
                           f"authorization header {'set' if header else 'not set'} "
                           f"committed={result['ready'] == 1}")
            finally:
                if env_value is not None:
                    os.environ.pop(env, None)
    finally:
        stub["close"]()


def check_llm_roundtrip(lib, args, wav, tmp, report):
    """Polish armed (ctrl+1) against stubs: the chat request's user content
    is the raw transcript (filler words and all), the system prompt carries
    no cursor context even though voice_start got one, and the stub answer
    -- not the transcript -- commits."""
    asr = start_asr_stub(RAW_WITH_FILLERS)
    llm = start_llm_stub("今天天气很好。")
    try:
        with engine_configured(lib, os.path.join(tmp, "polish-round"), asr["endpoint"], "stub-asr",
                               5000, wav, llm={"endpoint": llm["endpoint"], "timeout_ms": 5000},
                               polish=POLISH_HOTKEY) as engine:
            if not engine:
                report("llm_answer_round", False, "engine not created")
                return
            keysym = lib.ior_engine_voice_polish_hotkey_keysym(engine)
            mods = lib.ior_engine_voice_polish_hotkey_mods(engine)
            name = c_str(lib.ior_engine_voice_polish_hotkey_name(engine))
            idle = lib.ior_engine_voice_polish(engine)
            report("polish_hotkey_metadata",
                   keysym == 0x31 and mods != 0 and name == POLISH_HOTKEY and idle == 0
                   and lib.ior_engine_voice_polish_armed(engine) == 0,
                   f"keysym=0x{keysym:x} mods={mods} name={name!r} polish_idle={idle}")

            result = run_lifecycle(lib, engine, 0.4, 20, polish=True,
                                   context=DECOY_CONTEXT.encode("utf-8"))
            report("llm_answer_round",
                   result["ready"] == 1 and result["text"] == "今天天气很好。"
                   and result["armed"] == (1, 1),
                   f"text={result['text'].strip()[:80]!r} armed={result['armed']} "
                   f"journal={result['journal'].strip()[-120:]!r}")
            prompt = system_prompt(llm["requests"])
            user = user_content(llm["requests"])
            report("llm_prompt_raw_transcript",
                   len(llm["requests"]) == 1 and user == RAW_WITH_FILLERS
                   and "光标上下文" not in prompt and DECOY_CONTEXT not in prompt
                   and bool(prompt.strip()),
                   f"chats={len(llm['requests'])} user={user[:60]!r} prompt_head={prompt[:60]!r}")
    finally:
        asr["close"]()
        llm["close"]()


def check_llm_fallback(lib, args, wav, tmp, report):
    """Dead LLM endpoint with polish armed: the raw transcript commits."""
    stub = start_asr_stub("原始转写文本")
    try:
        llm = {"endpoint": DEAD_LLM_ENDPOINT, "model": "dead-model",
               "timeout_ms": 1000, "max_tokens": 32}
        with engine_configured(lib, os.path.join(tmp, "llm-fallback"), stub["endpoint"], "stub-asr",
                               5000, wav, llm=llm, polish=POLISH_HOTKEY) as engine:
            if not engine:
                report("llm_fallback_raw", False, "engine not created")
                return
            result = run_lifecycle(lib, engine, 0.4, 20, polish=True)
            journal = result["journal"]
            report("llm_fallback_raw", result["text"] == "原始转写文本",
                   f"text={result['text']!r}")
            report("llm_fallback_journal",
                   "voice llm failed" in journal and "committing raw transcript" in journal,
                   journal.strip()[-160:])
    finally:
        stub["close"]()


def check_llm_real(lib, args, wav, tmp, report):
    """Real chat endpoint with polish armed: the committed text is an
    answer, not the raw transcript."""
    if not args.llm_endpoint:
        print("WARN  llm_real_round  skipped (no --llm-endpoint)")
        return
    stub = start_asr_stub("中国的首都是哪里")
    try:
        llm = {"endpoint": args.llm_endpoint, "model": args.llm_model,
               "timeout_ms": args.llm_timeout_ms, "max_tokens": 512,
               "disable_thinking": args.llm_disable_thinking}
        with engine_configured(lib, os.path.join(tmp, "llm-real"), stub["endpoint"], "stub-asr",
                               5000, wav, llm=llm, polish=POLISH_HOTKEY) as engine:
            if not engine:
                report("llm_real_round", False, "engine not created")
                return
            budget = max(40, args.llm_timeout_ms / 1000 + 10)
            result = run_lifecycle(lib, engine, 0.4, budget, polish=True)
            ok = (result["ready"] == 1 and result["text"].strip() not in ("", "中国的首都是哪里")
                  and "北京" not in result["text"]
                  and result["armed"] == (1, 1))
            report("llm_real_round", ok,
                   f"text={result['text'].strip()[:80]!r} armed={result['armed']} "
                   f"journal={result['journal'].strip()[-120:]!r}")
    finally:
        stub["close"]()


def check_no_polish_hotkey(lib, args, wav, tmp, report):
    """`polish_hotkey = "none"` or `[llm] enabled = false`: no polish hotkey
    (keysym 0, empty name), `voice_polish` outside state 1 is a no-op that
    leaves the flag 0, and the raw transcript commits."""
    stub = start_asr_stub("不润色的转写")
    try:
        for name, polish, llm in (
            ("polish_hotkey_none", None, {"endpoint": DEAD_LLM_ENDPOINT, "timeout_ms": 5000}),
            ("polish_inert_llm_disabled", POLISH_HOTKEY, None),
        ):
            with engine_configured(lib, os.path.join(tmp, name), stub["endpoint"], "stub-asr",
                                   5000, wav, llm=llm, polish=polish) as engine:
                if not engine:
                    report(name, False, "engine not created")
                    continue
                keysym = lib.ior_engine_voice_polish_hotkey_keysym(engine)
                mods = lib.ior_engine_voice_polish_hotkey_mods(engine)
                hotkey_name = c_str(lib.ior_engine_voice_polish_hotkey_name(engine))
                toggle = lib.ior_engine_voice_polish(engine)
                result = run_lifecycle(lib, engine, 0.4, 20)
                report(name, keysym == 0 and mods == 0 and hotkey_name == "" and toggle == 0
                       and result["ready"] == 1 and result["text"] == "不润色的转写",
                       f"keysym=0x{keysym:x} mods={mods} name={hotkey_name!r} "
                       f"polish_outside_recording={toggle} text={result['text']!r}")
    finally:
        stub["close"]()


def check_live(lib, args, wav, tmp, report):
    """Live partial while recording; the final text is the full audio."""
    replay = os.path.join(tmp, "replay.sh")
    write_replay_script(replay, wav)
    command = f"sh {shlex.quote(replay)} {shlex.quote(wav)}"
    try:
        with engine_configured(lib, os.path.join(tmp, "live"), args.endpoint, "auto", 15000,
                               wav, live=True, interval_ms=600, capture_command=command) as engine:
            if not engine:
                report("live_partial", False, "engine not created")
                return
            # Let the replay stream the whole fixture before the second press
            # so the final round really has more audio than any live snapshot.
            stream_s = max(math.ceil(os.path.getsize(wav) / 32000) * 0.9 + 0.6, 2.0)
            s1 = lib.ior_engine_voice_start(engine, None, 0)
            report("live_start", s1 == STATE_RECORDING, f"state={s1}")
            (partial, answer, state), journal = live_spin(lib, engine, False, stream_s + 8.0,
                                                          min_s=stream_s)
            error = c_str(lib.ior_engine_voice_last_error(engine))
            report("live_partial", state == STATE_RECORDING and bool(partial.strip()),
                   f"state={state} partial={partial.strip()[:80]!r} "
                   f"answer={answer.strip()[:40]!r} error={error.strip()[:80]!r} "
                   f"journal={journal.strip()[-120:]!r}")
            s2 = lib.ior_engine_voice_finish(engine)
            end, journal = settle(lib, engine, STATE_IDLE, 30)
            ready = lib.ior_engine_voice_poll(engine)
            final = c_str(lib.ior_engine_voice_take_text(engine))
            report("finish_from_live", s2 == STATE_FINALIZING and end == STATE_IDLE
                   and ready == 1, f"states {s2}->{end}, poll={ready}")
            try:
                direct = direct_transcribe(args.endpoint, wav)
                same = normalize_text(final) == normalize_text(direct)
                report("live_final_full_audio", same,
                       f"final={final.strip()[:60]!r} direct={direct.strip()[:60]!r}")
            except Exception as err:  # noqa: BLE001 - driver reports, never crashes
                report("live_final_full_audio", False, f"direct ASR failed: {err}")
            report("live_no_degrade", "live partials failing" not in journal,
                   journal.strip()[-160:])
    finally:
        subprocess.run(["pkill", "-f", replay], check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def check_live_answer(lib, args, wav, tmp, report):
    """Live polish is opt-in per recording. Armed (what ctrl+1 does): a
    live round also yields an answer preview; switched off: it clears.
    Unarmed: no chat request at all, the live transcript still shows and
    the raw transcript commits."""
    asr = start_asr_stub("实时转写")
    llm = start_llm_stub("实时回答")
    replay = os.path.join(tmp, "replay-answer.sh")
    write_replay_script(replay, wav, block_bytes=16000, sleep_s=0.4)
    try:
        command = f"sh {shlex.quote(replay)} {shlex.quote(wav)}"
        with engine_configured(lib, os.path.join(tmp, "live-answer"), asr["endpoint"], "stub-asr",
                               5000, wav, live=True, interval_ms=300, capture_command=command,
                               llm={"endpoint": llm["endpoint"], "timeout_ms": 5000},
                               polish=POLISH_HOTKEY) as engine:
            if not engine:
                report("live_answer_preview", False, "engine not created")
                return
            # Phase 1: armed right after the start (the ctrl+1 tap).
            s1 = lib.ior_engine_voice_start(engine, None, 0)
            armed = lib.ior_engine_voice_polish(engine)
            flag = lib.ior_engine_voice_polish_armed(engine)
            (transcript, answer, state), journal = live_spin(lib, engine, True, 10)
            report("live_answer_preview",
                   s1 == STATE_RECORDING and armed == 1 and flag == 1
                   and state == STATE_RECORDING and bool(answer.strip())
                   and bool(transcript.strip()),
                   f"state={state} armed={armed}/{flag} transcript={transcript.strip()[:40]!r}"
                   f" answer={answer.strip()[:60]!r} chats={len(llm['requests'])}")
            chats = len(llm["requests"])
            off = lib.ior_engine_voice_polish(engine)
            flag_off = lib.ior_engine_voice_polish_armed(engine)
            (transcript, cleared, state), _ = live_spin(lib, engine, False, 0.6)
            report("polish_off_clears_preview",
                   off == 0 and flag_off == 0 and state == STATE_RECORDING
                   and cleared == "" and bool(transcript.strip()),
                   f"off={off} armed={flag_off} state={state} answer={cleared[:40]!r} "
                   f"transcript={transcript.strip()[:40]!r}")
            lib.ior_engine_voice_cancel(engine)

            # Phase 2: a fresh recording WITHOUT arming polish.
            s1b = lib.ior_engine_voice_start(engine, None, 0)
            (transcript, answer, state), _ = live_spin(lib, engine, False, 10)
            s2 = lib.ior_engine_voice_finish(engine)
            end, _ = settle(lib, engine, STATE_IDLE, 20)
            ready = lib.ior_engine_voice_poll(engine)
            text = c_str(lib.ior_engine_voice_take_text(engine))
            report("no_polish_no_llm_call",
                   s1b == STATE_RECORDING and state == STATE_RECORDING
                   and bool(transcript.strip()) and answer == ""
                   and len(llm["requests"]) == chats and len(asr["requests"]) >= 2
                   and s2 == STATE_FINALIZING and end == STATE_IDLE and ready == 1
                   and text == "实时转写",
                   f"state={state} transcript={transcript.strip()[:40]!r} answer={answer[:40]!r} "
                   f"live_chats={len(llm['requests']) - chats} states {s2}->{end} "
                   f"poll={ready} text={text!r}")
    finally:
        asr["close"]()
        llm["close"]()
        subprocess.run(["pkill", "-f", replay], check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def check_final_streaming_preview(lib, args, wav, tmp, report):
    """During STATE_FINALIZING (state 2), final polish deltas stream into
    `partial_text` (replacing '整理中…') before `Final` commits."""
    answer = "整理后的润色结果"
    asr = start_asr_stub("嗯那个整理后的润色结果")
    llm = start_llm_stub(answer, chunk_delay=0.25)
    replay = os.path.join(tmp, "replay-final-stream.sh")
    write_replay_script(replay, wav, block_bytes=16000, sleep_s=0.3)
    try:
        command = f"sh {shlex.quote(replay)} {shlex.quote(wav)}"
        with engine_configured(lib, os.path.join(tmp, "final-stream"), asr["endpoint"], "stub-asr",
                               5000, wav, live=False, capture_command=command,
                               llm={"endpoint": llm["endpoint"], "timeout_ms": 5000},
                               polish=POLISH_HOTKEY) as engine:
            if not engine:
                report("final_polish_streaming_preview", False, "engine not created")
                return
            s1 = lib.ior_engine_voice_start(engine, None, 0)
            armed = lib.ior_engine_voice_polish(engine)
            time.sleep(0.4)
            s2 = lib.ior_engine_voice_finish(engine)
            seen = []
            deadline = time.monotonic() + 10.0
            ready = 0
            while time.monotonic() < deadline:
                ready = lib.ior_engine_voice_poll(engine)
                state = lib.ior_engine_voice_state(engine)
                partial = c_str(lib.ior_engine_voice_partial_text(engine))
                if state == STATE_FINALIZING and partial and (not seen or seen[-1] != partial):
                    seen.append(partial)
                if ready == 1 or state in (STATE_IDLE, STATE_ERROR):
                    break
                time.sleep(0.03)
            final = c_str(lib.ior_engine_voice_take_text(engine))
            report("final_polish_streaming_preview",
                   s1 == STATE_RECORDING and armed == 1 and s2 == STATE_FINALIZING
                   and bool(seen) and any(answer.startswith(p) and len(p) < len(answer) for p in seen)
                   and ready == 1 and final == answer,
                   f"seen={seen!r} ready={ready} final={final!r}")
    finally:
        asr["close"]()
        llm["close"]()
        subprocess.run(["pkill", "-f", replay], check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def keyword_list(wav_path):
    """Sidecar <stem>.keywords (one per line) or the built-in hint."""
    sidecar = os.path.splitext(wav_path)[0] + ".keywords"
    if os.path.exists(sidecar):
        with open(sidecar, encoding="utf-8") as f:
            words = [line.strip() for line in f if line.strip()]
        if words:
            return words
    stem = os.path.splitext(os.path.basename(wav_path))[0]
    return list(KEYWORD_HINTS.get(stem, ()))


def check_corpus(lib, args, wav_dir, tmp, report):
    """Transcribes every wav in a directory; reports keyword hit rate."""
    wavs = sorted(
        os.path.join(wav_dir, name)
        for name in os.listdir(wav_dir)
        if name.lower().endswith(".wav")
    )
    report("corpus_found", bool(wavs), f"{len(wavs)} wav file(s) in {wav_dir}")
    hits = 0
    total = 0
    for wav in wavs:
        root = tempfile.mkdtemp(prefix="ior-cabi-corpus-", dir=tmp)
        with engine_configured(lib, root, args.endpoint, "auto", 15000, wav) as engine:
            if not engine:
                report(f"corpus:{os.path.basename(wav)}", False, "engine not created")
                continue
            result = run_lifecycle(lib, engine, 0.3, 25)
            transcript = result["text"].strip()
            keywords = keyword_list(wav)
            matched = [word for word in keywords if word in transcript]
            hits += len(matched)
            total += len(keywords)
            report(f"corpus:{os.path.basename(wav)}", bool(transcript),
                   f"transcript={transcript[:80]!r} keywords={matched}/{keywords}")
    rate = f"{hits}/{total}" if total else "n/a"
    print(f"INFO  corpus keyword hit rate: {rate}")


def run_checks(lib, args, wav, tmp):
    """Returns the number of failed checks."""
    failed = 0

    def report(name, ok, detail=""):
        nonlocal failed
        print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  [{detail}]" if detail else ""))
        failed += 0 if ok else 1

    check_null_engine(lib, report)
    check_main(lib, args, wav, tmp, report)
    check_press_to_finish(lib, args, wav, tmp, report)
    check_capture_errors(lib, args, wav, tmp, report)
    check_error_channel(lib, args, wav, tmp, report)
    check_auth_header(lib, args, wav, tmp, report)
    check_llm_roundtrip(lib, args, wav, tmp, report)
    check_llm_fallback(lib, args, wav, tmp, report)
    check_llm_real(lib, args, wav, tmp, report)
    check_no_polish_hotkey(lib, args, wav, tmp, report)
    check_live(lib, args, wav, tmp, report)
    check_live_answer(lib, args, wav, tmp, report)
    check_final_streaming_preview(lib, args, wav, tmp, report)
    check_personal_lexicon(
        lib, args, wav, tmp, report,
        engine_configured=engine_configured,
        run_lifecycle=run_lifecycle,
        polish_hotkey=POLISH_HOTKEY,
    )
    if os.path.isdir(args.wav):
        check_corpus(lib, args, args.wav, tmp, report)
    return failed


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    lib_ext = "dylib" if sys.platform == "darwin" else "so"
    ap.add_argument("--engine", default=os.path.join(root, "target", "release", f"libior_engine.{lib_ext}"))
    ap.add_argument("--endpoint", default="http://node02:8000/v1/audio/transcriptions")
    ap.add_argument("--llm-endpoint", default="",
                    help="chat completions URL; omitted = the real-LLM round is skipped with WARN")
    ap.add_argument("--llm-model", default=DEFAULT_LLM_MODEL)
    ap.add_argument("--llm-timeout-ms", type=int, default=30000)
    ap.add_argument("--llm-disable-thinking", action="store_true",
                    help="send chat_template_kwargs.enable_thinking=false (Qwen3)")
    ap.add_argument("--wav", default="/tmp/ior-voice-test.wav",
                    help="wav file, or a directory of wav files (corpus mode)")
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()

    if os.path.isdir(args.wav):
        wavs = sorted(
            os.path.join(args.wav, name)
            for name in os.listdir(args.wav)
            if name.lower().endswith(".wav")
        )
        if not wavs:
            print(f"FAIL  stub_wav  [no .wav files in {args.wav}]")
            return 1
        wav = wavs[0]
    else:
        wav = args.wav
        problem = ensure_wav(wav)
        if problem:
            print(f"FAIL  stub_wav  [{problem}]")
            return 1

    lib = wire_prototypes(ctypes.CDLL(args.engine))
    print(f"engine: {args.engine} (abi {lib.ior_engine_abi_version()})")
    print(f"asr: {args.endpoint}")
    print(f"llm: {args.llm_endpoint or '(real round skipped; stubs only)'}")
    tmp = tempfile.mkdtemp(prefix="ior-cabi-")
    try:
        failed = run_checks(lib, args, wav, tmp)
    finally:
        # Only this run's tree (a /tmp/ior-cabi-* sweep would hit a concurrent run).
        if args.keep:
            print(f"kept: {tmp}")
        else:
            shutil.rmtree(tmp, ignore_errors=True)
    print(f"{failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
