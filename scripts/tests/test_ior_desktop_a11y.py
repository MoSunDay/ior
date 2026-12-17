#!/usr/bin/env python3
"""Pure-functional unit tests for `scripts/ior_desktop_a11y_core.py` (0 classes)."""

from __future__ import annotations

import os
import stat
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import ior_desktop_a11y_core as core  # noqa: E402


def test_coords_space_classification() -> None:
    assert core.classify_coords_space((100, 100, 1920, 1200), (150, 180, 100, 32)) == "screen"
    assert core.classify_coords_space((0, 0, 400, 220), (16, 16, 368, 34)) == "window-relative"
    assert core.classify_coords_space((0, 0, 0, 0), (0, 0, 0, 0)) == "none"
    assert core.classify_coords_space((100, 100, 800, 600), (-9999, 0, 10, 10)) == "none"


def test_interactive_and_query_matching() -> None:
    assert core.element_is_interactive("push button", [], [])
    assert core.element_is_interactive("panel", ["click"], [])
    assert core.element_is_interactive("filler", [], ["editable"])
    assert not core.element_is_interactive("panel", [], ["visible", "showing"])

    item = {
        "ref": "e3",
        "role": "push button",
        "name": "确定提交",
        "description": "submit form",
    }
    assert core.matches_query(item, "确定", "")
    assert core.matches_query(item, "submit", "button")
    assert not core.matches_query(item, "取消", "")
    assert not core.matches_query(item, "确定", "entry")


def test_private_cache_0600_roundtrip() -> None:
    with tempfile.TemporaryDirectory(prefix="ior-a11y-test-") as td:
        cache = Path(td) / "refs.json"
        payload = {
            "elements": [
                {"ref": "e1", "role": "push button", "name": "OK", "center": [50, 60]},
                {"ref": "e2", "role": "text", "name": "Search", "center": [100, 60]},
            ]
        }
        core.write_private_cache(cache, payload)
        mode = stat.S_IMODE(os.stat(cache).st_mode)
        assert mode == 0o600, f"expected 0600, got {oct(mode)}"
        hit = core.find_ref_entry(cache, "E2")
        assert hit is not None and hit["name"] == "Search"
        assert core.find_ref_entry(cache, "e99") is None


def main() -> int:
    test_coords_space_classification()
    test_interactive_and_query_matching()
    test_private_cache_0600_roundtrip()
    print("test_ior_desktop_a11y.py: all checks passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
