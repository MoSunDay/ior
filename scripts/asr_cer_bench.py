#!/usr/bin/env python3
"""Character-error-rate benchmark for an OpenAI-compatible ASR endpoint.

Reads a JSON manifest (list of ``{"utt", "wav", "text"}``), posts every wav to
``/v1/audio/transcriptions`` and reports per-utterance and corpus CER.

Only the Python standard library is required; ``zhconv`` is used for
traditional-to-simplified normalization when installed and can be disabled
with ``--no-t2s``.

Usage:
    asr_cer_bench.py ENDPOINT MODEL MANIFEST [--temperature T] [--out JSON]
    asr_cer_bench.py http://node04:18000/v1/audio/transcriptions \\
        Qwen/Qwen3-ASR-1.7B /tmp/aishell-200/manifest.json --out /tmp/qwen.json
"""
import argparse
import ipaddress
import json
import re
import sys
import time
import urllib.parse
import urllib.request
import uuid
from pathlib import Path

try:
    from zhconv import convert as _zh_convert
except ImportError:  # optional: traditional->simplified normalization
    _zh_convert = None

_PUNCT = re.compile(r"[^0-9A-Za-z\u4e00-\u9fff]+")
_NUMERAL = re.compile(r"[0-9零〇一二三四五六七八九十百千万亿两点]+")


def normalize(text, use_t2s=True):
    """Punctuation-insensitive, optionally t2s-normalized text."""
    if use_t2s and _zh_convert is not None:
        text = _zh_convert(text, "zh-cn")
    return _PUNCT.sub("", text).lower()


def strip_numerals(text):
    """Removes Arabic and Chinese numerals (no-numeral CER comparison)."""
    return _NUMERAL.sub("", text)


def levenshtein(a, b):
    """Character-level edit distance (pure function, O(len(a)*len(b)))."""
    if a == b:
        return 0
    if not a:
        return len(b)
    if not b:
        return len(a)
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1,
                           prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def is_lan_url(endpoint):
    """Returns True for localhost, private IPs, `.local`, or bare LAN hostnames."""
    host = (urllib.parse.urlparse(endpoint).hostname or "").strip().lower()
    if not host:
        return False
    if host in ("localhost", "127.0.0.1", "::1") or host.endswith(".local") or "." not in host:
        return True
    try:
        ip = ipaddress.ip_address(host)
        return ip.is_private or ip.is_loopback or ip.is_link_local
    except ValueError:
        return False


def parse_hotwords(spec):
    """Parses comma/space-separated hotwords or `@file` (one term/TSV per line)."""
    if not spec:
        return []
    raw = Path(spec[1:]).read_text(encoding="utf-8") if spec.startswith("@") else spec
    terms = []
    for line in raw.splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        if "\t" in s:
            terms.append(s.split("\t", 1)[0].strip())
        else:
            terms.extend(p.strip() for p in re.split(r"[,，\s]+", s) if p.strip())
    deduped = []
    seen = set()
    for t in terms:
        k = t.lower()
        if t and k not in seen:
            seen.add(k)
            deduped.append(t)
    return deduped


def transcribe(endpoint, model, wav_path, language="zh", temperature=None,
               hotwords_mode="none", hotwords=(), timeout=300, noproxy=False):
    """One multipart POST; returns (elapsed_seconds, transcript)."""
    boundary = "----iorCER" + uuid.uuid4().hex
    fields = [("model", model), ("language", language),
              ("response_format", "text")]
    if temperature is not None:
        fields.append(("temperature", str(temperature)))
    hw_str = " ".join(hotwords).strip()
    if hw_str and hotwords_mode == "hotwords":
        fields.append(("hotwords", hw_str))
    elif hw_str and hotwords_mode == "prompt":
        fields.append(("prompt", hw_str))
    parts = []
    for name, value in fields:
        parts.append(
            f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"'
            f"\r\n\r\n{value}\r\n".encode())
    parts.append(
        f'--{boundary}\r\nContent-Disposition: form-data; name="file"; '
        f'filename="audio.wav"\r\nContent-Type: audio/wav\r\n\r\n'.encode()
        + open(wav_path, "rb").read() + b"\r\n")
    parts.append(f"--{boundary}--\r\n".encode())
    request = urllib.request.Request(
        endpoint, data=b"".join(parts),
        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
    opener = (urllib.request.build_opener(urllib.request.ProxyHandler({}))
              if (noproxy or is_lan_url(endpoint))
              else urllib.request.build_opener())
    start = time.monotonic()
    with opener.open(request, timeout=timeout) as response:
        body = response.read().decode("utf-8", "replace").strip()
    secs = time.monotonic() - start
    if body.startswith("{"):
        try:
            body = json.loads(body)["text"]
        except (ValueError, KeyError):
            pass
    return secs, body.strip()


def detect_hotword_echo(ref_norm, hyp_norm, hotwords, use_t2s=True):
    """Returns unexpected hotwords that appeared in `hyp` but not in `ref`."""
    echoed = []
    for hw in hotwords:
        hw_n = normalize(hw, use_t2s)
        if len(hw_n) >= 2 and hw_n in hyp_norm and hw_n not in ref_norm:
            echoed.append(hw)
    return echoed


def benchmark(endpoint, model, items, temperature=None, use_t2s=True,
              hotwords_mode="none", hotwords=(), noproxy=False):
    """Yields one result dict per item; pure apart from the HTTP call."""
    for item in items:
        try:
            secs, hyp = transcribe(endpoint, model, item["wav"],
                                   temperature=temperature,
                                   hotwords_mode=hotwords_mode,
                                   hotwords=hotwords, noproxy=noproxy)
        except Exception as exc:  # noqa: BLE001 - report and continue
            yield {**item, "error": str(exc)}
            continue
        ref = normalize(item["text"], use_t2s)
        hyp_n = normalize(hyp, use_t2s)
        dist = levenshtein(ref, hyp_n)
        terms = item.get("terms") or []
        term_hits = sum(1 for t in terms if normalize(t, use_t2s) in hyp_n)
        echoed = detect_hotword_echo(ref, hyp_n, hotwords, use_t2s)
        yield {**item, "secs": round(secs, 3), "hyp": hyp,
               "errors": dist, "ref_chars": len(ref),
               "cer": round(dist / max(len(ref), 1), 4),
               "no_numeral_errors": levenshtein(strip_numerals(ref),
                                                 strip_numerals(hyp_n)),
               "no_numeral_chars": len(strip_numerals(ref)),
               "term_hits": term_hits, "term_total": len(terms),
               "echoed_hotwords": echoed}


def summarize(results):
    """Aggregates per-utterance results into a corpus summary dict."""
    ok = [r for r in results if "hyp" in r]
    ref = sum(r["ref_chars"] for r in ok)
    err = sum(r["errors"] for r in ok)
    ref_nd = sum(r["no_numeral_chars"] for r in ok)
    err_nd = sum(r["no_numeral_errors"] for r in ok)
    term_hits = sum(r.get("term_hits", 0) for r in ok)
    term_total = sum(r.get("term_total", 0) for r in ok)
    echo_utts = sum(1 for r in ok if r.get("echoed_hotwords"))
    return {"model": results[0].get("model") if results else None,
            "n": len(results), "failed": len(results) - len(ok),
            "ref_chars": ref, "errors": err,
            "cer": round(err / max(ref, 1), 4),
            "no_numeral_cer": round(err_nd / max(ref_nd, 1), 4),
            "term_hits": term_hits, "term_total": term_total,
            "echo_utts": echo_utts,
            "avg_secs": round(sum(r["secs"] for r in ok) / max(len(ok), 1), 3)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("endpoint")
    parser.add_argument("model")
    parser.add_argument("manifest")
    parser.add_argument("--temperature", type=float, default=None)
    parser.add_argument("--hotwords-mode", choices=("none", "hotwords", "prompt"),
                        default="none", help="how to pass --hotwords in multipart form")
    parser.add_argument("--hotwords", default="",
                        help="comma/space-separated hotwords or @file path")
    parser.add_argument("--noproxy", action="store_true",
                        help="always bypass HTTP_PROXY (LAN hosts bypass automatically)")
    parser.add_argument("--out", default=None)
    parser.add_argument("--no-t2s", action="store_true",
                        help="skip traditional->simplified normalization")
    args = parser.parse_args()
    if not args.no_t2s and _zh_convert is None:
        print("warning: zhconv not installed; t2s normalization disabled",
              file=sys.stderr)
    items = json.load(open(args.manifest, encoding="utf-8"))
    hw = parse_hotwords(args.hotwords)
    results = []
    for result in benchmark(args.endpoint, args.model, items,
                            args.temperature, not args.no_t2s,
                            args.hotwords_mode, hw, args.noproxy):
        results.append({**result, "model": args.model})
        if "hyp" in result:
            print(json.dumps({"utt": result["utt"], "secs": result["secs"],
                              "cer": result["cer"], "ref": result["text"],
                              "hyp": result["hyp"],
                              "echoed": result["echoed_hotwords"]},
                             ensure_ascii=False),
                  flush=True)
        else:
            print(json.dumps({"utt": result["utt"],
                              "error": result["error"]}, ensure_ascii=False),
                  flush=True)
    summary = summarize(results)
    print("SUMMARY " + json.dumps(summary, ensure_ascii=False))
    if args.out:
        json.dump({"summary": summary, "results": results},
                  open(args.out, "w", encoding="utf-8"),
                  ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
