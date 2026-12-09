"""Media and HTTP helpers for the host-direct C ABI driver.

Pure functions over paths/bytes: the espeak corpus stub (22050 Hz ->
16 kHz linear resample, no sox/ffmpeg), a one-shot multipart ASR request
(the full-audio oracle), punctuation-insensitive text comparison and the
real-time replay recorder script. No engine state lives here.
"""
import json
import os
import re
import shlex
import struct
import subprocess
import urllib.request
import wave


def resample_wav(src_path, dst_path, rate_hz=16000):
    """Rewrites `src_path` (16-bit mono wav, any rate) as `rate_hz` mono at
    `dst_path` (linear interpolation); returns `dst_path`."""
    src = wave.open(src_path, "rb")
    rate, frames = src.getframerate(), src.readframes(src.getnframes())
    channels, width = src.getnchannels(), src.getsampwidth()
    src.close()
    if channels != 1 or width != 2:
        raise ValueError(f"{src_path}: expected s16 mono, got {channels}ch/{width * 8}bit")
    samples = struct.unpack("<%dh" % (len(frames) // 2), frames)
    ratio = rate / float(rate_hz)
    out = [0] * int(len(samples) / ratio)
    for i in range(len(out)):
        pos = i * ratio
        lo, hi = int(pos), min(int(pos) + 1, len(samples) - 1)
        out[i] = int(samples[lo] * (1 - (pos - lo)) + samples[hi] * (pos - lo))
    dst = wave.open(dst_path, "wb")
    dst.setnchannels(1)
    dst.setsampwidth(2)
    dst.setframerate(rate_hz)
    dst.writeframes(struct.pack("<%dh" % len(out), *out))
    dst.close()
    return dst_path


def ensure_wav(path):
    """Synthesizes a 16k mono s16 stub wav (espeak + linear resample)."""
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
    resample_wav(raw, path)
    os.unlink(raw)
    return None


def direct_transcribe(endpoint, wav_path):
    """One multipart ASR request from Python (the full-audio oracle)."""
    boundary = "----iorCabiDriverBoundary"
    with open(wav_path, "rb") as f:
        audio = f.read()
    parts = []
    for name, value in (("language", "zh"), ("response_format", "text")):
        parts.append(
            f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"'
            f"\r\n\r\n{value}\r\n".encode()
        )
    parts.append(
        f'--{boundary}\r\nContent-Disposition: form-data; name="file"; '
        f'filename="audio.wav"\r\nContent-Type: audio/wav\r\n\r\n'.encode()
        + audio
        + b"\r\n"
    )
    parts.append(f"--{boundary}--\r\n".encode())
    request = urllib.request.Request(
        endpoint,
        data=b"".join(parts),
        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(request, timeout=120) as response:
        raw = response.read().decode("utf-8", "replace")
    try:
        return json.loads(raw)["text"]
    except (ValueError, KeyError, TypeError):
        return raw.strip()


def normalize_text(text):
    """Punctuation/whitespace-insensitive comparison for ASR equality."""
    return re.sub(r"[\s，。！？、,.!?;；:：\"'“”‘’（）()《》<>]", "", text)


def write_replay_script(path, wav, block_bytes=32000, sleep_s=0.9):
    """A real-time-ish recorder: 1s audio per ~0.9s, then idle until killed."""
    script = (
        "#!/bin/sh\n"
        f"wav={shlex.quote(wav)}\n"
        "size=$(wc -c < \"$wav\")\n"
        f"block={block_bytes}\n"
        "i=0\n"
        "while [ \"$i\" -lt \"$size\" ]; do\n"
        "  dd if=\"$wav\" bs=$block skip=$((i / block)) count=1 2>/dev/null\n"
        "  i=$((i + block))\n"
        f"  sleep {sleep_s}\n"
        "done\n"
        "sleep 30\n"
    )
    with open(path, "w", encoding="utf-8") as f:
        f.write(script)
    os.chmod(path, 0o755)
