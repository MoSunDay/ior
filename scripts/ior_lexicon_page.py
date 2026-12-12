"""Pure-function GTK 3「个人词库与词包」management page for `ior-settings` (`06-1`).

Single-sourced with Rust `ior_lexicon_store_*` & `ior_config_store_*` C ABI:
- Inspectable: searchable, tag-filterable table of all supplemented entries + live stats;
- Editable: add, edit in place (incl. renaming `term`), inline enable/pin toggles, delete;
- Real-time effective: every change writes atomically (`0600`) and immediately
  signals `fcitx5` over D-Bus (`ReloadAddonConfig("ior")`) with zero restart;
- Dictionary packs: lists installed `.ior` layers and toggles `[dict].layers` live.
"""

from __future__ import annotations

from typing import Any, Callable, Optional

from ior_lexicon_backend import (
    build_entry_flags,
    format_scope_badges,
    format_size_human,
    lexicon_path,
    lexicon_stats,
    list_entries,
    list_recommendations,
    list_tags,
    notify_live_reload,
    parse_flags_set,
    reload_store,
    remove_entry,
    set_entry_enabled,
    update_entry,
)
from ior_lexicon_dialogs import (
    open_entry_dialog,
    open_fix_voice_modal,
)
from ior_lexicon_io_dialogs import (
    open_export_dialog,
    open_import_dialog,
    open_recommendations_dialog,
)


def format_stats_summary(stats: dict[str, int]) -> str:
    """Formats personal lexicon stats into a compact single-line Chinese banner."""
    return (
        f"共 {stats.get('total', 0)} 条个人词条"
        f" · 已启用 {stats.get('enabled', 0)}"
        f" · 置顶 {stats.get('pinned', 0)}"
        f" · 拼音 {stats.get('pinyin', 0)}"
        f" · 语音识别 {stats.get('voice_asr', 0)}"
        f" · 润色 {stats.get('voice_llm', 0)}"
    )


def toggle_pack_layer(
    current_layers: list[str],
    pack_name: str,
    enabled: bool,
) -> list[str]:
    """Pure update of `[dict].layers` preserving order and keeping at least one pack."""
    out = [layer for layer in current_layers if layer != pack_name]
    if enabled:
        if pack_name == "core.ior":
            out.insert(0, pack_name)
        else:
            out.append(pack_name)
    return out


def build_lexicon_page(
    parent_win: Any,
    config_store: Any,
    lexicon_store: dict[str, Any],
    data_dir: Optional[str],
    set_status: Callable[[str, str], None],
) -> dict[str, Any]:
    """Builds the GTK 3「个人词库与词包」sidebar page (pure factory, no classes)."""
    from gi.repository import Gtk, Pango

    root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    root.set_margin_top(14)
    root.set_margin_bottom(12)
    root.set_margin_start(18)
    root.set_margin_end(18)

    state: dict[str, Any] = {
        "entries": [],
        "selected_term": None,
        "rebuilding_tags": False,
        "rebuilding_packs": False,
    }

    # --- Header & live summary ---
    head = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    title_lbl = Gtk.Label(label="个人词库（拼音输入 + 语音识别 + 润色共享）", xalign=0.0)
    title_lbl.get_style_context().add_class("ior-section-title")
    stats_lbl = Gtk.Label(label="", xalign=1.0)
    stats_lbl.get_style_context().add_class("ior-dim")
    head.pack_start(title_lbl, False, False, 0)
    head.pack_end(stats_lbl, True, True, 0)
    root.pack_start(head, False, False, 0)

    path_lbl = Gtk.Label(
        label=f"词库文件：{lexicon_path(lexicon_store)}（所有增删改自动 0600 原子落盘并实时生效）",
        xalign=0.0,
    )
    path_lbl.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
    path_lbl.set_selectable(True)
    path_lbl.get_style_context().add_class("ior-dim")
    root.pack_start(path_lbl, False, False, 0)

    # --- Filter & action toolbar ---
    bar1 = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    search_entry = Gtk.SearchEntry()
    search_entry.set_placeholder_text("搜索词条 / 拼音 / 语音别名 / 标签 / 说明…")
    search_entry.set_hexpand(True)
    tag_combo = Gtk.ComboBoxText()
    tag_combo.append("", "全部标签")
    tag_combo.set_active_id("")
    bar1.pack_start(search_entry, True, True, 0)
    bar1.pack_start(tag_combo, False, False, 0)
    root.pack_start(bar1, False, False, 0)

    bar2 = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
    add_btn = Gtk.Button(label="＋ 新增词条")
    add_btn.get_style_context().add_class("suggested-action")
    edit_btn = Gtk.Button(label="编辑")
    del_btn = Gtk.Button(label="删除")
    fix_btn = Gtk.Button(label="修正语音易错词")
    rec_btn = Gtk.Button(label="高频词推荐")
    imp_btn = Gtk.Button(label="导入")
    exp_btn = Gtk.Button(label="导出")
    for btn in (add_btn, edit_btn, del_btn, fix_btn, rec_btn):
        bar2.pack_start(btn, False, False, 0)
    bar2.pack_end(exp_btn, False, False, 0)
    bar2.pack_end(imp_btn, False, False, 0)
    root.pack_start(bar2, False, False, 0)

    # --- Entries table ---
    # Columns: enabled, pinned, term, pinyins, aliases, tags, scope, priority, description
    model = Gtk.ListStore(bool, bool, str, str, str, str, str, int, str)
    tree = Gtk.TreeView(model=model)
    tree.set_headers_visible(True)
    tree.set_enable_search(False)

    def _find_entry(term: str) -> Optional[dict[str, Any]]:
        for entry in state["entries"]:
            if entry["term"] == term:
                return entry
        return None

    def _on_toggle_enabled(_renderer: object, path_str: str) -> None:
        it = model.get_iter_from_string(path_str)
        term = model.get_value(it, 2)
        next_val = not bool(model.get_value(it, 0))
        rc, err = set_entry_enabled(lexicon_store, term, next_val)
        if rc != 0:
            set_status(f"切换启用状态失败：{err}", "err")
            return
        reloaded, detail = notify_live_reload()
        refresh_entries()
        verb = "已启用" if next_val else "已停用"
        if reloaded:
            set_status(f"{verb}「{term}」并立即热生效", "ok")
        else:
            set_status(f"{verb}「{term}」（自动同步中 {detail}）", "warn")

    def _on_toggle_pinned(_renderer: object, path_str: str) -> None:
        it = model.get_iter_from_string(path_str)
        term = model.get_value(it, 2)
        entry = _find_entry(term)
        if not entry:
            return
        flags = parse_flags_set(entry["flags"])
        next_pin = "pinned" not in flags
        new_flags = build_entry_flags(
            "enabled" in flags,
            next_pin,
            "always_llm" in flags,
            "pinyin" in flags,
            "voice_asr" in flags,
            "voice_llm" in flags,
        )
        rc, err = update_entry(
            lexicon_store,
            term,
            term,
            entry["pinyins"],
            entry["aliases"],
            entry["tags"],
            entry["description"],
            int(entry["priority"]),
            new_flags,
        )
        if rc != 0:
            set_status(f"切换置顶失败：{err}", "err")
            return
        reloaded, _ = notify_live_reload()
        refresh_entries()
        verb = "已置顶" if next_pin else "已取消置顶"
        set_status(f"{verb}「{term}」并立即生效" if reloaded else f"{verb}「{term}」", "ok" if reloaded else "warn")

    r_en = Gtk.CellRendererToggle()
    r_en.connect("toggled", _on_toggle_enabled)
    tree.append_column(Gtk.TreeViewColumn("启用", r_en, active=0))

    r_pin = Gtk.CellRendererToggle()
    r_pin.connect("toggled", _on_toggle_pinned)
    tree.append_column(Gtk.TreeViewColumn("置顶", r_pin, active=1))

    for col_idx, col_title, min_w, expand in (
        (2, "词条", 95, False),
        (3, "拼音", 110, False),
        (4, "语音别名/误听", 100, False),
        (5, "标签", 70, False),
        (6, "作用域", 66, False),
        (8, "词义说明", 140, True),
    ):
        renderer = Gtk.CellRendererText(ellipsize=Pango.EllipsizeMode.END)
        col = Gtk.TreeViewColumn(col_title, renderer, text=col_idx)
        col.set_resizable(True)
        col.set_min_width(min_w)
        col.set_expand(expand)
        tree.append_column(col)

    scr = Gtk.ScrolledWindow(vexpand=True)
    scr.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
    scr.set_min_content_height(210)
    scr.get_style_context().add_class("ior-prompt-frame")
    scr.add(tree)
    root.pack_start(scr, True, True, 0)

    # --- Installed .ior dictionary packs section ---
    root.pack_start(Gtk.Separator(orientation=Gtk.Orientation.HORIZONTAL), False, False, 2)
    packs_head = Gtk.Label(label="已安装词包（[dict].layers，勾选即刻热重载）", xalign=0.0)
    packs_head.get_style_context().add_class("ior-section-title")
    root.pack_start(packs_head, False, False, 0)

    packs_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
    root.pack_start(packs_box, False, False, 0)

    def _selected_entry() -> Optional[dict[str, Any]]:
        sel = tree.get_selection()
        _, it = sel.get_selected()
        if it is None:
            return None
        return _find_entry(model.get_value(it, 2))

    def _sync_selection_buttons(_sel: object = None) -> None:
        has_sel = _selected_entry() is not None
        edit_btn.set_sensitive(has_sel)
        del_btn.set_sensitive(has_sel)

    def refresh_tags() -> None:
        prev = tag_combo.get_active_id() or ""
        state["rebuilding_tags"] = True
        try:
            tag_combo.remove_all()
            tag_combo.append("", "全部标签")
            tags = list_tags(lexicon_store)
            for tag in tags:
                tag_combo.append(tag, f"#{tag}")
            tag_combo.set_active_id(prev if prev in tags else "")
        finally:
            state["rebuilding_tags"] = False

    def refresh_entries() -> None:
        query = search_entry.get_text().strip()
        tag = tag_combo.get_active_id() or ""
        entries = list_entries(lexicon_store, query=query, tag=tag)
        state["entries"] = entries
        model.clear()
        for entry in entries:
            model.append(
                [
                    bool(entry["enabled"]),
                    bool(entry["pinned"]),
                    str(entry["term"]),
                    str(entry["pinyins"]),
                    str(entry["aliases"]),
                    str(entry["tags"]),
                    format_scope_badges(str(entry["flags"])),
                    int(entry["priority"]),
                    str(entry["description"]),
                ]
            )
        stats_lbl.set_text(format_stats_summary(lexicon_stats(lexicon_store)))
        recs = list_recommendations(lexicon_store, min_freq=3)
        rec_btn.set_label(f"高频词推荐 ({len(recs)})" if recs else "高频词推荐")
        _sync_selection_buttons()

    def refresh_packs() -> None:
        state["rebuilding_packs"] = True
        try:
            for child in packs_box.get_children():
                packs_box.remove(child)
            packs = config_store.available_dict_packs(data_dir=data_dir)
            if not packs:
                packs_box.pack_start(Gtk.Label(label="未发现 .ior 词包（运行 scripts/install-core-dict.sh 安装）", xalign=0.0), False, False, 0)
            for pack in packs:
                name = str(pack["name"])
                size_str = format_size_human(int(pack["size_bytes"]))
                path_str = str(pack["path"]) or "未在数据目录中找到"
                row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                cb = Gtk.CheckButton(label=f"{name}  ({size_str})", active=bool(pack["enabled"]))
                cb.set_tooltip_text(path_str)
                if name == "core.ior":
                    cb.set_tooltip_text(f"基础核心词库：{path_str}")

                def _on_pack_toggled(btn: Any, pname: str = name) -> None:
                    if state["rebuilding_packs"]:
                        return
                    current = config_store.dict_layers()
                    updated = toggle_pack_layer(current, pname, btn.get_active())
                    if not updated:
                        set_status("至少需要保留一个启用的基础词包（如 core.ior）", "warn")
                        refresh_packs()
                        return
                    rc, err = config_store.save_dict_layers(updated)
                    if rc != 0:
                        set_status(f"保存词包配置失败：{err}", "err")
                        refresh_packs()
                        return
                    reloaded, detail = notify_live_reload()
                    if reloaded:
                        set_status(f"已更新词包层 [{', '.join(updated)}] 并立即热重载", "ok")
                    else:
                        set_status(f"已保存词包层（热重载提示：{detail}）", "warn")

                cb.connect("toggled", _on_pack_toggled)
                p_lbl = Gtk.Label(label=path_str, xalign=1.0)
                p_lbl.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
                p_lbl.get_style_context().add_class("ior-dim")
                row.pack_start(cb, False, False, 0)
                row.pack_end(p_lbl, True, True, 0)
                packs_box.pack_start(row, False, False, 0)
            packs_box.show_all()
        finally:
            state["rebuilding_packs"] = False

    def refresh_all(reload_disk: bool = False) -> None:
        if reload_disk:
            reload_store(lexicon_store)
        refresh_tags()
        refresh_entries()
        refresh_packs()

    def _after_mutation(msg: str, level: str) -> None:
        refresh_all(reload_disk=False)
        set_status(msg, level)

    def _do_edit(_w: object = None, *_extra: object) -> None:
        entry = _selected_entry()
        if entry:
            open_entry_dialog(parent_win, lexicon_store, existing=entry, on_saved=_after_mutation)

    def _do_delete(_b: object) -> None:
        entry = _selected_entry()
        if not entry:
            return
        term = str(entry["term"])
        confirm = Gtk.MessageDialog(
            transient_for=parent_win,
            flags=Gtk.DialogFlags.MODAL,
            message_type=Gtk.MessageType.QUESTION,
            buttons=Gtk.ButtonsType.YES_NO,
            text=f"确认从个人词库删除「{term}」？",
        )
        confirm.format_secondary_text("删除后会立即从拼音和语音个人词库移除（可随时重新添加）。")
        ok = confirm.run() == Gtk.ResponseType.YES
        confirm.destroy()
        if not ok:
            return
        rc, err = remove_entry(lexicon_store, term)
        if rc != 0:
            set_status(f"删除失败：{err}", "err")
            return
        reloaded, _ = notify_live_reload()
        refresh_all(reload_disk=False)
        set_status(
            f"已删除「{term}」并立即生效" if reloaded else f"已删除「{term}」（0600 已保存）",
            "ok" if reloaded else "warn",
        )

    search_entry.connect("search-changed", lambda _w: refresh_entries())
    tag_combo.connect("changed", lambda _w: None if state["rebuilding_tags"] else refresh_entries())
    tree.get_selection().connect("changed", _sync_selection_buttons)
    tree.connect("row-activated", _do_edit)
    add_btn.connect("clicked", lambda _b: open_entry_dialog(parent_win, lexicon_store, None, _after_mutation))
    edit_btn.connect("clicked", _do_edit)
    del_btn.connect("clicked", _do_delete)
    fix_btn.connect("clicked", lambda _b: open_fix_voice_modal(parent_win, lexicon_store, _after_mutation))
    rec_btn.connect("clicked", lambda _b: open_recommendations_dialog(parent_win, lexicon_store, _after_mutation))
    imp_btn.connect("clicked", lambda _b: open_import_dialog(parent_win, lexicon_store, _after_mutation))
    exp_btn.connect("clicked", lambda _b: open_export_dialog(parent_win, lexicon_store, set_status))

    refresh_all(reload_disk=False)
    return {"widget": root, "refresh": refresh_all}
