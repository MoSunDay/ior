"""Lightweight GTK 3 quick-add personal-lexicon popup (`ior-settings --quick-add`).

Pre-fills short clipboard/selection text, runs real-time offline pinyin
annotation via `ior_lexicon_backend`, lets the user optionally add aliases /
tags / description, and saves atomically (`0600`) + signals fcitx5 live reload
on Enter (Esc cancels). Written with pure functions (no classes).
"""

from __future__ import annotations

from typing import Optional

from ior_lexicon_backend import (
    annotate_term,
    close_lexicon_store,
    notify_live_reload,
    open_lexicon_store,
    register_misheard,
    upsert_entry,
)


def extract_clipboard_term(raw: Optional[str]) -> str:
    """Returns a short single-line term suitable for quick-add prefill."""
    if not raw:
        return ""
    cleaned = raw.strip().strip("\"'`「」『』《》【】")
    if not cleaned or "\n" in cleaned or "\r" in cleaned or len(cleaned) > 32:
        return ""
    return cleaned


def build_flags_csv(pinned: bool, always_llm: bool) -> str:
    flags = ["enabled", "pinyin", "voice_asr", "voice_llm"]
    if pinned:
        flags.insert(1, "pinned")
    if always_llm:
        flags.append("always_llm")
    return ",".join(flags)


def normalize_pipe_field(raw: str) -> str:
    parts = [p.strip() for p in raw.replace("，", ",").replace("｜", "|").replace(",", "|").split("|")]
    return "|".join(p for p in parts if p)


def validate_fix_voice_inputs(term: str, misheard: str) -> Optional[str]:
    """Validates inputs for the quick voice-misrecognition correction dialog."""
    clean_term = term.strip()
    clean_misheard = " ".join(misheard.split())
    if not clean_misheard:
        return "请输入刚才听错的字或词"
    if not clean_term:
        return "请输入你实际想说的标准词"
    if clean_misheard == clean_term:
        return "听错的词与标准词相同，无需登记映射"
    return None


def _read_clipboard_candidate() -> str:
    import gi

    gi.require_version("Gdk", "3.0")
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gdk, Gtk

    for atom in (Gdk.SELECTION_PRIMARY, Gdk.SELECTION_CLIPBOARD):
        cb = Gtk.Clipboard.get(atom)
        text = cb.wait_for_text()
        term = extract_clipboard_term(text)
        if term:
            return term
    return ""


def run_quick_add(
    data_dir: Optional[str] = None,
    initial_term: Optional[str] = None,
    lib_path: Optional[str] = None,
) -> int:
    """Shows the compact quick-add dialog and blocks until saved or dismissed."""
    import gi

    gi.require_version("Gdk", "3.0")
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gdk, Gtk

    store = open_lexicon_store(data_dir=data_dir, lib_path=lib_path)
    state = {"pinyin_dirty": False, "rc": 0}

    win = Gtk.Window(title="快速录入个人词库 · ior")
    win.set_default_size(460, 260)
    win.set_position(Gtk.WindowPosition.CENTER)
    win.set_keep_above(True)
    win.set_border_width(14)

    root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    win.add(root)

    header = Gtk.Label(label="录入常用词（拼音输入 + 语音识别/润色立即生效）")
    header.set_xalign(0.0)
    root.pack_start(header, False, False, 0)

    grid = Gtk.Grid(row_spacing=8, column_spacing=10)
    root.pack_start(grid, True, True, 0)

    term_entry = Gtk.Entry()
    term_entry.set_hexpand(True)
    term_entry.set_placeholder_text("如：仙盟问道 / Opencoder / Qwen3-ASR")
    pinyin_entry = Gtk.Entry()
    pinyin_entry.set_hexpand(True)
    pinyin_entry.set_placeholder_text("自动注音（多读音用 | 分隔，可手改）")
    alt_label = Gtk.Label(label="")
    alt_label.set_xalign(0.0)
    alias_entry = Gtk.Entry()
    alias_entry.set_hexpand(True)
    alias_entry.set_placeholder_text("可选：语音易错音/别名（逗号或 | 分隔）")
    tag_entry = Gtk.Entry()
    tag_entry.set_hexpand(True)
    tag_entry.set_placeholder_text("可选：标签，如 AI,项目")
    desc_entry = Gtk.Entry()
    desc_entry.set_hexpand(True)
    desc_entry.set_placeholder_text("可选：一句话词义说明（供语音润色理解）")

    for row_idx, (label, widget) in enumerate(
        [
            ("词条", term_entry),
            ("拼音", pinyin_entry),
            ("别名/误听", alias_entry),
            ("标签", tag_entry),
            ("词义说明", desc_entry),
        ]
    ):
        lbl = Gtk.Label(label=label)
        lbl.set_xalign(1.0)
        grid.attach(lbl, 0, row_idx, 1, 1)
        grid.attach(widget, 1, row_idx, 1, 1)

    root.pack_start(alt_label, False, False, 0)

    opts_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
    pin_check = Gtk.CheckButton(label="置顶优先（免衰减）")
    pin_check.set_active(True)
    llm_check = Gtk.CheckButton(label="常驻语音润色上下文")
    opts_row.pack_start(pin_check, False, False, 0)
    opts_row.pack_start(llm_check, False, False, 0)
    root.pack_start(opts_row, False, False, 0)

    status_lbl = Gtk.Label(label="Enter 保存并实时生效 · Esc 取消")
    status_lbl.set_xalign(0.0)
    root.pack_start(status_lbl, False, False, 0)

    btn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    cancel_btn = Gtk.Button(label="取消 (Esc)")
    save_btn = Gtk.Button(label="保存并立即生效 (Enter)")
    save_btn.get_style_context().add_class("suggested-action")
    btn_row.pack_end(save_btn, False, False, 0)
    btn_row.pack_end(cancel_btn, False, False, 0)
    root.pack_start(btn_row, False, False, 0)

    def refresh_annotation(_widget: object = None) -> None:
        term = term_entry.get_text().strip()
        if not term:
            alt_label.set_text("")
            return
        cands, err = annotate_term(store, term)
        if not state["pinyin_dirty"] and cands:
            pinyin_entry.set_text(cands[0])
        if len(cands) > 1:
            alt_label.set_text("多音字候选：" + " | ".join(cands[1:]))
        elif err:
            alt_label.set_text(f"注音提示：{err}")
        else:
            alt_label.set_text("")

    def on_pinyin_key(_w: object, _ev: object) -> bool:
        state["pinyin_dirty"] = True
        return False

    def do_save(_widget: object = None) -> None:
        term = term_entry.get_text().strip()
        if not term:
            status_lbl.set_text("请输入要录入的词条")
            return
        pinyins = normalize_pipe_field(pinyin_entry.get_text())
        aliases = normalize_pipe_field(alias_entry.get_text())
        tags = normalize_pipe_field(tag_entry.get_text())
        desc = desc_entry.get_text().strip()
        flags = build_flags_csv(pin_check.get_active(), llm_check.get_active())
        rc, err = upsert_entry(store, term, pinyins, aliases, tags, desc, 100, flags)
        if rc != 0:
            status_lbl.set_text(f"保存失败：{err}")
            return
        notify_live_reload()
        win.destroy()

    def on_key_press(_w: object, ev: Gdk.EventKey) -> bool:
        if ev.keyval == Gdk.KEY_Escape:
            win.destroy()
            return True
        return False

    term_entry.connect("changed", refresh_annotation)
    pinyin_entry.connect("key-press-event", on_pinyin_key)
    for entry in (term_entry, pinyin_entry, alias_entry, tag_entry, desc_entry):
        entry.connect("activate", do_save)
    save_btn.connect("clicked", do_save)
    cancel_btn.connect("clicked", lambda _b: win.destroy())
    win.connect("key-press-event", on_key_press)
    win.connect("destroy", lambda _w: Gtk.main_quit())

    prefill = extract_clipboard_term(initial_term) if initial_term is not None else _read_clipboard_candidate()
    if prefill:
        term_entry.set_text(prefill)
        refresh_annotation()

    win.show_all()
    term_entry.grab_focus()
    try:
        Gtk.main()
    finally:
        close_lexicon_store(store)
    return state["rc"]


def run_fix_voice(
    data_dir: Optional[str] = None,
    initial_misheard: Optional[str] = None,
    initial_term: Optional[str] = None,
    last_text: Optional[str] = None,
    lib_path: Optional[str] = None,
) -> int:
    """Shows the lightweight voice-misrecognition feedback dialog (pure functions)."""
    import gi

    gi.require_version("Gdk", "3.0")
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gdk, Gtk

    store = open_lexicon_store(data_dir=data_dir, lib_path=lib_path)
    state = {"rc": 0}

    win = Gtk.Window(title="快速修正语音易错词 · ior")
    win.set_default_size(460, 230)
    win.set_position(Gtk.WindowPosition.CENTER)
    win.set_keep_above(True)
    win.set_border_width(14)

    root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    win.add(root)

    header = Gtk.Label(
        label="登记「误听词 → 标准词」映射（仅保存词条映射，绝不保存语音记录）"
    )
    header.set_xalign(0.0)
    header.set_line_wrap(True)
    root.pack_start(header, False, False, 0)

    if last_text and last_text.strip():
        ref_lbl = Gtk.Label(label=f"上一句参考（仅内存）：{last_text.strip()}")
        ref_lbl.set_xalign(0.0)
        ref_lbl.set_selectable(True)
        ref_lbl.set_line_wrap(True)
        root.pack_start(ref_lbl, False, False, 0)

    grid = Gtk.Grid(row_spacing=8, column_spacing=10)
    root.pack_start(grid, True, True, 0)

    misheard_entry = Gtk.Entry()
    misheard_entry.set_hexpand(True)
    misheard_entry.set_placeholder_text("例如：欧鹏扣德 / 先蒙问道")
    term_entry = Gtk.Entry()
    term_entry.set_hexpand(True)
    term_entry.set_placeholder_text("例如：Opencoder / 仙盟问道")
    desc_entry = Gtk.Entry()
    desc_entry.set_hexpand(True)
    desc_entry.set_placeholder_text("可选：一句话词义说明（帮 LLM 润色理解语境）")

    for row_idx, (label, widget) in enumerate(
        [
            ("刚才听错的字", misheard_entry),
            ("我实际想说的词", term_entry),
            ("词义说明（可选）", desc_entry),
        ]
    ):
        lbl = Gtk.Label(label=label)
        lbl.set_xalign(1.0)
        grid.attach(lbl, 0, row_idx, 1, 1)
        grid.attach(widget, 1, row_idx, 1, 1)

    hint_lbl = Gtk.Label(label="Enter 保存并立即热生效（拼音 + 语音识别 + 润色）· Esc 取消")
    hint_lbl.set_xalign(0.0)
    root.pack_start(hint_lbl, False, False, 0)

    btn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    cancel_btn = Gtk.Button(label="取消 (Esc)")
    save_btn = Gtk.Button(label="登记并立即生效 (Enter)")
    save_btn.get_style_context().add_class("suggested-action")
    btn_row.pack_end(save_btn, False, False, 0)
    btn_row.pack_end(cancel_btn, False, False, 0)
    root.pack_start(btn_row, False, False, 0)

    def do_save(_widget: object = None) -> None:
        misheard = misheard_entry.get_text().strip()
        term = term_entry.get_text().strip()
        desc = desc_entry.get_text().strip()
        err = validate_fix_voice_inputs(term, misheard)
        if err:
            hint_lbl.set_text(err)
            return
        rc, save_err = register_misheard(store, term, misheard, desc)
        if rc != 0:
            hint_lbl.set_text(f"保存失败：{save_err}")
            return
        notify_live_reload()
        win.destroy()

    def on_key_press(_w: object, ev: Gdk.EventKey) -> bool:
        if ev.keyval == Gdk.KEY_Escape:
            win.destroy()
            return True
        return False

    for entry in (misheard_entry, term_entry, desc_entry):
        entry.connect("activate", do_save)
    save_btn.connect("clicked", do_save)
    cancel_btn.connect("clicked", lambda _b: win.destroy())
    win.connect("key-press-event", on_key_press)
    win.connect("destroy", lambda _w: Gtk.main_quit())

    if initial_misheard:
        misheard_entry.set_text(initial_misheard.strip())
    if initial_term:
        term_entry.set_text(initial_term.strip())

    win.show_all()
    (term_entry if initial_misheard else misheard_entry).grab_focus()
    try:
        Gtk.main()
    finally:
        close_lexicon_store(store)
    return state["rc"]
