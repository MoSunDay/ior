#!/usr/bin/env python3
"""Pure-function C ABI & packaging parity verifier for `crates/macos-imk`.

Validates on Linux (without Xcode/swiftc) that:
1. Every `ior_*` symbol and `IOR_*` macro referenced in macOS Swift sources
   exists in `crates/ior-ffi/include/ior_engine.h` with exact parameter arity
   and is exported by the compiled `libior_engine.so` shared library;
2. `crates/macos-imk/scripts/build-macos.sh` compiles every Swift source under
   `Sources/`, bundles optional `domain-*.ior` packs, and passes `bash -n`;
3. New Swift files stay class-free (pure struct/enum/functions) and <= 400 lines.
"""

from __future__ import annotations

import ctypes
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HEADER = ROOT / "crates" / "ior-ffi" / "include" / "ior_engine.h"
MACOS_DIR = ROOT / "crates" / "macos-imk"
SOURCES_DIR = MACOS_DIR / "Sources"
BUILD_SCRIPT = MACOS_DIR / "scripts" / "build-macos.sh"
NEW_SWIFT_FILES = (
    "CuiSurfaceRenderer.swift",
    "LexiconBridge.swift",
    "LexiconSheets.swift",
    "LexiconPreferencesView.swift",
)


def parse_header_symbols(text: str) -> tuple[dict[str, int], set[str]]:
    """Returns `(func_name -> arity, defined_macros)` from `ior_engine.h`."""
    macros = set(re.findall(r"^\s*#define\s+(IOR_[A-Z0-9_]+)\b", text, re.M))
    cleaned = re.sub(r"//.*", "", text)
    funcs: dict[str, int] = {}
    for match in re.finditer(r"\b(ior_[a-z0-9_]+)\s*\(([^;{}]*)\)\s*;", cleaned, re.S):
        name = match.group(1)
        params_raw = " ".join(match.group(2).split())
        if not params_raw or params_raw == "void":
            funcs[name] = 0
        else:
            funcs[name] = len([p for p in params_raw.split(",") if p.strip()])
    return funcs, macros


def strip_swift_comments_and_strings(src: str) -> str:
    """Strips `//` comments and string literals while keeping structure intact."""
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            while i < n and src[i] != "\n":
                i += 1
            continue
        if ch == '"':
            out.append('"')
            i += 1
            while i < n:
                if src[i] == "\\" and i + 1 < n:
                    i += 2
                    continue
                if src[i] == '"':
                    out.append('"')
                    i += 1
                    break
                i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def count_call_args(code: str, open_paren_idx: int) -> int:
    """Counts top-level comma-separated arguments starting at `(`."""
    depth = 0
    has_token = False
    commas = 0
    i = open_paren_idx
    while i < len(code):
        ch = code[i]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return commas + 1 if has_token else 0
        elif depth == 1:
            if ch == ",":
                commas += 1
            elif not ch.isspace():
                has_token = True
        i += 1
    raise AssertionError(f"unterminated '(' near offset {open_paren_idx}")


def verify_balanced_delimiters(path: Path, cleaned: str) -> None:
    pairs = {")": "(", "]": "[", "}": "{"}
    stack: list[str] = []
    for ch in cleaned:
        if ch in "([{":
            stack.append(ch)
        elif ch in ")]}":
            assert stack and stack[-1] == pairs[ch], f"{path.name}: unbalanced '{ch}'"
            stack.pop()
    assert not stack, f"{path.name}: unclosed delimiters {stack}"


def main() -> int:
    header_text = HEADER.read_text(encoding="utf-8")
    header_funcs, header_macros = parse_header_symbols(header_text)
    assert len(header_funcs) >= 70, f"unexpectedly few C ABI funcs: {len(header_funcs)}"

    lib_path = ROOT / "target" / "release" / "libior_engine.so"
    assert lib_path.is_file(), f"build release libior_engine.so first: {lib_path}"
    cdll = ctypes.CDLL(str(lib_path))

    referenced_funcs: set[str] = set()
    swift_files = sorted(SOURCES_DIR.glob("*.swift"))
    assert swift_files, "no Swift sources found"

    for path in swift_files:
        raw = path.read_text(encoding="utf-8")
        cleaned = strip_swift_comments_and_strings(raw)
        verify_balanced_delimiters(path, cleaned)

        if path.name in NEW_SWIFT_FILES:
            lines = raw.splitlines()
            assert len(lines) <= 400, f"{path.name}: {len(lines)} > 400 lines"
            assert not re.search(r"\bclass\s+[A-Za-z_]", cleaned), (
                f"{path.name}: new file must not declare a class"
            )
        if path.name == "CandidatePanel.swift":
            for forbidden in ("NSBezierPath", "NSAttributedString", "windowBackgroundColor"):
                assert forbidden not in cleaned, (
                    f"CandidatePanel.swift must use CUI framebuffer, not AppKit {forbidden}"
                )

        for m in re.finditer(r"\b(IOR_[A-Z0-9_]+)\b", cleaned):
            macro = m.group(1)
            assert macro in header_macros, f"{path.name}: unknown macro {macro}"

        for m in re.finditer(r"\b(ior_[a-z0-9_]+)\s*\(", cleaned):
            fn = m.group(1)
            assert fn in header_funcs, f"{path.name}: unknown C ABI function {fn}"
            got_arity = count_call_args(cleaned, m.end() - 1)
            want_arity = header_funcs[fn]
            assert got_arity == want_arity, (
                f"{path.name}: {fn} called with {got_arity} args, header expects {want_arity}"
            )
            referenced_funcs.add(fn)

    for fn in sorted(referenced_funcs):
        assert hasattr(cdll, fn), f"libior_engine.so missing symbol: {fn}"

    script_text = BUILD_SCRIPT.read_text(encoding="utf-8")
    for path in swift_files:
        assert f'Sources/{path.name}"' in script_text, (
            f"build-macos.sh missing Swift source {path.name}"
        )
    assert "domain-*.ior" in script_text, "build-macos.sh should package domain-*.ior packs"

    proc = subprocess.run(["bash", "-n", str(BUILD_SCRIPT)], capture_output=True, text=True)
    assert proc.returncode == 0, f"build-macos.sh syntax error: {proc.stderr}"

    print(
        f"test_macos_cabi_parity.py: OK "
        f"({len(swift_files)} Swift files, {len(referenced_funcs)} C ABI symbols verified)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
