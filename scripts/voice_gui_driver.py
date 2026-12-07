#!/usr/bin/env python3
"""GUI regression driver for the ior voice toggle hotkey (Layer C).

Drives the real desktop: fcitx5 + the installed addon, a zenity (GTK4)
entry as the text client, X11 key events via xdotool (tap, auto-repeat,
ctrl+1, Esc, focus loss) and the journal anchors the C++ shell prints.
The hotkey is a toggle: the first press starts recording, the second one
finishes it (stop capture -> full-audio ASR -> one polish round only when
ctrl+1 armed it -> commit); the release does nothing. Service variants are
switched by rewriting the live config and restarting fcitx5 (the engine
freezes `[voice]`/`[asr]`/`[llm]` at creation; there is no reload). The
config layout is the current one: top-level `[asr]` (not `[llm.asr]`) and
no `llm.live`. The original config is restored in a `finally` block.

Checks (exit code 0 iff every check passes):
  real services:  C01 focus/im  C02 press/panel  C04 press/finish
                  C05 single commit  C06 Esc while recording  C07 Esc while
                  finalizing  C08 press while finalizing  C09 focus loss
                  C10 auto-repeat  C11 quick tap  C20 ctrl+1 outside a
                  recording is forwarded
                  D02 dead LLM -> the raw transcript is committed
                  (the whole fixture, so the transcript is known)
  hermetic stubs: C03 live rounds  C12 no cursor context in the prompt
                  C19 ctrl+1 arms/disarms polish  C13 LLM failure
                  (HTTP 500) -> raw transcript
                  D01 ASR timeout  C14 dead ASR -> error state + dismiss
                  C15 empty capture  C16 capture spawn failure
                  C17 config by restart  C18 clean restart (own stubs, so
                  they run in every mode)
  hermetic stubs, --with-terminator (voice_gui_term.py): a throwaway
                  terminator-rust instance over plain XIM: T0 IC registered
                  + focused  T1 pinyin commit  T2 voice commit

Usage (a ~2-5 minute run owns the keyboard, the live config and fcitx5;
run it under the user systemd manager, e.g. `systemd-run --user --collect
python3 -u voice_gui_driver.py` -- an agent/tool harness cleans up its
descendant processes when the call ends, and a SIGKILLed run cannot
restore the config; see docs/VOICE-E2E-V3.md):
  voice_gui_driver.py [--display :0.0] [--config PATH] [--wav PATH]
                      [--transcript TEXT] [--restart-cmd CMD]
                      [--skip-stubs] [--only-stubs] [--with-terminator
                      [--terminator BIN] [--terminator-ctl BIN]]
"""
import argparse
import os
import re
import shutil
import signal
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from voice_cabi_stubs import start_asr_stub, start_llm_stub
from voice_gui_checks import (POLISH_KEY, PREFIX, STUB_ANSWER, STUB_TRANSCRIPT,
                              check_autorepeat, check_error_state,
                              check_esc_finalizing, check_esc_recording,
                              check_focus_and_press, check_focus_loss,
                              check_press_and_commit, check_press_finalizing,
                              check_quick_tap, close_clients, toml)
from voice_gui_checks_llm import (check_live_rounds, check_llm_dead_real,
                                  check_llm_fallback, check_no_context,
                                  check_polish_key_idle, check_polish_toggle,
                                  check_restart)
from voice_gui_client import (apply_overrides, dead_port, desktop_env,
                              restart_fcitx5, try_run, xdotool, write_trickle)
from voice_gui_term import (check_terminator, default_binary, sweep_terminator,
                            terminator_opts)


def sweep(env, term=None):
    """Closes leftover e2e dialogs (and a leftover terminator-rust e2e
    instance, by its control socket) from an aborted run."""
    for win in try_run(["xdotool", "search", "--name", "^" + PREFIX], env=env).split():
        xdotool(env, "windowclose", win, check=False)
    if term:
        sweep_terminator(term["sock"])


def missing_sections(text, overrides):
    """Sections named by `overrides` that `text` does not carry.
    apply_overrides inserts a missing key into an existing section but
    refuses an unknown section, so a live config in the old layout
    (`[llm.asr]`, no `[asr]`) must fail before anything is written."""
    present = {head.group(1).strip() for head in
               (re.match(r"\s*\[(.+?)\]", line) for line in text.splitlines()) if head}
    return sorted({section for section, _ in overrides if section not in present})


def write_config(ctx, overrides):
    text = apply_overrides(ctx["original"], {**ctx["base_overrides"], **overrides})
    with open(ctx["config"], "w", encoding="utf-8") as handle:
        handle.write(text)


def apply_variant(ctx, overrides):
    write_config(ctx, overrides)
    restart_fcitx5(ctx["env"], ctx["restart_cmd"])


REAL_CHECKS = (check_focus_and_press, check_press_and_commit,
               check_esc_recording, check_esc_finalizing, check_press_finalizing,
               check_focus_loss, check_autorepeat, check_quick_tap,
               check_polish_key_idle)


def run_checks(ctx, report):
    """Runs every check group; returns the number of failed checks."""
    sessions = []

    def guarded(fn, *args):
        try:
            result = fn(ctx, report, *args)
            sessions.extend(s for s in (result if isinstance(result, tuple) else (result,))
                            if isinstance(s, dict))
        except Exception as err:  # a broken check must not abort the run
            report(fn.__name__, False, f"exception: {err}")

    def flush():
        close_clients(*sessions)
        sessions.clear()

    if not ctx["only_stubs"]:
        apply_variant(ctx, {})
        for check in REAL_CHECKS:
            guarded(check)
        flush()
        apply_variant(ctx, {("llm", "endpoint"): toml(
            f"http://127.0.0.1:{dead_port()}/v1/chat/completions")})
        guarded(check_llm_dead_real, ctx["transcript"])
        flush()
    if not ctx["skip_stubs"]:
        run_stub_groups(ctx, report, guarded, flush)
    guarded(check_restart)
    flush()


def run_stub_groups(ctx, report, guarded, flush):
    """Hermetic groups: one fcitx5 restart per config variant."""
    asr = start_asr_stub(STUB_TRANSCRIPT, delay=0.6)
    llm = start_llm_stub(STUB_ANSWER)
    stub = {("asr", "endpoint"): toml(asr["endpoint"]),
            ("asr", "timeout_ms"): "15000",
            ("llm", "endpoint"): toml(llm["endpoint"]),
            ("voice", "live_interval_ms"): "1000"}
    ctx.update(asr=asr, llm=llm)
    failing = start_llm_stub("", status=500)
    slow = start_asr_stub(STUB_TRANSCRIPT, delay=3.0)
    try:
        apply_variant(ctx, stub)
        guarded(check_live_rounds)
        guarded(check_press_and_commit, STUB_ANSWER)
        guarded(check_no_context)
        guarded(check_polish_toggle)
        flush()
        if ctx["with_terminator"]:
            # Same variant (stub ASR + LLM, trickle capture), so no extra
            # fcitx5 restart; the instance lives only inside this check.
            guarded(check_terminator)
        apply_variant(ctx, {**stub, ("llm", "endpoint"): toml(failing["endpoint"])})
        guarded(check_llm_fallback)
        flush()
        apply_variant(ctx, {**stub, ("asr", "endpoint"): toml(slow["endpoint"]),
                            ("asr", "timeout_ms"): "800"})
        guarded(check_error_state, "D01 asr_timeout", "all ASR engines failed")
        flush()
        apply_variant(ctx, {**stub, ("asr", "endpoint"): toml(
            f"http://127.0.0.1:{dead_port()}/v1/audio/transcriptions")})
        guarded(check_error_state, "C14 dead_asr", "all ASR engines failed")
        apply_variant(ctx, {("voice", "capture_command"): toml("cat /dev/null")})
        guarded(check_error_state, "C15 empty_capture", "captured no audio")
        apply_variant(ctx, {("voice", "capture_command"): toml("/nonexistent/recorder")})
        guarded(check_error_state, "C16 capture_spawn", "capture spawn")
    finally:
        asr["close"]()
        llm["close"]()
        failing["close"]()
        slow["close"]()


def restore_on_signal():
    """Turns termination signals into SystemExit so the `finally` in main()
    still restores the config (a killed run must not leave a capture stub
    path in the live config)."""
    def stop(signum, _frame):
        raise SystemExit(128 + signum)
    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(sig, stop)


def main():
    restore_on_signal()
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--display", default=":0.0")
    ap.add_argument("--config", default=os.path.expanduser("~/.config/fcitx5/ior/config.toml"))
    ap.add_argument("--wav", default="/tmp/ior-e2e/say1.wav",
                    help="16 kHz mono fixture, trickled as the capture")
    ap.add_argument("--transcript", default="今天天气很好，我们一起去公园散步吧。",
                    help="what the real ASR makes of --wav (D02 expectation)")
    ap.add_argument("--restart-cmd", default="systemctl --user restart fcitx5")
    ap.add_argument("--skip-stubs", action="store_true",
                    help="only the real-service checks")
    ap.add_argument("--only-stubs", action="store_true",
                    help="skip the real-service checks")
    ap.add_argument("--with-terminator", action="store_true",
                    help="also prove both input paths in a throwaway terminator-rust "
                         "instance over XIM (stub group only; T0-T2)")
    ap.add_argument("--terminator", default=None,
                    help="terminator-rust binary (default: PATH, ~/.local/bin, /opt)")
    ap.add_argument("--terminator-ctl", default=None,
                    help="matching terminator-ctl (same lookup as --terminator)")
    args = ap.parse_args()

    env = desktop_env(args.display)
    term = terminator_opts(default_binary(args.terminator or "terminator-rust"),
                           default_binary(args.terminator_ctl or "terminator-ctl"))
    if args.with_terminator:
        if not os.path.exists(term["bin"]) or not os.path.exists(term["ctl"]):
            sys.exit(f"terminator-rust / terminator-ctl not found: {term['bin']!r}, "
                     f"{term['ctl']!r} (pass --terminator/--terminator-ctl)")
        if args.skip_stubs:
            print("note: --with-terminator needs the stub group; T0-T2 are skipped",
                  flush=True)
    tmp = tempfile.mkdtemp(prefix="ior-voice-gui-")
    trickle = os.path.join(tmp, "trickle.py")
    write_trickle(trickle, os.path.abspath(args.wav), 30.0)
    capture = toml(f"python3 {trickle} {os.path.abspath(args.wav)} 30")
    with open(args.config, encoding="utf-8") as handle:
        original = handle.read()
    # Any tempdir (TMPDIR may not be /tmp), so match the path component.
    if "/ior-voice-gui-" in original:
        # An aborted run left its capture stub in the live config; restoring
        # that "original" at the end would keep voice input broken.
        shutil.rmtree(tmp, ignore_errors=True)
        sys.exit(f"{args.config}: capture_command still points at a stub of an "
                 "aborted run; reset it to \"auto\" (or pass --config) first")
    ctx = {"env": env, "config": args.config, "original": original,
           "restart_cmd": args.restart_cmd, "skip_stubs": args.skip_stubs,
           "only_stubs": args.only_stubs, "configure": None, "restart": None,
           "transcript": args.transcript, "with_terminator": args.with_terminator,
           "terminator": term,
           "base_overrides": {("voice", "capture_command"): capture,
                              ("voice", "live"): "true",
                              ("voice", "live_interval_ms"): "1000",
                              ("voice", "polish_hotkey"): toml(POLISH_KEY),
                              ("llm", "disable_thinking"): "true"}}
    # Keys are only inserted into existing sections ([voice], [asr], [llm]);
    # an old-layout live config ([llm.asr]) is rejected before any write.
    missing = missing_sections(original, [*ctx["base_overrides"], ("asr", "endpoint")])
    if missing:
        shutil.rmtree(tmp, ignore_errors=True)
        sys.exit(f"{args.config}: section(s) {missing} not found - the live config "
                 "still uses the old layout (ASR lives in the top-level [asr], "
                 "polish in [llm]); migrate it or pass --config")
    ctx["configure"] = lambda overrides: write_config(ctx, overrides)
    ctx["restart"] = lambda: restart_fcitx5(env, args.restart_cmd)
    failed = 0

    def report(name, ok, detail=""):
        nonlocal failed
        print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  [{detail}]" if detail else ""),
              flush=True)
        failed += 0 if ok else 1

    sweep(env, term)
    try:
        run_checks(ctx, report)
    finally:
        # First: a failing sweep/restart below must not skip the write-back.
        with open(args.config, "w", encoding="utf-8") as handle:
            handle.write(original)
        sweep(env, term)
        restart_fcitx5(env, args.restart_cmd)
        shutil.rmtree(tmp, ignore_errors=True)
        print(f"config restored: {args.config}")
    print(f"{failed} failed check(s)")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
