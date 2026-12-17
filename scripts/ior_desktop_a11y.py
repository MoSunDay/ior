#!/usr/bin/env python3
"""Pure-functional Linux AT-SPI2 CLI entrypoint (`tree`, `find`, `act`, `set-text`, `resolve-ref`, `som-boxes`)."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Sequence

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ior_desktop_a11y_core as core  # noqa: E402


def emit_error(msg: str, as_json: bool) -> int:
    if as_json:
        print(json.dumps({"ok": False, "error": msg}, ensure_ascii=False))
    else:
        print(f"ior-desktop a11y: {msg}", file=sys.stderr)
    return 1


def cmd_tree_or_find(args: argparse.Namespace, is_find: bool) -> int:
    atspi_mod = core.load_atspi()
    all_els = core.collect_elements(
        atspi_mod,
        args.app,
        args.window,
        args.max_depth,
        args.max_nodes,
        True if is_find else args.interactive_only,
    )
    core.write_private_cache(core.default_cache_path(), {"elements": all_els})
    els = [e for e in all_els if core.matches_query(e, args.query, args.role)] if is_find else all_els
    if args.json:
        print(json.dumps({"ok": True, "count": len(els), "elements": els}, ensure_ascii=False))
        return 0
    for e in els:
        bx, by, bw, bh = e["bounds"]
        acts = ",".join(e["actions"]) if e["actions"] else "-"
        print(
            f"{e['ref']}\t{e['role']}\t{e['name'] or e['description'] or '-'}\t"
            f"{e['coords_space']}={bx},{by},{bw},{bh}\tacts={acts}\tapp={e['app']}\twin={e['window']}"
        )
    return 0


def cmd_act(args: argparse.Namespace) -> int:
    entry = core.find_ref_entry(core.default_cache_path(), args.ref)
    if entry is None:
        return emit_error(f"ref '{args.ref}' not found in cache (run `ior-desktop a11y tree` first)", args.json)
    node = core.locate_cached_node(core.load_atspi(), entry)
    if node is None:
        return emit_error(f"ref '{args.ref}' is stale (window or widget closed)", args.json)
    ai = node.get_action_iface()
    if not ai or ai.get_n_actions() <= 0:
        return emit_error(f"ref '{args.ref}' ({entry.get('role')}) exposes no AT-SPI actions", args.json)
    chosen = 0
    chosen_name = core.safe_str(lambda: ai.get_action_name(0), "action0")
    if args.action:
        want = args.action.strip().lower()
        for i in range(ai.get_n_actions()):
            nm = core.safe_str(lambda k=i: ai.get_action_name(k))
            if nm.lower() == want:
                chosen, chosen_name = i, nm
                break
    ok = bool(ai.do_action(chosen))
    if args.json:
        print(
            json.dumps(
                {
                    "ok": ok,
                    "ref": entry["ref"],
                    "action": chosen_name,
                    "role": entry.get("role", ""),
                    "name": entry.get("name", ""),
                },
                ensure_ascii=False,
            )
        )
    else:
        print(f"acted\t{entry['ref']}\t{chosen_name}\t{entry.get('name', '')}")
    return 0 if ok else 1


def cmd_set_text(args: argparse.Namespace) -> int:
    entry = core.find_ref_entry(core.default_cache_path(), args.ref)
    if entry is None:
        return emit_error(f"ref '{args.ref}' not found", args.json)
    node = core.locate_cached_node(core.load_atspi(), entry)
    if node is None:
        return emit_error(f"ref '{args.ref}' is stale", args.json)
    ed = node.get_editable_text_iface()
    if not ed:
        return emit_error(f"ref '{args.ref}' is not editable", args.json)
    ok = bool(ed.set_text_contents(args.text))
    nbytes = len(args.text.encode("utf-8"))
    if args.json:
        print(json.dumps({"ok": ok, "ref": entry["ref"], "bytes": nbytes}, ensure_ascii=False))
    else:
        print(f"set_text\t{entry['ref']}\tbytes={nbytes}")
    return 0 if ok else 1


def cmd_resolve_ref(args: argparse.Namespace) -> int:
    entry = core.find_ref_entry(core.default_cache_path(), args.ref)
    if entry is None:
        return 1
    cx, cy = entry.get("center", [0, 0])
    has_act = 1 if entry.get("actions") else 0
    print(f"found\t{entry['ref']}\t{entry.get('coords_space', 'none')}\t{cx}\t{cy}\t{has_act}")
    return 0


def cmd_som_boxes(args: argparse.Namespace) -> int:
    els = core.collect_elements(core.load_atspi(), args.app, args.window, args.max_depth, args.max_nodes, True)
    core.write_private_cache(core.default_cache_path(), {"elements": els})
    for e in els:
        if e.get("coords_space") != "screen":
            continue
        bx, by, bw, bh = e["bounds"]
        if bw < 6 or bh < 6:
            continue
        label = (e.get("name") or e.get("role") or "").replace("\t", " ").replace("\n", " ")[:40]
        print(f"{e['ref']}\t{bx}\t{by}\t{bw}\t{bh}\t{e['role']}\t{label}")
    return 0


def parse_args(argv: Sequence[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(prog="ior-desktop a11y")
    sub = p.add_subparsers(dest="cmd", required=True)
    for name in ("tree", "find", "som-boxes"):
        sp = sub.add_parser(name)
        if name == "find":
            sp.add_argument("query", nargs="?", default="")
            sp.add_argument("--role", default="")
        sp.add_argument("--app", default="")
        sp.add_argument("--window", default="")
        sp.add_argument("--max-depth", type=int, default=12)
        sp.add_argument("--max-nodes", type=int, default=80)
        sp.add_argument("--interactive-only", action="store_true")
        sp.add_argument("--json", action="store_true")

    sp_act = sub.add_parser("act")
    sp_act.add_argument("ref")
    sp_act.add_argument("--action", default="")
    sp_act.add_argument("--json", action="store_true")

    sp_txt = sub.add_parser("set-text")
    sp_txt.add_argument("ref")
    sp_txt.add_argument("text")
    sp_txt.add_argument("--json", action="store_true")

    sp_res = sub.add_parser("resolve-ref")
    sp_res.add_argument("ref")
    return p.parse_args(argv)


def main(argv: Sequence[str]) -> int:
    args = parse_args(argv)
    if args.cmd == "tree":
        return cmd_tree_or_find(args, False)
    if args.cmd == "find":
        return cmd_tree_or_find(args, True)
    if args.cmd == "act":
        return cmd_act(args)
    if args.cmd == "set-text":
        return cmd_set_text(args)
    if args.cmd == "resolve-ref":
        return cmd_resolve_ref(args)
    if args.cmd == "som-boxes":
        return cmd_som_boxes(args)
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
