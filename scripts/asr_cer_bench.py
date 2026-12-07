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
import json
import re
import sys
import time
import urllib.request
import uuid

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


def transcribe(endpoint, model, wav_path, language="zh", temperature=None,
               timeout=300):
    """One multipart POST; returns (elapsed_seconds, transcript)."""
    boundary = "----iorCER" + uuid.uuid4().hex
    fields = [("model", model), ("language", language),
              ("response_format", "text")]
    if temperature is not None:
        fields.append(("temperature", str(temperature)))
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
    start = time.monotonic()
    with urllib.request.urlopen(request, timeout=timeout) as response:
        body = response.read().decode("utf-8", "replace").strip()
    secs = time.monotonic() - start
    if body.startswith("{"):
        try:
            body = json.loads(body)["text"]
        except (ValueError, KeyError):
            pass
    return secs, body.strip()


def benchmark(endpoint, model, items, temperature=None, use_t2s=True):
    """Yields one result dict per item; pure apart from the HTTP call."""
    for item in items:
        try:
            secs, hyp = transcribe(endpoint, model, item["wav"],
                                   temperature=temperature)
        except Exception as exc:  # noqa: BLE001 - report and continue
            yield {**item, "error": str(exc)}
            continue
        ref = normalize(item["text"], use_t2s)
        hyp_n = normalize(hyp, use_t2s)
        dist = levenshtein(ref, hyp_n)
        yield {**item, "secs": round(secs, 3), "hyp": hyp,
               "errors": dist, "ref_chars": len(ref),
               "cer": round(dist / max(len(ref), 1), 4),
               "no_numeral_errors": levenshtein(strip_numerals(ref),
                                                 strip_numerals(hyp_n)),
               "no_numeral_chars": len(strip_numerals(ref))}


def summarize(results):
    """Aggregates per-utterance results into a corpus summary dict."""
    ok = [r for r in results if "hyp" in r]
    ref = sum(r["ref_chars"] for r in ok)
    err = sum(r["errors"] for r in ok)
    ref_nd = sum(r["no_numeral_chars"] for r in ok)
    err_nd = sum(r["no_numeral_errors"] for r in ok)
    return {"model": results[0].get("model") if results else None,
            "n": len(results), "failed": len(results) - len(ok),
            "ref_chars": ref, "errors": err,
            "cer": round(err / max(ref, 1), 4),
            "no_numeral_cer": round(err_nd / max(ref_nd, 1), 4),
            "avg_secs": round(sum(r["secs"] for r in ok) / max(len(ok), 1), 3)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("endpoint")
    parser.add_argument("model")
    parser.add_argument("manifest")
    parser.add_argument("--temperature", type=float, default=None)
    parser.add_argument("--out", default=None)
    parser.add_argument("--no-t2s", action="store_true",
                        help="skip traditional->simplified normalization")
    args = parser.parse_args()
    if not args.no_t2s and _zh_convert is None:
        print("warning: zhconv not installed; t2s normalization disabled",
              file=sys.stderr)
    items = json.load(open(args.manifest, encoding="utf-8"))
    results = []
    for result in benchmark(args.endpoint, args.model, items,
                            args.temperature, not args.no_t2s):
        results.append({**result, "model": args.model})
        if "hyp" in result:
            print(json.dumps({"utt": result["utt"], "secs": result["secs"],
                              "cer": result["cer"], "ref": result["text"],
                              "hyp": result["hyp"]}, ensure_ascii=False),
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
