"""Layer C checks for the voice GUI driver: one function per check.

The voice hotkey is a toggle: one tap (press + release) starts recording,
the next tap finishes it (stop capture -> full-audio ASR -> one polish
round when armed -> commit). `record_and_finish` sends that pair; the
`polish` flag taps ctrl+1 in between (the only way a chat request is ever
made). Each check opens its own text client, drives the keys with real X11
events and asserts on (a) journal anchors, (b) the panel window being
mapped, and (c) exactly what the client received. Services and the config
come in through `ctx` (see voice_gui_driver.run_checks).

This module holds the session helpers shared by every check plus the
key-state checks that need no LLM (focus, press, Esc, finalizing, focus
loss, auto-repeat, quick tap, the error state). The polish hotkey / LLM /
restart checks live in voice_gui_checks_llm.py.
"""
import time

from voice_gui_client import (confirm, im_name, journal_after, journal_cursor,
                              kill_client, open_client, panel_mapped, press,
                              xdotool)

PREFIX = "ior-e2e-"
HOTKEY = "ctrl+grave"
POLISH_KEY = "ctrl+1"
STUB_TRANSCRIPT = "你好世界"
STUB_ANSWER = "你好，世界！"


def toml(value):
    return '"' + str(value).replace("\\", "\\\\").replace('"', '\\"') + '"'


def wait_for(predicate, timeout_s=10.0):
    """Sleeps until `predicate()` holds; returns its last value."""
    deadline = time.time() + timeout_s
    while True:
        value = predicate()
        if value or time.time() >= deadline:
            return value
        time.sleep(0.1)


def new_session(env, title):
    """Fresh text client + journal cursor; returns a plain dict."""
    client = open_client(env, PREFIX + title)
    return {"env": env, "client": client, "cursor": journal_cursor(),
            "title": title}


def lines_of(session):
    return journal_after(session["cursor"])


def has(session, anchor):
    return any(anchor in line for line in lines_of(session))


def hotkey_presses(session):
    """Journal lines with a hotkey press state transition. Auto-repeat
    pairs swallowed inside the grace window print no such line."""
    return [line for line in lines_of(session) if "hotkey press (state" in line]


SETTLED = ("poll (state 2 -> 0)", "poll (state 1 -> 3)", "poll (state 2 -> 3)")


def settled(session):
    """True once the journal shows the session ending (commit or error)."""
    return any(has(session, anchor) for anchor in SETTLED)


def tap_hotkey(env):
    """One physical tap of the voice hotkey: press, then release."""
    xdotool(env, "key", HOTKEY)


def finish(session, settle=10.0):
    """The second tap: stop, final round, commit; waits for the journal to
    show the end (or the settle budget)."""
    tap_hotkey(session["env"])
    wait_for(lambda: settled(session), settle)
    time.sleep(0.4)


def record_and_finish(session, seconds, polish=False, settle=10.0):
    """Tap to start, wait `seconds`, tap to finish. `polish` taps ctrl+1
    right after the start (journal `polish (state 1 -> armed=1)`)."""
    env = session["env"]
    tap_hotkey(env)
    if polish:
        time.sleep(0.3)
        xdotool(env, "key", POLISH_KEY)
    time.sleep(seconds)
    finish(session, settle)


def hold_release(session, seconds, esc_after=None, settle=10.0):
    """Compatibility name (voice_gui_term.T2 still imports it): a toggle
    pair WITH polish armed, i.e. what the old hold did once the LLM was
    live. `esc_after` is accepted and ignored (Esc has its own checks)."""
    del esc_after
    record_and_finish(session, seconds, polish=True, settle=settle)


def close_clients(*sessions):
    for session in sessions:
        if session:
            kill_client(session["client"])


def check_focus_and_press(ctx, report):
    session = new_session(ctx["env"], "focus")
    try:
        report("C01 focus_im", im_name(ctx["env"]) == "ior",
               f"fcitx5-remote -n -> {im_name(ctx['env'])!r}")
        idle_panel = panel_mapped(ctx["env"])
        tap_hotkey(ctx["env"])
        time.sleep(0.7)
        during = panel_mapped(ctx["env"])  # still recording: the release did nothing
        time.sleep(0.8)
        leaked = has(session, "hotkey press (state 1 -> 2)")
        finish(session)
        report("C02 press_start", has(session, "hotkey press (state 0 -> 1)")
               and during and not idle_panel and not leaked,
               f"press={has(session, 'hotkey press (state 0 -> 1)')} "
               f"release_finished={leaked} panel_during={during} panel_idle={idle_panel}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_press_and_commit(ctx, report, expect=None):
    session = new_session(ctx["env"], "commit")
    try:
        record_and_finish(session, 2.2, polish=True)
        lines = lines_of(session)
        text = confirm(ctx["env"], session["client"])
        anchors = [line for line in lines
                   if "hotkey" in line or "poll" in line or "polish (" in line]
        ordered = (has(session, "hotkey press (state 0 -> 1)")
                   and has(session, "hotkey press (state 1 -> 2)")
                   and has(session, "poll (state 2 -> 0)"))
        report("C04 press_finish", ordered and not panel_mapped(ctx["env"]),
               " | ".join(a.split("ior: voice: ")[-1] for a in anchors))
        single = text.count("`") == 0 and "\n" not in text and bool(text)
        if expect is not None:
            single = single and text == expect
        else:  # real LLM: a non-empty polished sentence
            single = single and len(text) >= 6
        report("C05 single_commit", single, f"client received {text!r}")
        return session, text
    except Exception:
        close_clients(session)
        raise


def check_esc_recording(ctx, report):
    session = new_session(ctx["env"], "esc-rec")
    try:
        env = ctx["env"]
        tap_hotkey(env)
        time.sleep(0.8)
        press(env, session["client"], "Escape")
        time.sleep(2.0)
        text = confirm(env, session["client"])
        report("C06 esc_recording", text == ""
               and not has(session, "hotkey press (state 1 -> 2)"),
               f"text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_esc_finalizing(ctx, report):
    session = new_session(ctx["env"], "esc-fin")
    try:
        env = ctx["env"]
        tap_hotkey(env)
        time.sleep(1.2)
        tap_hotkey(env)  # finish -> state 2
        time.sleep(0.15)
        press(env, session["client"], "Escape")
        time.sleep(2.5)
        text = confirm(env, session["client"])
        report("C07 esc_finalizing", text == ""
               and has(session, "hotkey press (state 1 -> 2)")
               and not has(session, "poll (state 2 -> 0)"), f"text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_press_finalizing(ctx, report):
    session = new_session(ctx["env"], "press-fin")
    try:
        env = ctx["env"]
        tap_hotkey(env)
        time.sleep(1.2)
        tap_hotkey(env)
        time.sleep(0.15)
        tap_hotkey(env)  # press while finalizing = cancel
        time.sleep(2.5)
        text = confirm(env, session["client"])
        report("C08 press_finalizing", text == ""
               and has(session, "hotkey press (state 2 -> 0)"), f"text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_focus_loss(ctx, report):
    """The key is still held across the focus change (the X11 auto-repeat
    pairs then reach the new window): one session only, nothing committed."""
    first = new_session(ctx["env"], "focus-a")
    second = None
    try:
        env = ctx["env"]
        xdotool(env, "keydown", HOTKEY)
        time.sleep(0.6)
        second = new_session(env, "focus-b")  # steals the focus
        time.sleep(1.0)
        xdotool(env, "keyup", HOTKEY)
        time.sleep(1.5)
        text_b = confirm(env, second["client"])
        text_a = confirm(env, first["client"])
        report("C09 focus_loss", text_a == "" and text_b == ""
               and len(hotkey_presses(first)) == 1,
               f"a={text_a!r} b={text_b!r} presses={len(hotkey_presses(first))}")
        return first
    except Exception:
        close_clients(first, second)
        raise


def check_autorepeat(ctx, report):
    """Holding the key (X11 release+press pairs) neither ends the recording
    nor starts a second one; the release does nothing; the next tap ends it."""
    session = new_session(ctx["env"], "repeat")
    try:
        env = ctx["env"]
        xdotool(env, "keydown", HOTKEY)
        time.sleep(3.0)
        held_panel = panel_mapped(env)
        held_presses = len(hotkey_presses(session))
        xdotool(env, "keyup", HOTKEY)
        time.sleep(0.4)
        after_release = panel_mapped(env)
        finish(session)
        presses = len(hotkey_presses(session))
        text = confirm(env, session["client"])
        report("C10 autorepeat_swallow",
               held_presses == 1 and held_panel and after_release and presses == 2
               and has(session, "hotkey press (state 1 -> 2)") and "`" not in text,
               f"presses_while_held={held_presses} panel_held={held_panel} "
               f"panel_after_release={after_release} press_lines={presses} text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_quick_tap(ctx, report):
    """A tap whose release follows the press within the grace window starts
    the session (the release does nothing); the next tap commits."""
    session = new_session(ctx["env"], "tap")
    try:
        env = ctx["env"]
        tap_hotkey(env)
        time.sleep(0.5)
        recording = panel_mapped(env) and not has(session, "hotkey press (state 1 -> 2)")
        finish(session, 12.0)
        text = confirm(env, session["client"])
        report("C11 quick_tap", recording and has(session, "hotkey press (state 1 -> 2)")
               and has(session, "poll (state 2 -> 0)") and "`" not in text,
               f"recording_after_tap={recording} text={text!r}")
        return session
    except Exception:
        close_clients(session)
        raise


def check_error_state(ctx, report, name, anchor, expect_text=""):
    session = new_session(ctx["env"], "error")
    try:
        tap_hotkey(ctx["env"])
        time.sleep(1.2)
        finish(session, 12.0)
        # An instant capture failure surfaces while still recording
        # (state 1 -> 3); a slow one after the finishing press (2 -> 3).
        error_shown = (has(session, "poll (state 1 -> 3)")
                       or has(session, "poll (state 2 -> 3)"))
        panel = panel_mapped(ctx["env"])
        time.sleep(0.5)
        tap_hotkey(ctx["env"])  # dismiss + fresh start (state 3 -> 1)
        time.sleep(0.3)
        finish(session, 12.0)  # ends the same way (dead ASR) or fails again
        text = confirm(ctx["env"], session["client"])
        anchors = [line.split("ior: voice: ")[-1] for line in lines_of(session)
                   if "poll" in line or "hotkey" in line or "ior: voice:" in line]
        report(name, error_shown and has(session, anchor) and panel
               and has(session, "hotkey press (state 3 -> 1)") and text == expect_text,
               f"error_state={error_shown} panel={panel} "
               f"dismiss={has(session, 'hotkey press (state 3 -> 1)')} text={text!r} | "
               + " | ".join(anchors))
        return session
    except Exception:
        close_clients(session)
        raise
