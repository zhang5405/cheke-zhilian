# -*- coding: utf-8 -*-
"""界面自检（离屏，不弹窗）。日志写到 %TEMP%\\wxgui_selftest.txt"""
import os
import sys
import time
import tempfile
import traceback

LOG = os.path.join(tempfile.gettempdir(), "wxgui_selftest.txt")
_lines = []


def P(*a):
    try:
        _lines.append(" ".join(str(x) for x in a))
        with open(LOG, "w", encoding="utf-8") as f:
            f.write("\n".join(_lines))
    except Exception:
        pass


P("PROBE: script started, python =", sys.version.split()[0])
P("PROBE: cwd =", os.getcwd())
P("PROBE: file =", os.path.abspath(__file__))

try:
    os.environ["QT_QPA_PLATFORM"] = "offscreen"
    HERE = os.path.dirname(os.path.abspath(__file__))
    sys.path.insert(0, HERE)

    from PyQt6.QtWidgets import QApplication
    P("PROBE: PyQt6 imported")
    import main as M
    P("PROBE: main.py imported")

    app = QApplication([])
    w = M.MainWindow()
    w.show()
    app.processEvents()
    P("PROBE: MainWindow built")

    w.bootstrap()
    for _ in range(30):
        app.processEvents()
        time.sleep(0.02)

    P("")
    P("== 启动与列表 ==")
    P("页面索引:", w.stack.currentIndex(), "(1=主界面)")
    P("会话数:", len(w.chats), "| 列表条目:", w.lst.count())
    P("计数标签:", w.lbl_count.text())
    P("顶部摘要:", w.lbl_sum.text())
    P("自动选中:", w.cur["name"] if w.cur else None)
    P("标题行:", w.lbl_title.text(), "|", w.lbl_meta.text())
    P("预览 HTML:", len(w.preview.toHtml()), "字符")
    P("导出按钮:", w.btn_md.isEnabled(), w.btn_html.isEnabled(), w.btn_both.isEnabled())

    P("")
    P("== 搜索 ==")
    kws = ["销售", "京东"]
    if w.chats:
        kws.insert(0, w.chats[0]["name"][:3])
    for kw in kws:
        w.ed_search.setText(kw)
        app.processEvents()
        P("  '%s' -> %d 条" % (kw, w.lst.count()))
    w.ed_search.setText("")
    app.processEvents()

    P("")
    P("== 筛选 ==")
    for idx, label in ((2, "仅群聊"), (1, "仅单聊"), (0, "全部")):
        w.cb_kind.setCurrentIndex(idx)
        app.processEvents()
        P("  %s -> %d 条" % (label, w.lst.count()))
    w.cb_empty.setChecked(True)
    app.processEvents()
    P("  含无记录联系人 -> %d 条" % w.lst.count())
    w.cb_empty.setChecked(False)
    app.processEvents()

    P("")
    P("== 预览（群聊）==")
    for i in range(w.lst.count()):
        c = w.lst.item(i).data(256)
        if c["kind"] == "group" and c["count"] > 600:
            w.lst.setCurrentRow(i)
            app.processEvents()
            P("  选中:", c["name"][:20])
            P("  标题行:", w.lbl_meta.text())
            P("  预览 HTML:", len(w.preview.toHtml()), "字符")
            break

    OUT = os.path.join(tempfile.gettempdir(), "wxgui_export")
    os.makedirs(OUT, exist_ok=True)
    P("")
    P("== 导出链路 ==")
    r = w.vault.export(w.cur, fmt=("md", "html"), out_dir=OUT)
    P("  群聊 %d 条（我 %d / 对方 %d），活跃 %d 天" % (r["count"], r["mine"], r["theirs"], r["days"]))
    for k, p in r["paths"].items():
        P("    %-4s %9s B  %s" % (k, format(os.path.getsize(p), ","), os.path.basename(p)))

    w.ed_search.setText(kws[0])
    app.processEvents()
    w.lst.setCurrentRow(0)
    app.processEvents()
    r2 = w.vault.export(w.cur, fmt=("md",), out_dir=OUT)
    P("  单聊 %d 条 -> %s" % (r2["count"], os.path.basename(list(r2["paths"].values())[0])))

    w.ed_search.setText("")
    app.processEvents()
    w.cb_kind.setCurrentIndex(2)
    app.processEvents()
    w.lst.setCurrentRow(2)
    app.processEvents()
    P("  切换筛选后选中:", w.cur["name"][:16], "| 导出按钮:", w.btn_both.isEnabled())

    P("")
    P("SELFTEST_OK")
except Exception:
    P("")
    P("SELFTEST_FAIL")
    P(traceback.format_exc())

P("PROBE: script finished")
