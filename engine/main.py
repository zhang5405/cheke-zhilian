# -*- coding: utf-8 -*-
"""
微信记录导出 —— 图形界面

启动后自动扫描本机微信数据，列出全部联系人与群聊，支持搜索、预览、一键导出。
"""
import os
import sys
import time
import datetime

from PyQt6.QtCore import Qt, QThread, pyqtSignal, QTimer, QSize, QUrl, QRect
from PyQt6.QtGui import QColor, QFont, QPainter, QDesktopServices, QFontMetrics
from PyQt6.QtWidgets import (
    QApplication, QMainWindow, QWidget, QVBoxLayout, QHBoxLayout, QLabel,
    QLineEdit, QListWidget, QListWidgetItem, QPushButton, QComboBox, QCheckBox,
    QSplitter, QTextBrowser, QStackedWidget, QStyledItemDelegate, QStyle,
    QMessageBox, QFileDialog, QFrame, QProgressBar, QStatusBar,
)

import vault_core as C

APP_NAME = "微信记录导出"


# ---------------------------------------------------------------- 列表绘制
class ChatDelegate(QStyledItemDelegate):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.f_name = QFont("Microsoft YaHei UI", 10)
        self.f_name_b = QFont("Microsoft YaHei UI", 10)
        self.f_name_b.setBold(True)
        self.f_sub = QFont("Microsoft YaHei UI", 8)
        self.f_cnt = QFont("Microsoft YaHei UI", 9)
        self.fm_name = QFontMetrics(self.f_name)
        self.fm_name_b = QFontMetrics(self.f_name_b)
        self.fm_sub = QFontMetrics(self.f_sub)
        self.fm_cnt = QFontMetrics(self.f_cnt)

    def sizeHint(self, option, index):
        return QSize(140, 56)

    def paint(self, painter: QPainter, option, index):
        painter.save()
        try:
            self._paint(painter, option, index)
        except Exception:
            pass
        finally:
            painter.restore()

    def _paint(self, painter: QPainter, option, index):
        data = index.data(Qt.ItemDataRole.UserRole)
        if not isinstance(data, dict):
            return
        r = option.rect
        if r.width() <= 0 or r.height() <= 0:
            return
        sel = bool(option.state & QStyle.StateFlag.State_Selected)
        hov = bool(option.state & QStyle.StateFlag.State_MouseOver)

        if sel:
            painter.fillRect(r, QColor("#e3f0e8"))
        elif hov:
            painter.fillRect(r, QColor("#f1f3f0"))

        is_group = data.get("kind") == "group"
        accent = QColor("#2f7a52") if is_group else QColor("#3a72a8")
        if sel:
            painter.fillRect(QRect(r.x(), r.y(), 3, r.height()), accent)
        else:
            soft = QColor(accent)
            soft.setAlpha(90)
            painter.fillRect(QRect(r.x(), r.y() + 12, 3, max(0, r.height() - 24)), soft)

        f_name = self.f_name_b if sel else self.f_name
        fm = self.fm_name_b if sel else self.fm_name
        tag = "群" if is_group else "人"
        painter.setFont(f_name)
        painter.setPen(QColor("#14201a") if sel else QColor("#1b1f1c"))
        painter.drawText(r.x() + 14, r.y() + 23,
                         fm.elidedText("[%s] %s" % (tag, data.get("name", "")),
                                       Qt.TextElideMode.ElideRight, max(40, r.width() - 110)))

        cnt = int(data.get("count") or 0)
        last = C.fmt_ts(data["last"], "%m-%d %H:%M") if data.get("last") else "无记录"
        sub = ("%d 条 · 最后 %s" % (cnt, last)) if cnt else "没有聊天记录"
        painter.setFont(self.f_sub)
        painter.setPen(QColor("#6c7a71"))
        painter.drawText(r.x() + 14, r.y() + 43,
                         self.fm_sub.elidedText(sub, Qt.TextElideMode.ElideRight,
                                                max(40, r.width() - 30)))

        if cnt:
            painter.setFont(self.f_cnt)
            painter.setPen(QColor("#8a9490"))
            flags = int(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            painter.drawText(QRect(r.right() - 74, r.y(), 64, r.height()), flags, str(cnt))


# ---------------------------------------------------------------- 后台任务
class RefreshWorker(QThread):
    progress = pyqtSignal(str, int, int)
    logline = pyqtSignal(str)
    done = pyqtSignal(bool, str)

    def run(self):
        try:
            res = C.refresh(progress=lambda t, d, tot: self.progress.emit(t, d, tot),
                            log=lambda m: self.logline.emit(m))
        except Exception as e:
            res = {"ok": False, "error": "%s: %s" % (type(e).__name__, e)}
        self.done.emit(bool(res.get("ok")), res.get("error", "") or "")


FMTS = [
    ("Markdown（.md）", ("md",)),
    ("Word（.docx）", ("docx",)),
    ("纯文本（.txt）", ("txt",)),
    ("Word + 纯文本", ("docx", "txt")),
    ("网页（.html）", ("html",)),
    ("Markdown + 网页", ("md", "html")),
]


class ExportWorker(QThread):
    """一个会话一个文件；多个会话时自动建带时间戳的子目录。"""
    done = pyqtSignal(bool, str, object)
    progress = pyqtSignal(int, int, str)

    def __init__(self, vault, chats, fmts, out_dir):
        super().__init__()
        self.vault, self.chats, self.fmts, self.out_dir = vault, chats, fmts, out_dir

    def run(self):
        try:
            if len(self.chats) == 1:
                c = self.chats[0]
                r = self.vault.export(c, fmt=self.fmts, out_dir=self.out_dir)
                self.progress.emit(1, 1, c["name"])
                res = {"ok": True, "dir": self.out_dir,
                       "files": list(r["paths"].values()), "failed": [],
                       "total": 1, "messages": r["count"], "skipped": [],
                       "single": True, "detail": r, "names": [c["name"]]}
            else:
                res = self.vault.export_many(
                    self.chats, fmt=self.fmts, out_dir=self.out_dir,
                    progress=lambda i, n, c, ok, msg: self.progress.emit(i, n, c["name"]))
                res["single"] = False
                res["names"] = [c["name"] for c in self.chats]
            self.done.emit(True, "", res)
        except Exception as e:
            self.done.emit(False, "%s: %s" % (type(e).__name__, e), None)
        finally:
            # 本线程的连接到此为止（下次导出是新线程，会自己再开一个）。
            # 不主动收尾的话，导出几次就攒几个连接。
            try:
                self.vault.release_thread_conn()
            except Exception:
                pass


# ---------------------------------------------------------------- 主窗口
QSS = """
QMainWindow, QWidget#root { background: #f7f8f6; }
QLabel { color: #1b1f1c; font-family: "Microsoft YaHei UI","Microsoft YaHei"; }
QLabel#h1 { font-size: 15px; font-weight: 600; }
QLabel#h2 { font-size: 17px; font-weight: 600; }
QLabel#sub, QLabel#hint { color: #6c7a71; font-size: 12px; }
QLineEdit {
  background: #ffffff; border: 1px solid #dfe4df; border-radius: 8px;
  padding: 8px 11px; font-size: 13px; color: #1b1f1c;
}
QLineEdit:focus { border: 1px solid #2f7a52; }
QComboBox {
  background: #ffffff; border: 1px solid #dfe4df; border-radius: 8px;
  padding: 6px 10px; font-size: 12.5px; color: #1b1f1c; min-height: 20px;
}
QComboBox::drop-down { border: none; width: 20px; }
QComboBox QAbstractItemView {
  background: #fff; border: 1px solid #dfe4df; selection-background-color: #e3f0e8;
  selection-color: #1b1f1c; outline: none;
}
QPushButton {
  background: #ffffff; border: 1px solid #dfe4df; border-radius: 8px;
  padding: 8px 15px; font-size: 13px; color: #26302a;
}
QPushButton:hover { background: #f2f5f2; border-color: #c9d3cb; }
QPushButton:pressed { background: #e9ede9; }
QPushButton:disabled { color: #a9b2ac; background: #f4f5f3; border-color: #e8ebe8; }
QPushButton#primary {
  background: #2f7a52; border: 1px solid #2f7a52; color: #ffffff; font-weight: 600;
}
QPushButton#primary:hover { background: #296a47; }
QPushButton#primary:disabled { background: #b9cbc0; border-color: #b9cbc0; color: #f2f5f2; }
QListWidget {
  background: #ffffff; border: 1px solid #e6eae6; border-radius: 10px;
  outline: none; padding: 4px;
}
QTextBrowser {
  background: #fbfcfb; border: 1px solid #e6eae6; border-radius: 10px;
  font-size: 13px; color: #1b1f1c;
}
QCheckBox { font-size: 12.5px; color: #4a554e; spacing: 6px; }
QPushButton#mini {
  padding: 4px 11px; font-size: 12px; border-radius: 7px; color: #46524b;
  background: #fbfcfb;
}
QPushButton#mini:hover { background: #eef2ee; }
QProgressBar {
  border: none; background: #e9ede9; border-radius: 4px; height: 6px;
  text-align: center; color: transparent;
}
QProgressBar::chunk { background: #2f7a52; border-radius: 4px; }
QStatusBar { background: #f1f3f0; color: #5d6b60; font-size: 12px; }
QSplitter::handle { background: transparent; width: 10px; }
"""


class MainWindow(QMainWindow):
    def __init__(self, auto=True):
        super().__init__()
        self.setWindowTitle(APP_NAME)
        self.resize(1140, 750)
        self.setStyleSheet(QSS)
        self.cfg = C.load_config()
        self.vault = None
        self.chats = []
        self.filtered = []
        self.cur = None
        self.busy = False
        self.export_locked = False
        self._count_text = ""
        # 自检时置 WXGUI_SILENT=1：导出结束不弹模态框（弹了自检就卡死在这儿），
        # 结果同时留在 self.last_export 里供断言用。
        self.silent = bool(os.environ.get("WXGUI_SILENT"))
        self.last_export = None
        self._build()
        # auto=False：自检时用。那个 150ms 的定时器会在自检中途重建列表，
        # 把刚选好的多选状态清掉，导致自检读到假结果。
        if auto:
            QTimer.singleShot(150, self.bootstrap)

    # ------------------------------------------------------------ 界面
    def _build(self):
        root = QWidget(objectName="root")
        self.setCentralWidget(root)
        v = QVBoxLayout(root)
        v.setContentsMargins(0, 0, 0, 0)
        v.setSpacing(0)

        bar = QWidget()
        bar.setFixedHeight(58)
        hb = QHBoxLayout(bar)
        hb.setContentsMargins(20, 0, 20, 0)
        hb.setSpacing(10)
        t = QLabel("微信记录导出", objectName="h1")
        hb.addWidget(t)
        self.lbl_sum = QLabel("", objectName="sub")
        hb.addWidget(self.lbl_sum)
        hb.addStretch(1)
        self.btn_refresh = QPushButton("更新数据")
        self.btn_refresh.clicked.connect(self.on_refresh)
        hb.addWidget(self.btn_refresh)
        self.btn_dir = QPushButton("导出目录…")
        self.btn_dir.setToolTip("选择导出位置（会自动记住），选完直接打开")
        self.btn_dir.clicked.connect(self.on_open_dir)
        hb.addWidget(self.btn_dir)
        v.addWidget(bar)

        line = QFrame()
        line.setFrameShape(QFrame.Shape.HLine)
        line.setStyleSheet("color:#e6eae6;")
        line.setFixedHeight(1)
        v.addWidget(line)

        self.stack = QStackedWidget()
        v.addWidget(self.stack, 1)
        self.stack.addWidget(self._page_guide())
        self.stack.addWidget(self._page_main())

        self.pbar = QProgressBar()
        self.pbar.setFixedHeight(6)
        self.pbar.setVisible(False)
        v.addWidget(self.pbar)

        self.status = QStatusBar()
        self.setStatusBar(self.status)

    def _page_guide(self):
        w = QWidget()
        lay = QVBoxLayout(w)
        lay.setContentsMargins(60, 0, 60, 0)
        lay.addStretch(1)
        box = QWidget()
        bl = QVBoxLayout(box)
        bl.setSpacing(12)
        tt = QLabel("第一次使用，需要先读取本机微信数据", objectName="h2")
        tt.setAlignment(Qt.AlignmentFlag.AlignCenter)
        bl.addWidget(tt)
        desc = QLabel(
            "点击下面的按钮，程序会自动完成三件事：\n\n"
            "   1.  读取微信数据库密钥（只读扫描，不改动微信任何数据）\n"
            "   2.  解密本机聊天记录数据库\n"
            "   3.  建立本地索引，之后就能搜索和导出了\n\n"
            "⚠  运行期间请保持微信登录并处于运行状态\n"
            "⚠  若提示取不到密钥，关掉程序后右键「以管理员身份运行」再试\n"
            "⚠  整个过程约需 10 秒到 1 分钟，取决于数据量\n"
            "⚠  只支持微信 4.x；全程不联网、不上传，数据只留在本机")
        desc.setObjectName("sub")
        desc.setAlignment(Qt.AlignmentFlag.AlignLeft)
        desc.setWordWrap(True)
        bl.addWidget(desc)
        self.btn_scan = QPushButton("开始扫描", objectName="primary")
        self.btn_scan.setFixedHeight(42)
        self.btn_scan.clicked.connect(self.on_refresh)
        bl.addWidget(self.btn_scan)
        self.lbl_scan = QLabel("", objectName="hint")
        self.lbl_scan.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.lbl_scan.setWordWrap(True)
        bl.addWidget(self.lbl_scan)
        lay.addWidget(box)
        lay.addStretch(1)
        return w

    def _page_main(self):
        w = QWidget()
        lay = QVBoxLayout(w)
        lay.setContentsMargins(16, 12, 16, 12)

        sp = QSplitter(Qt.Orientation.Horizontal)
        sp.setChildrenCollapsible(False)

        left = QWidget()
        lv = QVBoxLayout(left)
        lv.setContentsMargins(0, 0, 0, 0)
        lv.setSpacing(8)
        self.ed_search = QLineEdit()
        self.ed_search.setPlaceholderText("搜索联系人 / 群名 / 微信号…")
        self.ed_search.textChanged.connect(self.apply_filter)
        lv.addWidget(self.ed_search)
        row = QHBoxLayout()
        row.setSpacing(8)
        self.cb_kind = QComboBox()
        self.cb_kind.addItems(["全部", "只看单聊", "只看群聊"])
        self.cb_kind.currentIndexChanged.connect(self.apply_filter)
        row.addWidget(self.cb_kind)
        self.cb_empty = QCheckBox("含无记录联系人")
        self.cb_empty.stateChanged.connect(self.reload_list)
        row.addWidget(self.cb_empty)
        row.addStretch(1)
        lv.addLayout(row)
        self.lst = QListWidget()
        self.lst.setItemDelegate(ChatDelegate(self.lst))
        self.lst.setMouseTracking(True)
        self.lst.setSelectionMode(QListWidget.SelectionMode.ExtendedSelection)
        self.lst.currentItemChanged.connect(self.on_select)
        self.lst.itemSelectionChanged.connect(self.on_selection_changed)
        self.lst.itemDoubleClicked.connect(lambda _i: self.do_export())
        lv.addWidget(self.lst, 1)

        selbar = QHBoxLayout()
        selbar.setSpacing(6)
        self.btn_all = QPushButton("全选", objectName="mini")
        self.btn_all.clicked.connect(lambda: self.select_scope("all"))
        self.btn_all_one = QPushButton("全选单聊", objectName="mini")
        self.btn_all_one.clicked.connect(lambda: self.select_scope("contact"))
        self.btn_all_group = QPushButton("全选群聊", objectName="mini")
        self.btn_all_group.clicked.connect(lambda: self.select_scope("group"))
        self.btn_none = QPushButton("取消选择", objectName="mini")
        self.btn_none.clicked.connect(self.lst.clearSelection)
        for b in (self.btn_all, self.btn_all_one, self.btn_all_group):
            selbar.addWidget(b)
        selbar.addStretch(1)
        selbar.addWidget(self.btn_none)
        lv.addLayout(selbar)

        self.lbl_count = QLabel("", objectName="hint")
        lv.addWidget(self.lbl_count)
        sp.addWidget(left)

        right = QWidget()
        rv = QVBoxLayout(right)
        rv.setContentsMargins(0, 0, 0, 0)
        rv.setSpacing(8)
        self.lbl_title = QLabel("", objectName="h2")
        rv.addWidget(self.lbl_title)
        self.lbl_meta = QLabel("", objectName="sub")
        rv.addWidget(self.lbl_meta)
        self.preview = QTextBrowser()
        self.preview.setOpenExternalLinks(False)
        rv.addWidget(self.preview, 1)
        btns = QHBoxLayout()
        btns.setSpacing(8)
        btns.addWidget(QLabel("导出格式", objectName="sub"))
        self.cb_fmt = QComboBox()
        self.cb_fmt.addItems([f[0] for f in FMTS])
        self.cb_fmt.setMinimumWidth(158)
        self.cb_fmt.setToolTip("选一次就会记住，下次自动用这个格式")
        saved = [x for x in (self.cfg.get("export_fmt") or "").split(",") if x]
        for i, (_label, f) in enumerate(FMTS):
            if list(f) == saved:
                self.cb_fmt.setCurrentIndex(i)
                break
        btns.addWidget(self.cb_fmt)
        btns.addStretch(1)
        self.btn_export = QPushButton("导出选中", objectName="primary")
        self.btn_export.setFixedHeight(36)
        self.btn_export.setMinimumWidth(150)
        self.btn_export.clicked.connect(self.do_export)
        self.btn_export.setEnabled(False)
        btns.addWidget(self.btn_export)
        rv.addLayout(btns)
        sp.addWidget(right)

        sp.setStretchFactor(0, 0)
        sp.setStretchFactor(1, 1)
        sp.setSizes([380, 720])
        lay.addWidget(sp)
        return w

    # ------------------------------------------------------------ 启动
    def bootstrap(self):
        st = C.snapshot_state()
        if st["ready"]:
            self.load_vault()
        else:
            self.stack.setCurrentIndex(0)
            self.lbl_scan.setText(st.get("reason", ""))

    def load_vault(self):
        try:
            self.vault = C.Vault()
            self.stack.setCurrentIndex(1)
            self.reload_list()
            self.status.showMessage("已就绪")
        except Exception as e:
            self.guide_error("加载本地数据失败：%s" % e)

    def guide_error(self, msg):
        self.stack.setCurrentIndex(0)
        self.lbl_scan.setText(msg)

    # ------------------------------------------------------------ 列表
    def reload_list(self):
        if not self.vault:
            return
        try:
            self.chats = self.vault.list_chats(include_empty=self.cb_empty.isChecked())
        except Exception as e:
            QMessageBox.critical(self, APP_NAME, "读取会话列表失败：\n%s" % e)
            return
        self.apply_filter()
        st = C.snapshot_state()
        try:
            acct = self.vault.me
        except Exception:
            acct = st.get("account", "-")
        self.lbl_sum.setText("  ·  账号 %s  ·  数据更新于 %s" % (
            acct, C.fmt_ts(st.get("mtime", 0), "%Y-%m-%d %H:%M")))

    def apply_filter(self):
        kw = self.ed_search.text().strip().lower()
        kind = self.cb_kind.currentIndex()
        out = []
        for c in self.chats:
            if kind == 1 and c["kind"] != "contact":
                continue
            if kind == 2 and c["kind"] != "group":
                continue
            if kw and kw not in c["name"].lower() and kw not in c["username"].lower():
                continue
            out.append(c)
        self.filtered = out
        self.lst.clear()
        for c in out:
            it = QListWidgetItem()
            it.setData(Qt.ItemDataRole.UserRole, c)
            it.setToolTip("%s\n%s\n%d 条消息" % (c["name"], c["username"], c["count"]))
            self.lst.addItem(it)
        n_group = sum(1 for c in out if c["kind"] == "group")
        self._count_text = "共 %d 个（群聊 %d / 单聊 %d）" % (len(out), n_group, len(out) - n_group)
        self.lbl_count.setText(self._count_text)
        if out:
            self.lst.setCurrentRow(0)
        else:
            self.cur = None
            self.preview.setHtml("<p style='color:#8a9490;padding:20px'>没有匹配的会话</p>")
            self.lbl_title.setText("")
            self.lbl_meta.setText("")
            self._enable_export(False)

    # ------------------------------------------------------------ 多选
    def selected_chats(self) -> list:
        """当前勾选（多选）的会话，只保留真的有记录、能导出的。"""
        out = []
        for it in self.lst.selectedItems():
            c = it.data(Qt.ItemDataRole.UserRole)
            if isinstance(c, dict) and c.get("table"):
                out.append(c)
        return out

    def select_scope(self, scope: str):
        """全选 / 全选单聊 / 全选群聊 —— 只作用于当前筛选出来的列表。"""
        kinds = {"all": None, "contact": "contact", "group": "group"}
        want = kinds.get(scope)
        hit = 0
        for i in range(self.lst.count()):
            c = self.lst.item(i).data(Qt.ItemDataRole.UserRole)
            if not isinstance(c, dict):
                continue
            if want and c["kind"] != want:
                continue
            self.lst.item(i).setSelected(True)
            hit += 1
        if not hit:
            tip = {"all": "当前没有可选的会话",
                   "contact": "当前筛选下没有单聊（可把左上角切到「只看单聊」）",
                   "group": "当前筛选下没有群聊（可把左上角切到「只看群聊」）"}[scope]
            self.status.showMessage(tip, 4000)
        self.on_selection_changed()

    def on_selection_changed(self):
        n = len(self.selected_chats())
        if n:
            self.lbl_count.setText("%s  ·  已选 %d 个" % (self._count_text, n))
        else:
            self.lbl_count.setText(self._count_text)
        self._enable_export(True)

    def _enable_export(self, on: bool = True):
        self.export_locked = not on
        n = len(self.selected_chats()) if on else 0
        self.btn_export.setText("导出选中（%d）" % n if n else "导出选中")
        self.btn_export.setEnabled(bool(on and n))

    def on_select(self, item, _prev=None):
        if item is None:
            return
        c = item.data(Qt.ItemDataRole.UserRole)
        self.cur = c
        self.lbl_title.setText(c["name"])
        kind = "群聊" if c["kind"] == "group" else "单聊"
        if c["count"]:
            self.lbl_meta.setText("%s · %d 条消息 · %s ～ %s" % (
                kind, c["count"], C.fmt_ts(c["first"], "%Y-%m-%d"),
                C.fmt_ts(c["last"], "%Y-%m-%d %H:%M")))
            self.load_preview(c)
        else:
            self.lbl_meta.setText("%s · 没有聊天记录，无法导出" % kind)
            self.preview.setHtml("<p style='color:#8a9490;padding:20px'>这个联系人没有聊天记录。</p>")
        # 能否导出取决于「选中的那些」有没有记录，不能只看当前这一个
        self.on_selection_changed()

    def load_preview(self, c, limit=200):
        try:
            msgs = self.vault.messages(c, limit=limit, newest=True)
        except Exception as e:
            self.preview.setHtml("<p style='color:#a33;padding:20px'>读取失败：%s</p>" % e)
            return
        if not msgs:
            self.preview.setHtml("<p style='color:#8a9490;padding:20px'>没有消息</p>")
            return
        rows, cur = [], None
        for m in msgs:
            d = C.fmt_ts(m["ts"], "%Y-%m-%d")
            if d != cur:
                cur = d
                rows.append('<div style="text-align:center;margin:16px 0 10px">'
                            '<span style="background:#dfe4df;color:#5d6b60;font-size:11px;'
                            'padding:2px 9px;border-radius:9px">%s</span></div>' % d)
            me = m["me"]
            bg = "#95ec69" if me else "#ffffff"
            rows.append(
                '<div style="margin:0 0 9px;text-align:%s">'
                '<div style="font-size:11px;color:#9aa39d;margin-bottom:2px">%s %s</div>'
                '<span style="display:inline-block;max-width:78%%;background:%s;'
                'border:1px solid %s;border-radius:7px;padding:6px 10px;'
                'font-size:13px;line-height:1.55;text-align:left">%s</span></div>'
                % ("right" if me else "left", C.fmt_ts(m["ts"], "%H:%M"),
                   "我" if me else m["who"], bg,
                   "#8fd45f" if me else "#e9ece9", C._esc(m["text"] or ("[%s]" % m["kind"]))))
        self.preview.setHtml(
            '<div style="padding:12px 14px;font-family:\'Microsoft YaHei UI\',sans-serif">'
            + "\n".join(rows) +
            '<div style="text-align:center;color:#9aa39d;font-size:11px;margin-top:14px">'
            '仅显示最近 %d 条 · 导出时包含全部</div></div>' % len(msgs))

    # ------------------------------------------------------------ 刷新
    def on_refresh(self):
        if self.busy:
            return
        if C.snapshot_state()["ready"]:
            r = QMessageBox.question(
                self, APP_NAME,
                "更新数据会重新解密微信数据库，以获取最新聊天记录。\n\n"
                "运行期间请保持微信登录。是否继续？",
                QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No)
            if r != QMessageBox.StandardButton.Yes:
                return
        self.busy = True
        self.btn_refresh.setEnabled(False)
        self.btn_scan.setEnabled(False)
        self.pbar.setVisible(True)
        self.pbar.setRange(0, 0)
        self.status.showMessage("正在读取微信数据…")
        self.lbl_scan.setText("正在读取微信数据，请稍候…")

        self.worker = RefreshWorker()
        self.worker.progress.connect(self.on_progress)
        self.worker.logline.connect(lambda m: self.status.showMessage(m))
        self.worker.done.connect(self.on_refresh_done)
        self.worker.start()

    def on_progress(self, text, done, total):
        self.status.showMessage(text)
        self.lbl_scan.setText(text)
        if total:
            self.pbar.setRange(0, total)
            self.pbar.setValue(done)

    def on_refresh_done(self, ok, err):
        self.busy = False
        self.btn_refresh.setEnabled(True)
        self.btn_scan.setEnabled(True)
        self.pbar.setVisible(False)
        self.pbar.setRange(0, 100)
        if ok:
            self.status.showMessage("数据已更新")
            self.load_vault()
        else:
            self.status.showMessage("更新失败")
            self.guide_error(err or "未知错误")
            QMessageBox.warning(self, APP_NAME, err or "更新失败")

    # ------------------------------------------------------------ 导出
    def _out_dir(self):
        """返回一个真的能写的导出目录（换电脑后 D 盘可能不存在，要能自己退）。"""
        for cand in (self.cfg.get("export_dir"), C.default_export_dir()):
            if not cand:
                continue
            try:
                os.makedirs(cand, exist_ok=True)
                return cand
            except Exception:
                continue
        return None

    def do_export(self):
        if self.export_locked:
            return
        chats = self.selected_chats()
        if not chats:
            QMessageBox.information(
                self, APP_NAME,
                "请先在左边点选要导出的联系人或群聊。\n\n"
                "  单选：点一下\n  多选：按住 Ctrl 逐个点，或按住 Shift 选一段\n"
                "  全选：点下方「全选 / 全选单聊 / 全选群聊」")
            return
        fmts = FMTS[self.cb_fmt.currentIndex()][1]
        self.cfg["export_fmt"] = ",".join(fmts)
        # 静音（自检）模式不落配置：自检会临时改导出目录，写进去会污染用户真实设置
        if not self.silent:
            try:
                C.save_config(self.cfg)
            except Exception:
                pass
        out = self._out_dir()
        if not out:
            QMessageBox.critical(self, APP_NAME,
                                 "找不到可写入的导出目录，请先点右上角「导出目录」指定一个。")
            return
        self._enable_export(False)
        self.btn_export.setText("导出中…")
        self.pbar.setVisible(True)
        self.pbar.setRange(0, len(chats))
        self.pbar.setValue(0)
        self.status.showMessage("准备导出 %d 个会话…" % len(chats))
        self.exporter = ExportWorker(self.vault, chats, fmts, out)
        self.exporter.progress.connect(self.on_export_progress)
        self.exporter.done.connect(self.on_export_done)
        self.exporter.start()

    def on_export_progress(self, done, total, name):
        self.pbar.setRange(0, total)
        self.pbar.setValue(done)
        self.status.showMessage("正在导出 %d/%d：%s" % (done, total, name))

    def on_export_done(self, ok, err, res):
        self.pbar.setVisible(False)
        self._enable_export(True)
        self.last_export = {"ok": ok, "err": err, "res": res}
        if not ok or not res:
            self.status.showMessage("导出失败")
            if not self.silent:
                QMessageBox.critical(self, APP_NAME, "导出失败：\n%s" % (err or "未知错误"))
            return
        files = res.get("files") or []
        failed = res.get("failed") or []
        if not files:
            self.status.showMessage("没有可导出的内容")
            if not self.silent:
                QMessageBox.warning(self, APP_NAME, err or "选中的会话都没有聊天记录，无法导出。")
            return

        if res.get("single"):
            d = res["detail"]
            self.status.showMessage("导出完成：%d 条消息" % d["count"])
            body = ("%s · %d 条消息\n我发出 %d / 对方 %d · 活跃 %d 天\n\n%s"
                    % ((res.get("names") or [""])[0], d["count"], d["mine"], d["theirs"],
                       d["days"], "\n".join(os.path.basename(p) for p in files)))
        else:
            good = res["total"] - len(failed)
            self.status.showMessage("批量导出完成：%d 个会话 / %d 条消息" % (good, res["messages"]))
            lines = ["成功 %d 个 / 共 %d 个 · 合计 %d 条消息 · 产出 %d 个文件"
                     % (good, res["total"], res["messages"], len(files)),
                     "", "输出目录：", res["dir"]]
            if failed:
                lines += ["", "失败 %d 个：" % len(failed)] + \
                         ["  · %s（%s）" % (f["name"], f["error"]) for f in failed[:5]]
            body = "\n".join(lines)

        if self.silent:
            return
        box = QMessageBox(self)
        box.setWindowTitle(APP_NAME)
        box.setIcon(QMessageBox.Icon.Information)
        box.setText("导出完成" if not failed else "导出完成（有失败项）")
        box.setInformativeText(body)
        open_btn = box.addButton("打开所在文件夹", QMessageBox.ButtonRole.ActionRole)
        box.addButton("知道了", QMessageBox.ButtonRole.AcceptRole)
        box.exec()
        if box.clickedButton() is open_btn:
            QDesktopServices.openUrl(QUrl.fromLocalFile(res["dir"]))

    def on_open_dir(self):
        """选择导出目录并记住（换电脑后 D 盘可能不存在，必须能自己指定）。"""
        cur = self.cfg.get("export_dir") or C.default_export_dir()
        try:
            os.makedirs(cur, exist_ok=True)
        except Exception:
            cur = os.path.expanduser("~")
        d = QFileDialog.getExistingDirectory(self, "选择导出目录", cur)
        if not d:
            return
        self.cfg["export_dir"] = d
        try:
            C.save_config(self.cfg)
        except Exception:
            pass
        self.status.showMessage("导出目录已设为：%s" % d)
        if self.cur and self.cur.get("table"):
            self._enable_export(True)
        QDesktopServices.openUrl(QUrl.fromLocalFile(d))


def selftest_mode():
    """无界面自检：验证打包后的运行时完整性（依赖、数据读取、导出链路）。"""
    import tempfile
    import traceback

    # 自检里会真的走一遍导出线程；不静音的话，导出结束的模态框会把自检卡死。
    os.environ.setdefault("WXGUI_SILENT", "1")
    log = os.path.join(tempfile.gettempdir(), "wxgui_exe_selftest.txt")
    out = []

    def P(*a):
        out.append(" ".join(str(x) for x in a))
        try:
            with open(log, "w", encoding="utf-8") as f:
                f.write("\n".join(out))
        except Exception:
            pass

    try:
        P("exe 自检开始")
        P("frozen:", getattr(sys, "frozen", False))
        P("_MEIPASS:", getattr(sys, "_MEIPASS", "(非打包环境)"))
        P("python:", sys.version.split()[0])

        import zstandard
        P("zstandard:", zstandard.__version__)
        import wcdb_key
        P("wcdb_key:", hasattr(wcdb_key, "_scan_memory_raw_key"),
          hasattr(wcdb_key, "decrypt_all"))

        import vault_core as C
        fresh = bool(os.environ.get("WXGUI_FRESH"))
        st = C.snapshot_state()
        P("快照就绪:", st["ready"], "| 账号:", st.get("account"), "| 原因:", st.get("reason"))
        P("导出目录:", C.default_export_dir())

        if fresh:
            import time as _t
            P("")
            P("[全新电脑模式] 本地库为空，执行首次扫描：取密钥 → 解密 → 组装快照")
            xwf = C.find_xwechat_files()
            P("  自动定位微信数据目录:", xwf)
            for a in C.list_accounts(xwf)[:3]:
                P("     账号目录 %s（%d 个库）" % (a["name"], a["files"]))
            t0 = _t.time()
            res = C.refresh(progress=lambda *a: None, log=lambda m: P("    " + m))
            P("  耗时 %.1fs | ok=%s | account=%s" % (_t.time() - t0, res.get("ok"), res.get("account")))
            if res.get("error"):
                P("  ERROR:", res["error"])
            if not res.get("ok"):
                P("SELFTEST_FAIL")
                return
            mf = os.path.join(C.SNAPSHOT_DIR, "snapshot-manifest.json")
            if os.path.isfile(mf):
                import json as _j
                P("  manifest:", _j.dumps(_j.load(open(mf, encoding="utf-8")), ensure_ascii=False))
            st = C.snapshot_state()
            P("  刷新后快照:", st["ready"], "| 账号:", st.get("account"))

        v = C.Vault()
        P("本人身份:", v.me)
        chats = v.list_chats()
        P("会话数:", len(chats),
          "（群聊 %d / 单聊 %d）" % (sum(1 for c in chats if c["kind"] == "group"),
                                  sum(1 for c in chats if c["kind"] != "group")))
        # 挑第一个有消息的会话来校验导出
        tgt = next((c for c in chats if c["count"]), None)
        if tgt:
            P("目标会话:", tgt["name"], tgt["count"], "条")
            d = os.path.join(tempfile.gettempdir(), "wxgui_exe_export")
            os.makedirs(d, exist_ok=True)
            r = v.export(tgt, fmt=("md", "html", "txt", "docx"), out_dir=d)
            P("导出:", r["count"], "条（我发出 %d / 对方 %d）" % (r["mine"], r["theirs"]))
            for k, p in r["paths"].items():
                P("   %s  %s B  %s" % (k, format(os.path.getsize(p), ","), p))

            many = [c for c in chats if c.get("table")][:2]
            if len(many) > 1:
                t1 = time.time()
                rm = v.export_many(many, fmt=("docx", "txt"), out_dir=d)
                P("批量导出:", rm["total"], "个会话 ·", rm["messages"], "条消息 · %.1fs"
                  % (time.time() - t1))
                P("   子目录:", rm["dir"], "| 产出 %d 个文件" % len(rm["files"]))
                for p in rm["files"]:
                    P("   %s B  %s" % (format(os.path.getsize(p), ","), os.path.basename(p)))
                if rm["failed"]:
                    P("   失败:", rm["failed"])
        from PyQt6.QtWidgets import QApplication, QAbstractItemView
        P("PyQt6: 可加载")
        app = QApplication([])
        wv = MainWindow(auto=False)
        wv.bootstrap()
        app.processEvents()
        P("界面构建:", "会话 %d / 列表 %d" % (len(wv.chats), wv.lst.count()))
        P("格式选项:", wv.cb_fmt.count(), "种 | 当前:", wv.cb_fmt.currentText())
        P("列表多选模式:", wv.lst.selectionMode()
          == QAbstractItemView.SelectionMode.ExtendedSelection)
        wv.select_scope("group")
        app.processEvents()
        g = len(wv.selected_chats())
        P("全选群聊:", g, "个 | 按钮:", wv.btn_export.text(), "| 可点:", wv.btn_export.isEnabled())
        wv.select_scope("contact")
        app.processEvents()
        P("全选单聊:", len(wv.selected_chats()), "个 | 按钮:", wv.btn_export.text())
        wv.lst.clearSelection()
        app.processEvents()
        P("取消选择后:", len(wv.selected_chats()), "个 | 按钮:", wv.btn_export.text())

        # —— GUI 导出线程回归（这条是用户真实踩到的 bug）——
        # 真实路径：主线程预览已建好 sqlite 连接 → 导出在 ExportWorker(QThread) 里再读。
        # 若 Vault 又退回「所有线程共用一个连接」，这里会复现
        # ProgrammingError: SQLite objects created in a thread can only be used in that same thread
        saved_cfg = dict(wv.cfg)
        tdir = os.path.join(tempfile.gettempdir(), "wxgui_thread_export")
        os.makedirs(tdir, exist_ok=True)
        row = -1
        for i in range(wv.lst.count()):
            it = wv.lst.item(i)
            cc = it.data(Qt.ItemDataRole.UserRole) if it else None
            if cc and cc.get("table"):
                row = i
                break
        if row >= 0:
            wv.cfg["export_dir"] = tdir        # 别写进用户真实导出目录
            wv.cb_fmt.setCurrentIndex(2)       # 纯文本（.txt），最快
            wv.lst.setCurrentRow(row)
            app.processEvents()
            picked = wv.selected_chats()
            if picked:
                wv.load_preview(picked[0])     # 主线程先建连接
                app.processEvents()
                wv.do_export()                 # 起 ExportWorker(QThread)
                t0 = time.time()
                while time.time() - t0 < 300:
                    app.processEvents()
                    if wv.last_export is not None:
                        break
                    time.sleep(0.05)
                app.processEvents()
                le = wv.last_export or {}
                lr = le.get("res") or {}
                P("导出线程(QThread):", "OK" if le.get("ok") else "FAIL",
                  "|", (le.get("err") or "-"), "| 文件", len(lr.get("files") or []))
                for p in (lr.get("files") or []):
                    P("   %s B  %s" % (format(os.path.getsize(p), ","), os.path.basename(p)))
        wv.cfg = saved_cfg
        try:
            C.save_config(saved_cfg)            # 把配置恢复原样
        except Exception:
            pass
        P("SELFTEST_OK")
    except Exception:
        P("SELFTEST_FAIL")
        P(traceback.format_exc())


def main():
    # 打包为窗口程序后 stdout/stderr 可能为 None，兜底避免第三方模块 print 时崩溃
    if sys.stdout is None:
        sys.stdout = open(os.devnull, "w", encoding="utf-8")
    if sys.stderr is None:
        sys.stderr = open(os.devnull, "w", encoding="utf-8")
    # 命令行模式（--scan / --export）：不起界面，供主程序以 sidecar 方式调用
    import engine_cli
    if engine_cli.handles(sys.argv[1:]):
        sys.exit(engine_cli.main(sys.argv[1:]))
    if os.environ.get("WXGUI_SELFTEST") or "--selftest" in sys.argv:
        selftest_mode()
        return
    C.ensure_dirs()
    app = QApplication(sys.argv)
    app.setApplicationName(APP_NAME)
    app.setFont(QFont("Microsoft YaHei UI", 9))
    w = MainWindow()
    w.show()
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
