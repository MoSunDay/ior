#!/usr/bin/env python3
"""Host-direct C ABI driver for the ior voice pipeline (VOICE-VERIFY.md 4).

Loads the cdylib (`target/release/libior_engine.so`) via ctypes and drives
the 12 exported voice symbols exactly like the C++ thin shell does, against
a hermetic XDG_CONFIG_HOME. No fcitx5, no GUI, no real microphone: the
capture command cats a stub wav while the ASR endpoint is real (or
deliberately broken for the error-channel check).

Usage:
  voice_cabi_driver.py [--engine PATH] [--endpoint URL] [--wav PATH]
                       [--keep]   # keep the temp config tree for triage

Exit code 0 iff every check passes; failures print FAIL lines.
"""
import argparse
import ctypes
import os
import sys
import tempfile
import time

VOICE_SYMBOLS = (
    "ior_engine_voice_hotkey_keysym",
    "ior_engine_voice_hotkey_mods",
    "ior_engine_voice_hotkey_mode",
    "ior_engine_voice_hotkey_name",
    "ior_engine_voice_state",
    "ior_engine_voice_toggle",
    "ior_engine_voice_stop",
    "ior_engine_voice_cancel",
    "ior_engine_voice_poll",
    "ior_engine_voice_take_text",
    "ior_engine_voice_partial_text",
    "ior_engine_voice_last_error",
)
STATE_IDLE, STATE_RECORDING, STATE_TRANSCRIBING, STATE_ERROR = 0, 1, 2, 3


def ensure_wav(path):
    """Synthesizes a 16k mono s16 stub wav (espeak + linear resample)."""
    import struct
    import subprocess
    import wave

    if os.path.exists(path) and os.path.getsize(path) > 44:
        return None
    raw = path + ".22k.wav"
    subprocess.run(
        ["espeak", "-v", "zh", "-s", "150", "-w", raw,
         "jin tian tian qi hen hao, wo men yi qi qu gong yuan san bu ba"],
        check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    if not os.path.exists(raw):
        return "espeak unavailable and no stub wav at " + path
    src = wave.open(raw, "rb")
    rate, frames = src.getframerate(), src.readframes(src.getnframes())
    src.close()
    os.unlink(raw)
    samples = struct.unpack("<%dh" % (len(frames) // 2), frames)
    ratio = rate / 16000.0
    out = [0] * int(len(samples) / ratio)
    for i in range(len(out)):
        pos = i * ratio
        lo, hi = int(pos), min(int(pos) + 1, len(samples) - 1)
        out[i] = int(samples[lo] * (1 - (pos - lo)) + samples[hi] * (pos - lo))
    w = wave.open(path, "wb")
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(16000)
    w.writeframes(struct.pack("<%dh" % len(out), *out))
    w.close()
    return None


def c_str(ptr):
    """Copies a borrowed C string (valid until the next ior_* call)."""
    return ctypes.cast(ptr, ctypes.c_char_p).value.decode("utf-8", "replace")


def wire_prototypes(lib):
    """Restypes/argtypes for every symbol the shell can call."""
    u32 = ctypes.c_uint32
    p = ctypes.c_void_p
    table = {
        "ior_engine_new": (ctypes.POINTER(p), []),
        "ior_engine_free": (None, [p]),
        "ior_engine_abi_version": (u32, []),
    }
    for name in VOICE_SYMBOLS:
        if name.endswith(("_keysym", "_mods", "_mode", "_state")):
            table[name] = (u32, [p])
        elif name.endswith(("_name", "_take_text", "_partial_text", "_last_error")):
            table[name] = (p, [p])
        else:  # toggle/stop/cancel/poll mutate the engine
            table[name] = (u32, [p])
    for name, (res, args) in table.items():
        fn = getattr(lib, name)
        fn.restype, fn.argtypes = res, args
    return lib


def config_tree(root, endpoint, model, timeout_ms, wav):
    """Writes <root>/fcitx5/ior/config.toml; returns the XDG root dir."""
    d = os.path.join(root, "fcitx5", "ior")
    os.makedirs(d, exist_ok=True)
    path = os.path.join(d, "config.toml")
    with open(path, "w", encoding="utf-8") as f:
        f.write(
            "[voice]\n"
            'enabled = true\n'
            'hotkey = "ctrl+grave"\n'
            'hotkey_mode = "toggle"\n'
            'release_action = "transcribe"\n'
            "context_chars = 0\n"
            f'capture_command = "cat {wav}"\n'
            "max_duration_ms = 60000\n"
            "live = false\n"
            "[llm.asr]\n"
            f'endpoint = "{endpoint}"\n'
            f'model = "{model}"\n'
            f"timeout_ms = {timeout_ms}\n"
        )
    return root


def capture_stderr(fn):
    """Runs fn() with fd 2 redirected to a pipe; returns (result, text).

    Journal lines go through eprintln on fd 2 of this process; a plain
    dup2 dance (no worker threads log there) snapshots them.
    """
    sys.stderr.flush()
    r, w = os.pipe()
    saved = os.dup(2)
    try:
        os.dup2(w, 2)
        result = fn()
    finally:
        os.dup2(saved, 2)
        os.close(w)
        os.close(saved)
    return result, _drain(r)


def _drain(fd):
    chunks = []
    while True:
        chunk = os.read(fd, 65536)
        if not chunk:
            break
        chunks.append(chunk)
    os.close(fd)
    return b"".join(chunks).decode("utf-8", "replace")


def spin_state(lib, engine, want, deadline_s):
    """Drives poll() (event pump) until voice_state() reaches `want`."""
    deadline = time.monotonic() + deadline_s
    state = STATE_IDLE
    while time.monotonic() < deadline:
        lib.ior_engine_voice_poll(engine)
        state = lib.ior_engine_voice_state(engine)
        if state == want:
            return state
        if state == STATE_ERROR and want != STATE_ERROR:
            return state  # unexpected error surfaces immediately
        time.sleep(0.02)
    return state


def run_checks(lib, endpoint, wav, tmp):
    """Returns the number of failed checks."""
    failed = 0

    def report(name, ok, detail=""):
        nonlocal failed
        print(f"{'PASS' if ok else 'FAIL'}  {name}" + (f"  [{detail}]" if detail else ""))
        failed += 0 if ok else 1

    # 1. null-engine safety across all 12 voice symbols.
    for name in VOICE_SYMBOLS:
        getattr(lib, name)(None)
    report("null_engine_all_12_symbols", True)

    # 2. hotkey metadata straight from the loaded config.
    os.environ["XDG_CONFIG_HOME"] = config_tree(tmp, endpoint, "auto", 15000, wav)
    engine, journal = capture_stderr(lambda: lib.ior_engine_new())
    report("engine_created", bool(engine), journal.strip().splitlines()[-1] if journal.strip() else "no journal")
    keysym = lib.ior_engine_voice_hotkey_keysym(engine)
    mods = lib.ior_engine_voice_hotkey_mods(engine)
    mode = lib.ior_engine_voice_hotkey_mode(engine)
    name = c_str(lib.ior_engine_voice_hotkey_name(engine))
    report("hotkey_metadata", (keysym, mods, mode) == (0x60, 4, 0) and name in ("ctrl+grave", "ctrl+`"),
           f"keysym=0x{keysym:x} mods={mods} mode={mode} name={name!r}")

    # 3. model=auto resolved against the live /v1/models listing.
    line = next((l for l in journal.splitlines() if "asr model auto" in l), "")
    report("model_auto_journal", " -> " in line and "/v1/models" in line, line.strip())

    # 4. happy path: toggle -> recording -> stop -> transcribe -> idle.
    s0 = lib.ior_engine_voice_state(engine)
    lib.ior_engine_voice_toggle(engine)
    s1 = lib.ior_engine_voice_state(engine)
    time.sleep(0.4)  # let the stub capture stream before stop drains it
    lib.ior_engine_voice_stop(engine)
    s2 = lib.ior_engine_voice_state(engine)
    end = spin_state(lib, engine, STATE_IDLE, 20)
    ready = lib.ior_engine_voice_poll(engine)
    text = c_str(lib.ior_engine_voice_take_text(engine))
    report("lifecycle", (s0, s1, s2, end) == (0, 1, 2, 0),
           f"states {s0}->{s1}->{s2}->...->{end}, text={text!r}")
    report("poll_event_text_ready", ready == 1, f"poll={ready}")
    report("transcript_non_empty", len(text.strip()) > 0, f"{len(text)} chars")

    # 5. error channel: unreachable endpoint -> state 3 + last_error.
    os.environ["XDG_CONFIG_HOME"] = config_tree(tmp + "-bad", "http://127.0.0.9:1/x", "auto", 1500, wav)
    bad = lib.ior_engine_new()
    lib.ior_engine_voice_toggle(bad)
    time.sleep(0.4)
    lib.ior_engine_voice_stop(bad)
    err_state = spin_state(lib, bad, STATE_ERROR, 12)
    err_text = c_str(lib.ior_engine_voice_last_error(bad))
    report("error_state_3", err_state == STATE_ERROR, f"state={err_state}")
    report("last_error_non_empty", len(err_text.strip()) > 0, err_text.strip()[:120])

    # 6. a press while errored dismisses + restarts (toggle semantics).
    lib.ior_engine_voice_toggle(bad)
    after = lib.ior_engine_voice_state(bad)
    gone = c_str(lib.ior_engine_voice_last_error(bad))
    lib.ior_engine_voice_cancel(bad)
    report("error_dismiss_restart", after == STATE_RECORDING and gone == "",
           f"after-toggle={after} last_error={gone!r}")

    lib.ior_engine_free(bad)
    lib.ior_engine_free(engine)
    return failed


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    ap.add_argument("--engine", default=os.path.join(root, "target", "release", "libior_engine.so"))
    ap.add_argument("--endpoint", default="http://node02:8000/v1/audio/transcriptions")
    ap.add_argument("--wav", default="/tmp/ior-voice-test.wav")
    ap.add_argument("--keep", action="store_true")
    args = ap.parse_args()

    problem = ensure_wav(args.wav)
    if problem:
        print(f"FAIL  stub_wav  [{problem}]")
        return 1

    lib = wire_prototypes(ctypes.CDLL(args.engine))
    print(f"engine: {args.engine} (abi {lib.ior_engine_abi_version()})")
    tmp = tempfile.mkdtemp(prefix="ior-cabi-")
    failed = run_checks(lib, args.endpoint, args.wav, tmp)
    if not args.keep:
        import shutil

        shutil.rmtree(tmp, ignore_errors=True)
        shutil.rmtree(tmp + "-bad", ignore_errors=True)
    print(f"{failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
