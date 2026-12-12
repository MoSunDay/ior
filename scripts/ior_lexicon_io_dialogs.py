"""Pure-function GTK 3 import/export & recommendation dialogs for `ior-settings`.

Split from `ior_lexicon_dialogs.py` to keep every new module compact (<= 400
lines) and strictly separated by responsibility (no classes).
"""

from __future__ import annotations

import os
from typing import Any, Callable, Optional

from ior_lexicon_backend import (
    export_tsv_text,
    import_text,
    list_recommendations,
    promote_recommendations,
)
from ior_lexicon_dialogs import notify_and_report


def open_import_dialog(
    parent: Any,
    store: dict[str, Any],
    on_imported: Optional[Callable[[str, str], None]] = None,
) -> None:
    """Modal dialog for importing TSV / Rime dict.yaml / plain-text wordlists."""
    from gi.repository import Gtk

    dlg = Gtk.Dialog(
        title="批量导入词表（自动识别 TSV / Rime YAML / 纯文本词单）",
        transient_for=parent,
        flags=Gtk.DialogFlags.MODAL | Gtk.DialogFlags.DESTROY_WITH_PARENT,
    )
    dlg.set_default_size(580, 420)
    dlg.add_button("关闭", Gtk.ResponseType.CANCEL)

    box = dlg.get_content_area()
    box.set_spacing(8)
    box.set_border_width(14)

    top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    pick_btn = Gtk.Button(label="从文件载入…")
    strat_combo = Gtk.ComboBoxText()
    for key, label in (("skip", "冲突跳过"), ("overwrite", "冲突覆盖"), ("boost", "冲突提权")):
        strat_combo.append(key, label)
    strat_combo.set_active_id("skip")
    tag_e = Gtk.Entry(placeholder_text="默认标签（可选）", width_chars=14)
    top.pack_start(pick_btn, False, False, 0)
    top.pack_start(Gtk.Label(label="策略："), False, False, 0)
    top.pack_start(strat_combo, False, False, 0)
    top.pack_start(tag_e, True, True, 0)
    box.pack_start(top, False, False, 0)

    tv = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD_CHAR)
    buf = tv.get_buffer()
    scr = Gtk.ScrolledWindow(vexpand=True)
    scr.set_min_content_height(180)
    scr.add(tv)
    box.pack_start(scr, True, True, 0)

    report_lbl = Gtk.Label(
        label="可粘贴词单（每行一个词）或选择本地文件，先点击「预览」。", xalign=0.0
    )
    report_lbl.set_line_wrap(True)
    box.pack_start(report_lbl, False, False, 0)

    btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    prev_btn = Gtk.Button(label="预览（不写入）")
    go_btn = Gtk.Button(label="确认导入并生效")
    go_btn.get_style_context().add_class("suggested-action")
    btns.pack_end(go_btn, False, False, 0)
    btns.pack_end(prev_btn, False, False, 0)
    box.pack_start(btns, False, False, 0)

    def _raw_text() -> str:
        s, e = buf.get_bounds()
        return buf.get_text(s, e, False)

    def _pick_file(_b: object) -> None:
        fc = Gtk.FileChooserDialog(
            title="选择词表文件",
            transient_for=dlg,
            action=Gtk.FileChooserAction.OPEN,
        )
        fc.add_buttons("取消", Gtk.ResponseType.CANCEL, "打开", Gtk.ResponseType.OK)
        if fc.run() == Gtk.ResponseType.OK and fc.get_filename():
            try:
                with open(fc.get_filename(), "r", encoding="utf-8", errors="replace") as f:
                    buf.set_text(f.read())
                report_lbl.set_text(f"已载入文件：{fc.get_filename()}")
            except OSError as exc:
                report_lbl.set_text(f"读取失败：{exc}")
        fc.destroy()

    def _run_import(dry_run: bool) -> None:
        raw = _raw_text()
        if not raw.strip():
            report_lbl.set_text("请先输入词表内容或载入文件。")
            return
        rep, err = import_text(
            store,
            raw,
            strategy=strat_combo.get_active_id() or "skip",
            default_tag=tag_e.get_text().strip(),
            dry_run=dry_run,
        )
        if err and not rep:
            report_lbl.set_text(f"导入失败：{err}")
            return
        report_lbl.set_text(rep.replace("\t", "  "))
        if not dry_run:
            notify_and_report("批量词表导入完成", on_imported)
            dlg.response(Gtk.ResponseType.OK)

    pick_btn.connect("clicked", _pick_file)
    prev_btn.connect("clicked", lambda _b: _run_import(True))
    go_btn.connect("clicked", lambda _b: _run_import(False))
    dlg.show_all()
    dlg.run()
    dlg.destroy()


def open_export_dialog(
    parent: Any,
    store: dict[str, Any],
    on_status: Optional[Callable[[str, str], None]] = None,
) -> None:
    """Exports the complete personal lexicon TSV to a user-chosen file."""
    from gi.repository import Gtk

    fc = Gtk.FileChooserDialog(
        title="导出个人词库（# ior lexicon v1 TSV）",
        transient_for=parent,
        action=Gtk.FileChooserAction.SAVE,
    )
    fc.set_do_overwrite_confirmation(True)
    fc.set_current_name("ior-lexicon.tsv")
    fc.add_buttons("取消", Gtk.ResponseType.CANCEL, "导出", Gtk.ResponseType.OK)
    if fc.run() == Gtk.ResponseType.OK and fc.get_filename():
        dest = fc.get_filename()
        try:
            text = export_tsv_text(store)
            with open(dest, "w", encoding="utf-8") as f:
                f.write(text)
            os.chmod(dest, 0o600)
            if on_status:
                on_status(f"已导出个人词库到 {dest}", "ok")
        except OSError as exc:
            if on_status:
                on_status(f"导出失败：{exc}", "err")
    fc.destroy()


def open_recommendations_dialog(
    parent: Any,
    store: dict[str, Any],
    on_promoted: Optional[Callable[[str, str], None]] = None,
) -> None:
    """Shows high-frequency self-learned words from `userdb.tsv` for 1-click promotion."""
    from gi.repository import Gtk

    recs = list_recommendations(store, min_freq=3)
    dlg = Gtk.Dialog(
        title="从拼音自学习词库导入语音词表（高频推荐）",
        transient_for=parent,
        flags=Gtk.DialogFlags.MODAL | Gtk.DialogFlags.DESTROY_WITH_PARENT,
    )
    dlg.set_default_size(500, 360)
    dlg.add_button("关闭", Gtk.ResponseType.CANCEL)
    ok_btn = dlg.add_button("导入所选词条（拼音 + 语音）", Gtk.ResponseType.OK)
    ok_btn.get_style_context().add_class("suggested-action")
    ok_btn.set_sensitive(bool(recs))

    box = dlg.get_content_area()
    box.set_spacing(8)
    box.set_border_width(14)

    if not recs:
        box.pack_start(
            Gtk.Label(
                label="暂无待导入的高频自学习词（需在日常输入中累计频次 ≥ 3 且尚未收录）。",
                xalign=0.0,
            ),
            False,
            False,
            0,
        )
        dlg.show_all()
        dlg.run()
        dlg.destroy()
        return

    checks: list[tuple[Any, dict[str, Any]]] = []
    lst = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
    for rec in recs:
        cb = Gtk.CheckButton(
            label=f"{rec['term']}    [{rec['pinyin']}]    频次 {rec['freq']}",
            active=True,
        )
        checks.append((cb, rec))
        lst.pack_start(cb, False, False, 0)
    scr = Gtk.ScrolledWindow(vexpand=True)
    scr.set_min_content_height(200)
    scr.add(lst)
    box.pack_start(scr, True, True, 0)
    dlg.show_all()

    if dlg.run() == Gtk.ResponseType.OK:
        chosen = [rec for cb, rec in checks if cb.get_active()]
        if chosen:
            count, errs = promote_recommendations(store, chosen)
            if errs and on_promoted:
                on_promoted(f"已导入 {count} 条，部分失败：{'; '.join(errs[:2])}", "warn")
            elif count > 0:
                notify_and_report(
                    f"已从自学习词库导入 {count} 条至个人词库（拼音 + 语音）",
                    on_promoted,
                )
    dlg.destroy()
