#!/usr/bin/env python3
"""Pure-functional Linux AT-SPI2 traversal, coordinate classification, and 0600 ref cache.

Strictly 0 classes; stdlib + system `gi.repository.Atspi` only.
"""

from __future__ import annotations

import json
import os
import tempfile
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

INTERACTIVE_ROLES = frozenset(
    {
        "push button",
        "toggle button",
        "check box",
        "radio button",
        "menu item",
        "check menu item",
        "radio menu item",
        "menu",
        "page tab",
        "link",
        "text",
        "entry",
        "password text",
        "spin button",
        "combo box",
        "slider",
        "list item",
        "tree item",
        "icon",
        "switch",
        "document web",
    }
)

TRACKED_STATES = frozenset(
    {"visible", "showing", "sensitive", "focused", "checked", "editable", "active", "focusable"}
)


def default_cache_path() -> Path:
    return Path(f"/tmp/ior-desktop-refs-{os.getuid()}.json")


def load_atspi() -> Any:
    import gi  # type: ignore

    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi  # type: ignore

    return Atspi


def classify_coords_space(
    win_bounds: Tuple[int, int, int, int],
    el_bounds: Tuple[int, int, int, int],
) -> str:
    wx, wy, ww, wh = win_bounds
    ex, ey, ew, eh = el_bounds
    if ew <= 0 or eh <= 0 or ex < -2000 or ey < -2000:
        return "none"
    if wx != 0 or wy != 0:
        return "screen"
    if ww > 0 and wh > 0:
        return "window-relative"
    return "none"


def element_is_interactive(role: str, actions: Sequence[str], states: Sequence[str]) -> bool:
    if role in INTERACTIVE_ROLES or actions:
        return True
    return "editable" in states or "focusable" in states


def matches_query(item: Dict[str, Any], query: str, role_filter: str) -> bool:
    q = query.strip().lower()
    rf = role_filter.strip().lower()
    if rf and rf not in str(item.get("role", "")).lower():
        return False
    if not q:
        return True
    hay = " ".join(
        str(item.get(k, "")) for k in ("name", "description", "role", "text")
    ).lower()
    return q in hay


def write_private_cache(cache_path: Path, payload: Dict[str, Any]) -> None:
    cache_path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".ior-refs-", suffix=".tmp", dir=str(cache_path.parent))
    try:
        os.fchmod(fd, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(payload, fh, ensure_ascii=False, indent=2)
        os.replace(tmp_name, cache_path)
        os.chmod(cache_path, 0o600)
    except Exception:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def read_cache(cache_path: Path) -> Dict[str, Any]:
    if not cache_path.is_file():
        return {"elements": []}
    return json.loads(cache_path.read_text(encoding="utf-8"))


def find_ref_entry(cache_path: Path, ref: str) -> Optional[Dict[str, Any]]:
    want = ref.strip().lower()
    for el in read_cache(cache_path).get("elements", []):
        if str(el.get("ref", "")).lower() == want:
            return el
    return None


def safe_str(fn: Any, default: str = "") -> str:
    try:
        v = fn()
        return str(v) if v is not None else default
    except Exception:
        return default


def read_node_states(node: Any) -> List[str]:
    out: List[str] = []
    try:
        for st in node.get_state_set().get_states():
            name = getattr(st, "value_nick", "") or str(st)
            if name in TRACKED_STATES:
                out.append(name)
    except Exception:
        pass
    return out


def read_node_actions(node: Any) -> List[str]:
    acts: List[str] = []
    try:
        ai = node.get_action_iface()
        if ai:
            for idx in range(min(ai.get_n_actions(), 8)):
                name = safe_str(lambda i=idx: ai.get_action_name(i))
                if name:
                    acts.append(name)
    except Exception:
        pass
    return acts


def read_node_extents(node: Any, atspi_mod: Any) -> Tuple[int, int, int, int]:
    try:
        ext = node.get_extents(atspi_mod.CoordType.SCREEN)
        return (int(ext.x), int(ext.y), int(ext.width), int(ext.height))
    except Exception:
        return (0, 0, 0, 0)


def collect_elements(
    atspi_mod: Any,
    app_filter: str,
    window_filter: str,
    max_depth: int,
    max_nodes: int,
    interactive_only: bool,
) -> List[Dict[str, Any]]:
    desk = atspi_mod.get_desktop(0)
    elements: List[Dict[str, Any]] = []
    app_q, win_q = app_filter.strip().lower(), window_filter.strip().lower()
    ref_seq = 0
    for app_idx in range(desk.get_child_count()):
        app = desk.get_child_at_index(app_idx)
        if not app:
            continue
        app_name = safe_str(app.get_name)
        if app_q and app_q not in app_name.lower():
            continue
        for win_idx in range(app.get_child_count()):
            win = app.get_child_at_index(win_idx)
            if not win:
                continue
            win_name = safe_str(win.get_name)
            if win_q and win_q not in win_name.lower():
                continue
            win_bounds = read_node_extents(win, atspi_mod)
            queue: List[Tuple[Any, int, List[int]]] = [(win, 0, [])]
            visited = 0
            while queue and len(elements) < max_nodes and visited < max_nodes * 12:
                node, depth, path = queue.pop(0)
                visited += 1
                role = safe_str(node.get_role_name)
                name = safe_str(node.get_name)
                desc = safe_str(node.get_description)
                states = read_node_states(node)
                actions = read_node_actions(node)
                bounds = read_node_extents(node, atspi_mod)
                inter = element_is_interactive(role, actions, states)
                if depth > 0 and (inter if interactive_only else (inter or bool(name.strip()))):
                    ref_seq += 1
                    space = classify_coords_space(win_bounds, bounds)
                    elements.append(
                        {
                            "ref": f"e{ref_seq}",
                            "app": app_name,
                            "window": win_name,
                            "path": path,
                            "role": role,
                            "name": name,
                            "description": desc,
                            "states": states,
                            "actions": actions,
                            "bounds": list(bounds),
                            "center": [bounds[0] + bounds[2] // 2, bounds[1] + bounds[3] // 2],
                            "coords_space": space,
                        }
                    )
                if depth < max_depth:
                    try:
                        child_n = min(node.get_child_count(), 64)
                    except Exception:
                        child_n = 0
                    for ci in range(child_n):
                        ch = node.get_child_at_index(ci)
                        if ch is not None:
                            queue.append((ch, depth + 1, path + [ci]))
    return elements


def locate_cached_node(atspi_mod: Any, entry: Dict[str, Any]) -> Optional[Any]:
    desk = atspi_mod.get_desktop(0)
    target_app, target_win = str(entry.get("app", "")), str(entry.get("window", ""))
    path = entry.get("path", [])
    for app_idx in range(desk.get_child_count()):
        app = desk.get_child_at_index(app_idx)
        if not app or safe_str(app.get_name) != target_app:
            continue
        for win_idx in range(app.get_child_count()):
            win = app.get_child_at_index(win_idx)
            if not win or safe_str(win.get_name) != target_win:
                continue
            cur = win
            ok = True
            for step in path:
                if step < 0 or step >= cur.get_child_count():
                    ok = False
                    break
                cur = cur.get_child_at_index(step)
                if cur is None:
                    ok = False
                    break
            if ok:
                return cur
    return None
