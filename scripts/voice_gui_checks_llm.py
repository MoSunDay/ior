"""Layer C checks for the voice GUI driver that go through the polish
hotkey and the LLM: live rounds with polish armed, no cursor context in
the prompt, ctrl+1 arming/disarming, the raw-transcript fallback when the
chat fails, config-by-restart and the dead chat endpoint with real ASR.

The session helpers and the pure key-state checks stay in
voice_gui_checks.py; this is a separate module only because of the
400-line limit for new files (the driver imports both).
"""
import time

from voice_cabi_stubs import start_asr_stub, start_llm_stub, system_prompt, user_content
from voice_gui_checks import (POLISH_KEY, STUB_TRANSCRIPT, close_clients, finish,
                              has, hotkey_presses, new_session, record_and_finish,
                              tap_hotkey, toml)
from voice_gui_client import (confirm, journal_cursor, journal_raw_after,
                              panel_mapped, press, xdotool)


def check_live_rounds(ctx, report):
    session = new_session(ctx["env"], "live")
    try:
        asr, llm = ctx["asr"], ctx["llm"]
        env = ctx["env"]
        tap_hotkey(env)
        time.sleep(0.3)
        xdotool(env, "key", POLISH_KEY)  # armed: each live round also polishes
        # Total ~3.5 s lands mid-interval (live_interval_ms=1000), avoiding the
        # 3.0 s boundary where the 3rd live snapshot could equal the final size.
        time.sleep(3.1)
        partials, chats = len(asr["requests"]), len(llm["requests"])
        finish(session, 12.0)
        # The final round sends everything captured so far: strictly more
        # audio than any live snapshot taken before the finishing press.
        sizes = [len(body) for _, _, body in asr["requests"]]
        final_full = len(sizes) > partials and max(sizes[partials:]) > max(sizes[:partials])
        report("C03 live_rounds", partials >= 2 and chats >= 1 and final_full
               and has(session, "polish (state 1 -> armed=1)")
               and has(session, "hotkey press (state 1 -> 2)"),
               f"partials_before_finish={partials} live_chats={chats} sizes={sizes}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_no_context(ctx, report):
    """The text typed before the session and the cursor position never reach
    the prompt: the chat request carries the system prompt + raw transcript."""
    session = new_session(ctx["env"], "context")
    try:
        xdotool(ctx["env"], "type", "--delay", "30", "项目 ior ")
        ctx["llm"]["requests"].clear()
        record_and_finish(session, 1.5, polish=True)
        requests = ctx["llm"]["requests"]
        prompts = [system_prompt(requests, i) for i in range(len(requests))]
        clean = bool(prompts) and all("项目 ior" not in p and "光标上下文" not in p
                                      and "光标前" not in p and "光标后" not in p
                                      for p in prompts)
        tail = prompts[-1][-100:].replace("\n", " / ") if prompts else ""
        report("C12 no_context_prompt", clean and user_content(requests) == STUB_TRANSCRIPT,
               f"chats={len(prompts)} user={user_content(requests)[:60]!r} prompt_tail={tail!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_polish_toggle(ctx, report):
    """ctrl+1 while recording arms polish, again disarms it: both taps are
    journal anchors, neither reaches the client, and the disarmed final
    round commits the raw transcript."""
    session = new_session(ctx["env"], "polish")
    try:
        env = ctx["env"]
        tap_hotkey(env)
        time.sleep(0.5)
        xdotool(env, "key", POLISH_KEY)
        time.sleep(0.5)
        xdotool(env, "key", POLISH_KEY)
        time.sleep(0.5)
        finish(session, 12.0)
        text = confirm(env, session["client"])
        report("C19 polish_toggle",
               has(session, "polish (state 1 -> armed=1)")
               and has(session, "polish (state 1 -> armed=0)")
               and has(session, "poll (state 2 -> 0)") and text == STUB_TRANSCRIPT,
               f"on={has(session, 'polish (state 1 -> armed=1)')} "
               f"off={has(session, 'polish (state 1 -> armed=0)')} text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_polish_key_idle(ctx, report):
    """ctrl+1 outside a recording belongs to the app: no voice/polish
    anchor, no panel, nothing committed. The zenity entry starts empty
    (`--text` is the dialog label, not `--entry-text`); GTK binds Ctrl+1
    to nothing, so both "" and "1" pass."""
    session = new_session(ctx["env"], "polish-idle")
    try:
        env = ctx["env"]
        press(env, session["client"], POLISH_KEY)
        time.sleep(0.6)
        panel = panel_mapped(env)
        text = confirm(env, session["client"])
        quiet = (not has(session, "polish (") and not hotkey_presses(session)
                 and not has(session, "poll (state"))
        report("C20 polish_key_idle", quiet and not panel and text in ("", "1"),
               f"quiet={quiet} panel={panel} client={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_llm_fallback(ctx, report):
    session = new_session(ctx["env"], "fallback")
    try:
        record_and_finish(session, 1.5, polish=True)
        text = confirm(ctx["env"], session["client"])
        report("C13 llm_fallback", text == STUB_TRANSCRIPT
               and has(session, "voice llm failed")
               and has(session, "committing raw transcript")
               and has(session, "poll (state 2 -> 0)"), f"text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_restart(ctx, report):
    """Hermetic on purpose: the config is rebuilt from `original` here (so
    the stub group's ASR endpoint is gone), and C17/C18 must not depend on
    node04 being up -- a dead real ASR fails both for environmental reasons
    (seen 2026-12-06: `asr model auto not resolved`, no commit)."""
    env = ctx["env"]
    stub_b = start_llm_stub("重启后的回答")
    stub_asr = start_asr_stub(STUB_TRANSCRIPT, delay=0.6)
    try:
        ctx["configure"]({("llm", "endpoint"): toml(stub_b["endpoint"]),
                          ("asr", "endpoint"): toml(stub_asr["endpoint"]),
                          ("asr", "timeout_ms"): "15000"})
        boot_cursor = journal_cursor()
        ctx["restart"]()
        time.sleep(1.0)
        session = new_session(env, "restart")
        boot = journal_raw_after(boot_cursor)
        record_and_finish(session, 1.5, polish=True)
        text = confirm(env, session["client"])
        loaded = any("Loaded addon ior" in line for line in boot)
        model = any("asr model auto ->" in line for line in boot)
        report("C17 config_by_restart", text == "重启后的回答" and stub_b["requests"],
               f"text={text!r} requests={len(stub_b['requests'])}")
        report("C18 clean_restart", loaded and model and has(session, "hotkey press (state 0 -> 1)"),
               f"loaded={loaded} model_line={model}")
        return session
    finally:
        stub_b["close"]()
        stub_asr["close"]()


def check_llm_dead_real(ctx, report, expected):
    """Real ASR, unreachable chat endpoint with polish armed: the raw
    transcript commits."""
    session = new_session(ctx["env"], "llm-dead")
    try:
        record_and_finish(session, 6.8, polish=True)  # the whole fixture wav, trickled
        text = confirm(ctx["env"], session["client"])
        report("D02 llm_dead_raw_transcript",
               text == expected and has(session, "voice llm failed")
               and has(session, "committing raw transcript"), f"text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise
