"""Layer C checks for a real XIM client: a throwaway terminator-rust instance.

zenity reaches fcitx5 through the GTK immodule; terminator-rust (the
user's daily terminal) is an egui-winit app and goes through plain XIM,
whose input context dies whenever fcitx5 restarts after the client
started and whose winit reconnect sometimes never fires (recovery:
rewrite the root XIM_SERVERS property, see docs/VOICE-E2E-V3.md). These
checks launch a private instance -- its own control socket
(`TERMINATOR_SOCK`), a private HOME (state.json / registry stay out of
the user's `~/.terminator-rust`) and a sink "shell" that executes
nothing -- wait for its `frontend:xim` IC to register, then prove both
input paths through the terminal buffer (`terminator-ctl capture`):

  T0 term_xim_ic   a new `frontend:xim` IC registers, takes focus and
                   `fcitx5-remote -s ior` lands on it
  T1 term_pinyin   typed `nihao` + Space commits CJK, no raw `nihao`
  T2 term_voice    ctrl+grave hold commits the stub LLM answer

They run inside the stub variant of voice_gui_driver (stub ASR + LLM +
the trickle capture, the config C03/C12 use), so they add no fcitx5
restart: the instance is started after that variant's restart and closed
before the next one.
"""
import json
import os
import re
import shutil
import signal
import subprocess
import tempfile
import time

from voice_gui_checks import STUB_ANSWER, has, hold_release, journal_cursor, wait_for
from voice_gui_client import im_name, panel_mapped, try_run, xdotool

WINDOW_CLASS = "terminator-rust"
TAB_TITLE = "ior-e2e-term"  # OSC 2 from the sink, identifies our pane in `list`
DEBUGINFO = ["gdbus", "call", "--session", "-d", "org.fcitx.Fcitx5", "-o", "/controller",
             "-m", "org.fcitx.Fcitx.Controller1.DebugInfo"]
SINK = ("#!/bin/sh\n"
        "# ior e2e pane: execute nothing; echo what the IM commits and block.\n"
        f"printf '\\033]2;{TAB_TITLE}\\007'\n"
        "exec cat\n")
PANE_VARS = ("TERMINATOR_RESTORE", "TERMINATOR_SESSION", "TERMINATOR_PANE",
             "TERMINATOR_PANE_ID", "TERMINATOR_CTL")


def default_binary(name):
    """PATH lookup, then the user's symlink, then the release dir (a
    systemd-run unit has a minimal PATH without ~/.local/bin)."""
    for path in (shutil.which(name), os.path.expanduser(f"~/.local/bin/{name}"),
                 f"/opt/terminator-rust/current/bin/{name}"):
        if path and os.path.exists(path):
            return path
    return name


def terminator_opts(binary, ctl):
    """Fixed paths under <tmp>/ior-e2e-term so an aborted run's instance
    can be found and swept by its socket alone (a pure lookup: nothing is
    created unless T0-T2 run, see prepare_instance)."""
    root = os.path.join(tempfile.gettempdir(), "ior-e2e-term")
    return {"bin": binary, "ctl": ctl, "home": os.path.join(root, "home"),
            "sink": os.path.join(root, "sink.sh"),
            "sock": os.path.join(root, "term.sock"),
            "log": os.path.join(root, "app.log")}


def prepare_instance(opts):
    """A fresh private HOME every run (no state / sessions carried over from
    an earlier e2e instance) and the sink rewritten from SINK (so a changed
    sink also reaches a machine whose /tmp survived)."""
    shutil.rmtree(opts["home"], ignore_errors=True)
    os.makedirs(opts["home"])
    with open(opts["sink"], "w", encoding="utf-8") as handle:
        handle.write(SINK)
    os.chmod(opts["sink"], 0o755)


def sweep_terminator(sock):
    """SIGTERMs e2e instances left by an aborted run, matched by their
    `TERMINATOR_SOCK` in /proc/<pid>/environ (their window carries the
    stock title, so xdotool cannot tell them from the user's instance)."""
    needle = ("TERMINATOR_SOCK=" + sock).encode()
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/environ", "rb") as handle:
                if needle in handle.read().split(b"\0"):
                    os.kill(int(entry), signal.SIGTERM)
        except OSError:
            continue


def instance_env(env, opts):
    out = dict(env)
    for key in PANE_VARS:  # never inherit a pane's identity / a restore request
        out.pop(key, None)
    out.update(HOME=opts["home"], SHELL=opts["sink"], TERMINATOR_SOCK=opts["sock"],
               XMODIFIERS="@im=fcitx", TERMINATOR_PRESENT_MODE="Immediate")
    return out


def ctl_json(opts, *cmd):
    out = try_run([opts["ctl"], "--socket", opts["sock"], *cmd, "--json"], timeout=5)
    try:
        return json.loads(out)
    except ValueError:
        return None


def capture_text(opts, pane):
    """Whole visible screen of `pane` ("" when the ctl call fails).
    `--lines` is a tail window (rows are joined top-down), so ask for
    more rows than any window has rather than a prefix."""
    out = ctl_json(opts, "capture", str(pane), "--lines", "400")
    return out["text"] if isinstance(out, dict) else ""


def xim_lines(env):
    """DebugInfo lines of the XIM input contexts (gdbus prints the reply
    with escaped newlines, hence the literal split)."""
    out = try_run(DEBUGINFO, env=env, timeout=10)
    return [part.strip() for part in out.split("\\n") if "frontend:xim" in part]


def ic_id(line):
    found = re.search(r"IC \[([0-9a-f]+)\]", line)
    return found.group(1) if found else ""


def new_xim_ic(env, baseline_ids):
    """IC line of our instance: a `terminator` IC whose id is not in the
    baseline. Only such a line ends the wait -- once our window takes the
    focus every other XIM IC's line changes too (`focus:1` -> `focus:0`),
    and picking one of those would test (and report) the wrong IC. (A
    terminator-rust window the user opens during the wait would match too;
    DebugInfo carries no pid to tell them apart.)"""
    return next((line for line in xim_lines(env)
                 if "terminator" in line.lower() and ic_id(line) not in baseline_ids), "")


def unexpected_xim(env, baseline_ids):
    """ICs registered since the baseline that are not ours (T0 failure report:
    tells "no IC at all" from "an IC whose program is not terminator")."""
    return [line for line in xim_lines(env)
            if ic_id(line) not in baseline_ids and "terminator" not in line.lower()]


def find_ic(env, ic):
    return next((line for line in xim_lines(env) if f"IC [{ic}]" in line), "")


def select_im(env, name="ior"):
    """`fcitx5-remote -s` acts on the focused IC; returns True once the
    focused IM reads back as `name` (an inactive IC would pass keys raw)."""
    try_run(["fcitx5-remote", "-s", name], env=env)
    if try_run(["fcitx5-remote"], env=env).strip() != "2":
        try_run(["fcitx5-remote", "-o"], env=env)
    return bool(wait_for(lambda: im_name(env) == name, 5.0))


def instance_window(env, pid, old_windows):
    found = xdotool(env, "search", "--onlyvisible", "--class", WINDOW_CLASS,
                    check=False).split()
    fresh = [win for win in found if win not in old_windows]
    by_pid = [win for win in fresh
              if try_run(["xdotool", "getwindowpid", win], env=env).strip() == str(pid)]
    return (by_pid or fresh or [""])[0]


def start_instance(env, opts, old_windows):
    """Launches the private instance; returns {'proc', 'win', 'pane', 'log'}
    once its control socket answers and its window is visible."""
    log = open(opts["log"], "w", encoding="utf-8")
    proc = subprocess.Popen([opts["bin"]], env=instance_env(env, opts), cwd=opts["home"],
                            stdout=log, stderr=subprocess.STDOUT)
    inst = {"proc": proc, "win": "", "pane": 0, "log": log}
    try:
        panes = wait_for(lambda: ctl_json(opts, "list") or [], 20.0)
        inst["pane"] = next((p["id"] for p in panes
                             if isinstance(p, dict) and p.get("osc_title") == TAB_TITLE),
                            panes[0]["id"] if panes else 0)
        inst["win"] = wait_for(lambda: instance_window(env, proc.pid, old_windows), 15.0)
        if not inst["win"] or not inst["pane"]:
            raise RuntimeError(f"no window/pane; log: {log_tail(opts['log'])}")
        return inst
    except Exception:
        close_instance(inst, opts)
        raise


def close_instance(inst, opts):
    proc = inst["proc"]
    if proc.poll() is None:
        proc.send_signal(signal.SIGTERM)
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)
    inst["log"].close()
    try:
        os.remove(opts["sock"])
    except OSError:
        pass


def log_tail(path, lines=3):
    try:
        with open(path, encoding="utf-8", errors="replace") as handle:
            return " | ".join(handle.read().splitlines()[-lines:])
    except OSError:
        return ""


def has_cjk(text):
    return bool(re.search(r"[\u4e00-\u9fff]", text))


def captured(opts, pane, marker=None):
    """Screen text once it holds `marker` (any CJK when None), else ''."""
    text = capture_text(opts, pane)
    ok = has_cjk(text) if marker is None else marker in text
    return text if ok else ""


def check_terminator(ctx, report):
    """T0-T2 in one throwaway terminator-rust instance (see module doc)."""
    env, opts = ctx["env"], ctx["terminator"]
    prepare_instance(opts)
    baseline = {ic_id(line) for line in xim_lines(env)}
    old_windows = set(xdotool(env, "search", "--class", WINDOW_CLASS, check=False).split())
    inst = start_instance(env, opts, old_windows)
    try:
        line = wait_for(lambda: new_xim_ic(env, baseline), 20.0)
        ic = ic_id(line)
        focused = switched = False
        if ic:
            xdotool(env, "windowactivate", "--sync", inst["win"])
            focused = bool(wait_for(lambda: "focus:1" in find_ic(env, ic), 5.0))
            switched = select_im(env)
            line = find_ic(env, ic)  # post-activation state for the report
        detail = line or "no new terminator frontend:xim IC"
        others = unexpected_xim(env, baseline) if not line else []
        if others:
            detail += "; other new XIM ICs: " + " | ".join(others)
        report("T0 term_xim_ic", focused and switched, f"ic={detail} im={im_name(env)!r}")
        if not (focused and switched):
            return

        xdotool(env, "type", "--delay", "60", "nihao")
        panel = bool(wait_for(lambda: panel_mapped(env), 3.0))
        xdotool(env, "key", "space")
        typed = wait_for(lambda: captured(opts, inst["pane"]), 4.0)
        report("T1 term_pinyin", bool(typed) and "nihao" not in typed.lower() and panel,
               f"panel={panel} screen={typed.strip()!r}")

        session = {"env": env, "cursor": journal_cursor()}
        chats = len(ctx["llm"]["requests"])
        hold_release(session, 1.5)
        spoken = wait_for(lambda: captured(opts, inst["pane"], STUB_ANSWER), 5.0)
        # The answer lands on the same row, right after the pinyin commit.
        report("T2 term_voice", bool(spoken) and spoken.startswith(typed.strip())
               and "`" not in spoken and len(ctx["llm"]["requests"]) > chats
               and has(session, "hotkey press (state 0 -> 1)")
               and has(session, "poll (state 2 -> 0)"),
               f"screen={spoken.strip()!r} chats={len(ctx['llm']['requests']) - chats}")
    finally:
        close_instance(inst, opts)
