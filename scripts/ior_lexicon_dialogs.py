"""Pure-function GTK 3 entry-edit and voice-fix dialogs for `ior-settings` (`06-1`).

Provides:
- `notify_and_report`: triggers D-Bus live reload and formats status feedback;
- `open_entry_dialog`: add or edit in place (including renaming `term`) with
  real-time offline pinyin auto-annotation & clickable polyphonic buttons;
- `open_fix_voice_modal`: quick `misheard -> term` registration without saving
  audio or transcript history.
"""

from __future__ import annotations

from typing import Any, Callable, Optional

from ior_lexicon_backend import (
    annotate_term,
    build_entry_flags,
    notify_live_reload,
    parse_flags_set,
    register_misheard,
    update_entry,
    upsert_entry,
)
from ior_quick_add import normalize_pipe_field, validate_fix_voice_inputs


def notify_and_report(
    action_label: str,
    on_done: Optional[Callable[[str, str], None]],
) -> None:
    """Signals fcitx5 live reload and reports immediate-effect status to UI."""
    reloaded, detail = notify_live_reload()
    if on_done is None:
        return
    if reloaded:
        on_done(f"{action_label}，已 0600 保存并立即热生效（无需重启 fcitx5）", "ok")
    else:
        hint = f"（{detail}）" if detail else ""
        on_done(
            f"{action_label}，已 0600 保存（引擎将在 250ms 内自动同步{hint}）",
            "warn",
        )


def open_entry_dialog(
    parent: Any,
    store: dict[str, Any],
    existing: Optional[dict[str, Any]] = None,
    on_saved: Optional[Callable[[str, str], None]] = None,
) -> None:
    """Modal dialog to add a new entry or edit an existing one (incl. rename)."""
    from gi.repository import Gtk

    is_edit = existing is not None
    old_term = str(existing["term"]) if existing else ""
    dlg = Gtk.Dialog(
        title="编辑个人词条" if is_edit else "新增个人词条",
        transient_for=parent,
        flags=Gtk.DialogFlags.MODAL | Gtk.DialogFlags.DESTROY_WITH_PARENT,
    )
    dlg.set_default_size(520, 390)
    dlg.add_button("取消", Gtk.ResponseType.CANCEL)
    save_btn = dlg.add_button("保存并立即生效", Gtk.ResponseType.OK)
    save_btn.get_style_context().add_class("suggested-action")

    box = dlg.get_content_area()
    box.set_spacing(10)
    box.set_border_width(14)

    grid = Gtk.Grid(row_spacing=8, column_spacing=10)
    box.pack_start(grid, False, False, 0)

    term_e = Gtk.Entry(hexpand=True)
    term_e.set_placeholder_text("如：仙盟问道 / Opencoder / Qwen3-ASR")
    pinyin_e = Gtk.Entry(hexpand=True)
    pinyin_e.set_placeholder_text("留空自动注音；多组读音用 | 分隔")
    alias_e = Gtk.Entry(hexpand=True)
    alias_e.set_placeholder_text("语音常见误听词/口语别名，用 , 或 | 分隔")
    tag_e = Gtk.Entry(hexpand=True)
    tag_e.set_placeholder_text("分类标签，如 AI,项目")
    desc_e = Gtk.Entry(hexpand=True)
    desc_e.set_placeholder_text("简短词义/语境说明（供语音 LLM 润色理解）")
    prio_spin = Gtk.SpinButton.new_with_range(1, 9999, 10)
    prio_spin.set_value(int(existing["priority"]) if existing else 100)

    for idx, (lbl_text, widget) in enumerate(
        [
            ("词条：", term_e),
            ("拼音：", pinyin_e),
            ("语音别名：", alias_e),
            ("标签：", tag_e),
            ("词义说明：", desc_e),
            ("优先级：", prio_spin),
        ]
    ):
        grid.attach(Gtk.Label(label=lbl_text, xalign=1.0), 0, idx, 1, 1)
        grid.attach(widget, 1, idx, 1, 1)

    poly_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
    box.pack_start(poly_row, False, False, 0)

    flags_set = (
        parse_flags_set(str(existing["flags"]))
        if existing
        else {"enabled", "pinyin", "voice_asr", "voice_llm"}
    )
    chk_enabled = Gtk.CheckButton(label="启用", active="enabled" in flags_set)
    chk_pinned = Gtk.CheckButton(label="置顶优先（免衰减）", active="pinned" in flags_set)
    chk_always = Gtk.CheckButton(label="常驻润色上下文", active="always_llm" in flags_set)
    chk_pinyin = Gtk.CheckButton(label="拼音输入", active="pinyin" in flags_set)
    chk_asr = Gtk.CheckButton(label="语音识别/纠偏", active="voice_asr" in flags_set)
    chk_llm = Gtk.CheckButton(label="语音润色理解", active="voice_llm" in flags_set)

    row1 = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
    for w in (chk_enabled, chk_pinned, chk_always):
        row1.pack_start(w, False, False, 0)
    row2 = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
    row2.pack_start(Gtk.Label(label="生效范围："), False, False, 0)
    for w in (chk_pinyin, chk_asr, chk_llm):
        row2.pack_start(w, False, False, 0)
    box.pack_start(row1, False, False, 0)
    box.pack_start(row2, False, False, 0)

    err_lbl = Gtk.Label(label="", xalign=0.0)
    err_lbl.get_style_context().add_class("ior-status-err")
    box.pack_start(err_lbl, False, False, 0)

    state = {"pinyin_dirty": is_edit}
    if existing:
        term_e.set_text(old_term)
        pinyin_e.set_text(str(existing.get("pinyins", "")))
        alias_e.set_text(str(existing.get("aliases", "")))
        tag_e.set_text(str(existing.get("tags", "")))
        desc_e.set_text(str(existing.get("description", "")))

    def refresh_polyphonic(_widget: object = None) -> None:
        for child in poly_row.get_children():
            poly_row.remove(child)
        term = term_e.get_text().strip()
        if not term:
            return
        cands, warn = annotate_term(store, term)
        if not state["pinyin_dirty"] and cands:
            pinyin_e.set_text(cands[0])
        if cands:
            poly_row.pack_start(Gtk.Label(label="注音候选："), False, False, 0)
            for cand in cands[:4]:
                btn = Gtk.Button(label=cand)

                def _pick(_b: object, py: str = cand) -> None:
                    state["pinyin_dirty"] = True
                    pinyin_e.set_text(py)

                btn.connect("clicked", _pick)
                poly_row.pack_start(btn, False, False, 0)
        elif warn:
            poly_row.pack_start(Gtk.Label(label=f"注音提示：{warn}"), False, False, 0)
        poly_row.show_all()

    term_e.connect("changed", refresh_polyphonic)
    pinyin_e.connect(
        "key-press-event",
        lambda _w, _e: state.__setitem__("pinyin_dirty", True) or False,
    )
    for e in (term_e, pinyin_e, alias_e, tag_e, desc_e):
        e.connect("activate", lambda _w: dlg.response(Gtk.ResponseType.OK))

    dlg.show_all()
    if term_e.get_text().strip():
        refresh_polyphonic()

    while True:
        if dlg.run() != Gtk.ResponseType.OK:
            break
        new_term = term_e.get_text().strip()
        pinyins = normalize_pipe_field(pinyin_e.get_text())
        aliases = normalize_pipe_field(alias_e.get_text())
        tags = normalize_pipe_field(tag_e.get_text())
        desc = desc_e.get_text().strip()
        prio = int(prio_spin.get_value())
        flags = build_entry_flags(
            chk_enabled.get_active(),
            chk_pinned.get_active(),
            chk_always.get_active(),
            chk_pinyin.get_active(),
            chk_asr.get_active(),
            chk_llm.get_active(),
        )
        if is_edit:
            rc, err = update_entry(
                store, old_term, new_term, pinyins, aliases, tags, desc, prio, flags
            )
        else:
            rc, err = upsert_entry(
                store, new_term, pinyins, aliases, tags, desc, prio, flags
            )
        if rc != 0:
            err_lbl.set_text(f"校验/保存失败：{err}")
            continue
        label = f"已更新词条「{new_term}」" if is_edit else f"已添加词条「{new_term}」"
        notify_and_report(label, on_saved)
        break
    dlg.destroy()


def open_fix_voice_modal(
    parent: Any,
    store: dict[str, Any],
    on_saved: Optional[Callable[[str, str], None]] = None,
) -> None:
    """In-window modal to register a `misheard -> term` voice correction mapping."""
    from gi.repository import Gtk

    dlg = Gtk.Dialog(
        title="快速修正语音易错词",
        transient_for=parent,
        flags=Gtk.DialogFlags.MODAL | Gtk.DialogFlags.DESTROY_WITH_PARENT,
    )
    dlg.set_default_size(480, 230)
    dlg.add_button("取消", Gtk.ResponseType.CANCEL)
    ok_btn = dlg.add_button("登记并立即生效", Gtk.ResponseType.OK)
    ok_btn.get_style_context().add_class("suggested-action")

    box = dlg.get_content_area()
    box.set_spacing(10)
    box.set_border_width(14)
    box.pack_start(
        Gtk.Label(label="仅保存词条映射，绝不保存语音录音或对话历史。", xalign=0.0),
        False,
        False,
        0,
    )
    grid = Gtk.Grid(row_spacing=8, column_spacing=10)
    mis_e = Gtk.Entry(hexpand=True, placeholder_text="刚才听错的字，如：欧鹏扣德 / 先蒙问道")
    term_e = Gtk.Entry(hexpand=True, placeholder_text="实际想说的标准词，如：Opencoder / 仙盟问道")
    desc_e = Gtk.Entry(hexpand=True, placeholder_text="可选：一句话词义说明（帮助 LLM 理解语境）")
    for idx, (lbl, w) in enumerate(
        [("听错的字：", mis_e), ("标准词：", term_e), ("词义说明：", desc_e)]
    ):
        grid.attach(Gtk.Label(label=lbl, xalign=1.0), 0, idx, 1, 1)
        grid.attach(w, 1, idx, 1, 1)
    box.pack_start(grid, False, False, 0)
    err_lbl = Gtk.Label(label="", xalign=0.0)
    err_lbl.get_style_context().add_class("ior-status-err")
    box.pack_start(err_lbl, False, False, 0)
    for e in (mis_e, term_e, desc_e):
        e.connect("activate", lambda _w: dlg.response(Gtk.ResponseType.OK))
    dlg.show_all()

    while True:
        if dlg.run() != Gtk.ResponseType.OK:
            break
        mis = mis_e.get_text().strip()
        term = term_e.get_text().strip()
        desc = desc_e.get_text().strip()
        bad = validate_fix_voice_inputs(term, mis)
        if bad:
            err_lbl.set_text(bad)
            continue
        rc, err = register_misheard(store, term, mis, desc)
        if rc != 0:
            err_lbl.set_text(f"登记失败：{err}")
            continue
        notify_and_report(f"已登记语音映射「{mis} → {term}」", on_saved)
        break
    dlg.destroy()
