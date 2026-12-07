"""Desktop plumbing for the voice GUI driver (xdotool + zenity + journal).

Every helper is a plain function over an `env` dict (DISPLAY /
XAUTHORITY) so the driver stays a sequence of checks with no shared
mutable state. The text client is a zenity (GTK4) entry dialog: its
final text is read from stdout when the dialog is confirmed, mid-session
text via the clipboard. Key events go through the real X server with
xdotool, so fcitx5 sees exactly what a keyboard would produce (including
the X11 auto-repeat release/press pairs of a held key).
"""
import os
import re
import socket
import subprocess
import time

PANEL_NAME = "Fcitx5 Input Window"


def run(cmd, env=None, check=True, timeout=20, shell=False):
    """Runs a command, returns stdout (stderr merged when `check`)."""
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True,
                          timeout=timeout, shell=shell)
    if check and proc.returncode != 0:
        raise RuntimeError(f"{cmd[0]} exit {proc.returncode}: {proc.stderr.strip()}")
    return proc.stdout


def try_run(cmd, env=None, timeout=20):
    """Returns stdout, "" when the command fails."""
    try:
        return run(cmd, env=env, check=False, timeout=timeout)
    except (RuntimeError, subprocess.TimeoutExpired, OSError):
        return ""


def xdotool(env, *args, check=True):
    fn = run if check else try_run
    return fn(["xdotool", *args], env=env, timeout=15)


def desktop_env(display):
    env = dict(os.environ)
    env["DISPLAY"] = display
    if not env.get("XAUTHORITY") and os.path.exists(os.path.expanduser("~/.Xauthority")):
        env["XAUTHORITY"] = os.path.expanduser("~/.Xauthority")
    return env


def im_name(env):
    """Current input method name as fcitx5 reports it ('' = no client)."""
    return try_run(["fcitx5-remote", "-n"], env=env).strip()


def panel_mapped(env):
    """True while the classic-ui input window (candidate panel) is shown."""
    return bool(xdotool(env, "search", "--onlyvisible", "--name", PANEL_NAME,
                        check=False).strip())


def journal_cursor():
    out = try_run(["journalctl", "--user", "-u", "fcitx5", "-n", "0",
                   "--show-cursor", "-o", "cat"])
    found = re.search(r"-- cursor: (\S+)", out)
    return found.group(1) if found else None


def journal_raw_after(cursor):
    """Every journal line of the fcitx5 unit written after the cursor."""
    cmd = ["journalctl", "--user", "-u", "fcitx5", "--no-pager", "-o", "cat"]
    cmd += ["--after-cursor", cursor] if cursor else ["--since", "-10s"]
    return [line.strip() for line in try_run(cmd).splitlines()]


def journal_after(cursor):
    """`ior:` journal lines written after the cursor."""
    return [line for line in journal_raw_after(cursor) if line.startswith("ior:")]


def open_client(env, title, text="ior e2e"):
    """A focused zenity entry; returns {'pid', 'win', 'proc'}."""
    proc = subprocess.Popen(
        ["zenity", "--entry", f"--title={title}", f"--text={text}",
         "--width=520"],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    win = ""
    for _ in range(40):
        win = xdotool(env, "search", "--name", re.escape(title), check=False).split()
        win = win[-1] if win else ""
        if win:
            break
        time.sleep(0.15)
    if not win:
        proc.kill()
        raise RuntimeError(f"zenity window {title!r} never appeared")
    xdotool(env, "windowactivate", "--sync", win)
    time.sleep(0.4)
    return {"pid": proc.pid, "win": win, "proc": proc}


def focus(env, client):
    xdotool(env, "windowactivate", "--sync", client["win"])
    time.sleep(0.2)


def read_text(env, client):
    """Entry text via select-all + copy (clipboard read with xclip)."""
    focus(env, client)
    xdotool(env, "key", "ctrl+a", "ctrl+c")
    time.sleep(0.25)
    return try_run(["xclip", "-o", "-selection", "clipboard"], env=env).rstrip("\n")


def type_text(env, client, text):
    focus(env, client)
    xdotool(env, "type", "--delay", "40", text)


def hold(env, seconds, key="ctrl+grave"):
    """Press, wait, release (xdotool releases the modifier first, like a
    hand rolling off Ctrl before the key: the X11 repeats in between carry
    no modifier and must still be swallowed)."""
    xdotool(env, "keydown", key)
    time.sleep(seconds)
    xdotool(env, "keyup", key)


def press(env, client, key):
    """A real key press/release to the focused client."""
    xdotool(env, "key", key)


def confirm(env, client):
    """Confirms the dialog; returns the entry text zenity printed."""
    focus(env, client)
    xdotool(env, "key", "Return")
    try:
        out, _ = client["proc"].communicate(timeout=8)
    except subprocess.TimeoutExpired:
        client["proc"].kill()
        out = ""
    return out.rstrip("\n")


def kill_client(client):
    if client and client["proc"].poll() is None:
        client["proc"].kill()
        try:
            client["proc"].wait(timeout=3)
        except subprocess.TimeoutExpired:
            pass


def activate(env, win):
    xdotool(env, "windowactivate", "--sync", win)


def dead_port():
    """A localhost port nothing listens on."""
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def apply_overrides(text, overrides):
    """Replaces `key = value` lines per section; keys missing from their
    section are inserted right after its header. Values are pre-rendered
    strings; an unknown section is an error (typo guard)."""
    present = set()
    section = ""
    for line in text.splitlines():
        head = re.match(r"\s*\[(.+?)\]", line)
        if head:
            section = head.group(1).strip()
            continue
        key = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*=", line)
        if key:
            present.add((section, key.group(1)))
    pending = dict(overrides)
    out = []
    section = ""
    for line in text.splitlines():
        head = re.match(r"\s*\[(.+?)\]", line)
        if head:
            section = head.group(1).strip()
            out.append(line)
            for (sec, key), value in list(pending.items()):
                if sec == section and (sec, key) not in present:
                    out.append(f"{key} = {value}")
                    del pending[(sec, key)]
            continue
        key = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*=", line)
        if key and (section, key.group(1)) in pending:
            out.append(f"{key.group(1)} = {pending.pop((section, key.group(1)))}")
        else:
            out.append(line)
    if pending:
        raise ValueError(f"config sections not found: {sorted(pending)}")
    return "\n".join(out) + "\n"


def write_trickle(path, wav, seconds=30.0):
    """Capture stub streaming `wav` at ~real time (100 ms chunks), then
    silence up to `seconds`; the recorder watchdog kills it on release."""
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(
            "import sys, time\n"
            "data = open(sys.argv[1], 'rb').read()\n"
            "out = sys.stdout.buffer\n"
            "out.write(data[:44]); out.flush()\n"
            "body = data[44:]\n"
            "limit = int(float(sys.argv[2]) * 32000)\n"
            "chunks = [body[i:i + 3200] for i in range(0, len(body), 3200)]\n"
            "chunks += [b'\\0' * 3200] * max(0, (limit - len(body)) // 3200)\n"
            "for chunk in chunks[: limit // 3200]:\n"
            "    out.write(chunk); out.flush(); time.sleep(0.1)\n"
        )
    os.chmod(path, 0o755)


def restart_fcitx5(env, cmd):
    """Restarts the daemon and waits until fcitx5-remote answers."""
    run(cmd, shell=True, check=False, timeout=30)
    for _ in range(50):
        if try_run(["fcitx5-remote"], env=env).strip():
            break
        time.sleep(0.2)
    time.sleep(0.8)
