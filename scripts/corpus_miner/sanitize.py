"""Privacy-first corpus file walker, comment extractor, and secret redactor.

Pure functions only. Automatically skips VCS/build/secret directories, key/env
files, lines resembling credentials/tokens/URL passwords, and scrubs URLs,
emails, and local filesystem paths before mining or optional LLM enrichment.
"""

from __future__ import annotations

import math
import os
import re
from pathlib import Path
from typing import Iterable, Optional

SKIP_DIRS: frozenset[str] = frozenset(
    {
        ".git",
        ".hg",
        ".svn",
        ".venv",
        "venv",
        "node_modules",
        "target",
        "build",
        "dist",
        "__pycache__",
        ".mypy_cache",
        ".pytest_cache",
        ".idea",
        ".vscode",
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
    }
)

DOC_EXTS: frozenset[str] = frozenset({".md", ".markdown", ".txt", ".rst", ".org", ".adoc"})

SLASH_COMMENT_EXTS: frozenset[str] = frozenset(
    {".rs", ".ts", ".tsx", ".js", ".jsx", ".go", ".c", ".h", ".cpp", ".hpp", ".swift", ".java"}
)

HASH_COMMENT_EXTS: frozenset[str] = frozenset({".py", ".sh", ".toml", ".yaml", ".yml"})

SECRET_FILENAME_RE = re.compile(
    r"(?i)(^\.env(\.|$)|secret|credential|password|passwd|id_rsa|id_ed25519|\.(pem|key|p12|pfx|jks)$)"
)

TOKEN_PREFIX_RE = re.compile(
    r"(?:sk-[A-Za-z0-9_-]{12,}|pk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9_]{16,}|"
    r"github_pat_[A-Za-z0-9_]{16,}|xox[baprs]-[A-Za-z0-9-]{12,}|"
    r"AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{20,}|"
    r"(?i:\b(?:bearer|basic)\s+[A-Za-z0-9._+/=-]{16,}))"
)

PEM_MARKER_RE = re.compile(r"-----BEGIN [A-Z0-9 ]*(?:PRIVATE|RSA|EC|OPENSSH) KEY-----")

URL_CRED_RE = re.compile(
    r"(?i)\b(?:https?|postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|redis|amqp|ftp)://"
    r"[^/\s:@]+:[^/\s@]+@"
)

SECRET_ASSIGN_RE = re.compile(
    r"(?i)\b(?:api[_-]?key|secret[_-]?key|access[_-]?key|auth[_-]?token|"
    r"client[_-]?secret|private[_-]?key|db[_-]?password|password|passwd|pwd|dsn|token)\b"
    r"\s*[:=]\s*['\"]?([^\s'\"#,;}{]{6,})"
)

BENIGN_PLACEHOLDER_RE = re.compile(
    r"(?i)^(?:<unset>|<set>|<[^>]+>|\$\{?[A-Z0-9_]+\}?|your[_-].*|example.*|"
    r"changeme|placeholder|redacted|none|null|true|false|ior_[a-z0-9_]+|env:[a-z0-9_]+)$"
)

LONG_BLOB_RE = re.compile(r"\b[A-Za-z0-9+/=_-]{36,}\b")
URL_RE = re.compile(r"(?i)\bhttps?://\S+")
EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
MD_LINK_RE = re.compile(r"\[([^\]]{1,80})\]\([^)]+\)")
UNIX_PATH_RE = re.compile(r"(?:(?<=^)|(?<=[\s(\"'`]))(?:/[A-Za-z0-9._-]+){2,}")
WIN_PATH_RE = re.compile(r"\b[A-Za-z]:\\(?:[^\s\\\"'`]+\\)+[^\s\\\"'`]*")
WS_RE = re.compile(r"\s+")


def _shannon_entropy(text: str) -> float:
    if not text:
        return 0.0
    counts: dict[str, int] = {}
    for ch in text:
        counts[ch] = counts.get(ch, 0) + 1
    total = float(len(text))
    return -sum((c / total) * math.log2(c / total) for c in counts.values())


def _has_high_entropy_blob(line: str) -> bool:
    for match in LONG_BLOB_RE.finditer(line):
        tok = match.group(0)
        # Skip plain English hyphenated slugs or pure repeated punctuation.
        if "-" in tok and tok.replace("-", "").isalpha():
            continue
        classes = (
            any(c.islower() for c in tok)
            + any(c.isupper() for c in tok)
            + any(c.isdigit() for c in tok)
        )
        if classes >= 2 and _shannon_entropy(tok) >= 3.6:
            return True
    return False


def is_sensitive_line(line: str) -> bool:
    """Returns True when a line appears to contain secrets, tokens, or URL credentials."""
    if not line:
        return False
    if PEM_MARKER_RE.search(line) or URL_CRED_RE.search(line) or TOKEN_PREFIX_RE.search(line):
        return True
    for match in SECRET_ASSIGN_RE.finditer(line):
        val = match.group(1).strip()
        if val and not BENIGN_PLACEHOLDER_RE.match(val):
            return True
    return _has_high_entropy_blob(line)


def sanitize_line(line: str) -> Optional[str]:
    """Drops sensitive lines (returning None) and redacts URLs, emails, and paths."""
    stripped = line.strip()
    if not stripped:
        return ""
    if is_sensitive_line(stripped):
        return None
    cleaned = MD_LINK_RE.sub(r"\1", stripped)
    cleaned = URL_RE.sub(" ", cleaned)
    cleaned = EMAIL_RE.sub(" ", cleaned)
    cleaned = UNIX_PATH_RE.sub(" ", cleaned)
    cleaned = WIN_PATH_RE.sub(" ", cleaned)
    cleaned = cleaned.replace("\t", " ")
    return WS_RE.sub(" ", cleaned).strip()


def _is_secret_filename(path: Path) -> bool:
    return bool(SECRET_FILENAME_RE.search(path.name))


def walk_corpus_files(
    inputs: Iterable[Path],
    max_file_bytes: int = 2 * 1024 * 1024,
) -> list[Path]:
    """Collects readable doc and source files while skipping VCS/build/secret files."""
    allowed = DOC_EXTS | SLASH_COMMENT_EXTS | HASH_COMMENT_EXTS
    found: list[Path] = []
    seen: set[Path] = set()
    for raw in inputs:
        p = Path(raw).expanduser()
        if not p.exists():
            continue
        if p.is_file():
            resolved = p.resolve()
            if (
                resolved not in seen
                and not _is_secret_filename(p)
                and p.stat().st_size <= max_file_bytes
            ):
                seen.add(resolved)
                found.append(p)
            continue
        for root, dirs, files in os.walk(p):
            dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS and not d.startswith("."))
            for name in sorted(files):
                cand = Path(root) / name
                if cand.is_symlink() or _is_secret_filename(cand):
                    continue
                if cand.suffix.lower() not in allowed:
                    continue
                try:
                    if cand.stat().st_size > max_file_bytes:
                        continue
                except OSError:
                    continue
                resolved = cand.resolve()
                if resolved not in seen:
                    seen.add(resolved)
                    found.append(cand)
    return found


def _extract_markdown_lines(raw_text: str) -> list[str]:
    out: list[str] = []
    in_fence = False
    for line in raw_text.splitlines():
        s = line.strip()
        if s.startswith("```") or s.startswith("~~~"):
            in_fence = not in_fence
            continue
        if in_fence:
            if s.startswith(("//", "# ")):
                out.append(s.lstrip("/# ").strip())
            continue
        out.append(line)
    return out


def _extract_slash_comments(raw_text: str) -> list[str]:
    out: list[str] = []
    in_block = False
    for line in raw_text.splitlines():
        s = line.strip()
        if in_block:
            if "*/" in s:
                before, _ = s.split("*/", 1)
                text = before.lstrip("* ").strip()
                if text:
                    out.append(text)
                in_block = False
            else:
                text = s.lstrip("* ").strip()
                if text:
                    out.append(text)
            continue
        if "/*" in s:
            _, after = s.split("/*", 1)
            if "*/" in after:
                body, _ = after.split("*/", 1)
                if body.strip():
                    out.append(body.strip())
            else:
                in_block = True
                if after.strip():
                    out.append(after.strip())
            continue
        idx = line.find("//")
        if idx >= 0 and (idx == 0 or line[idx - 1] != ":"):
            text = line[idx:].lstrip("/! ").strip()
            if text:
                out.append(text)
    return out


def _extract_hash_comments(raw_text: str, is_python: bool) -> list[str]:
    out: list[str] = []
    in_doc: Optional[str] = None
    for line in raw_text.splitlines():
        s = line.strip()
        if is_python:
            if in_doc:
                if in_doc in s:
                    before, _ = s.split(in_doc, 1)
                    if before.strip():
                        out.append(before.strip())
                    in_doc = None
                elif s:
                    out.append(s)
                continue
            for quote in ('"""', "'''"):
                if s.startswith(quote):
                    rest = s[3:]
                    if quote in rest:
                        body, _ = rest.split(quote, 1)
                        if body.strip():
                            out.append(body.strip())
                    else:
                        in_doc = quote
                        if rest.strip():
                            out.append(rest.strip())
                    break
            else:
                if s.startswith("#") and not s.startswith("#!"):
                    text = s.lstrip("# ").strip()
                    if text:
                        out.append(text)
        elif s.startswith("#") and not s.startswith("#!"):
            text = s.lstrip("# ").strip()
            if text:
                out.append(text)
    return out


def extract_text_from_file(path: Path) -> list[str]:
    """Reads prose from doc files or comments/docstrings from source files."""
    try:
        raw = path.read_text(encoding="utf-8", errors="ignore")
    except OSError:
        return []
    ext = path.suffix.lower()
    if ext in DOC_EXTS:
        return _extract_markdown_lines(raw)
    if ext in SLASH_COMMENT_EXTS:
        return _extract_slash_comments(raw)
    if ext in HASH_COMMENT_EXTS:
        return _extract_hash_comments(raw, is_python=(ext == ".py"))
    return raw.splitlines()


def collect_corpus_lines(
    inputs: Iterable[Path],
    max_file_bytes: int = 2 * 1024 * 1024,
) -> dict[str, object]:
    """Walks inputs, extracts prose/comments, and returns sanitized lines + stats."""
    files = walk_corpus_files(inputs, max_file_bytes=max_file_bytes)
    lines: list[str] = []
    skipped_sensitive = 0
    for path in files:
        for raw_line in extract_text_from_file(path):
            cleaned = sanitize_line(raw_line)
            if cleaned is None:
                skipped_sensitive += 1
            elif cleaned:
                lines.append(cleaned)
    return {
        "files": [str(p) for p in files],
        "file_count": len(files),
        "lines": lines,
        "skipped_sensitive": skipped_sensitive,
    }
