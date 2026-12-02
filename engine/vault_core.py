# -*- coding: utf-8 -*-
"""
微信本地记录库 —— 核心数据层（只读）

职责：
  1. 定位微信数据目录 / 当前登录账号
  2. 检测本地库是否已解密并组装为快照
  3. 一键刷新：取密钥 → 逐页解密 → 组装快照
  4. 枚举全部会话（单聊 + 群聊），含消息数、首末时间
  5. 读取消息（支持时间范围），清洗为可读文本
  6. 导出 Markdown / HTML

隐私边界：只读打开数据库（file:xxx?mode=ro），不修改微信任何原始文件，
         不注入进程，不联网。明文产物只落在 %LOCALAPPDATA%\\YichenWeChatVault。
"""
from __future__ import annotations

import os
import re
import json
import shutil
import sqlite3
import hashlib
import datetime
import threading

try:
    import zstandard
except ImportError:  # pragma: no cover
    zstandard = None

APP_TITLE = "微信记录导出"
VAULT_DIR = os.path.join(os.environ.get("LOCALAPPDATA", ""), "YichenWeChatVault")
SNAPSHOT_DIR = os.path.join(VAULT_DIR, "snapshot")
DECRYPT_DIR = os.path.join(VAULT_DIR, "decrypted", "current")
KEYS_FILE = os.path.join(VAULT_DIR, "all_keys.json")
CONFIG_FILE = os.path.join(VAULT_DIR, "gui-config.json")
CACHE_FILE = os.path.join(VAULT_DIR, "chats-cache.json")
# 本机惯用导出目录；换到别的电脑上不存在时自动改用「文档\微信记录导出」
_PREFERRED_EXPORT_DIR = os.path.join(os.path.expanduser("~"), "Documents", "微信记录导出")
DEFAULT_EXPORT_DIR = _PREFERRED_EXPORT_DIR  # 兼容旧引用


def _dir_usable(d: str) -> bool:
    try:
        os.makedirs(d, exist_ok=True)
        probe = os.path.join(d, ".wx-export-probe")
        with open(probe, "w") as f:
            f.write("1")
        os.remove(probe)
        return True
    except Exception:
        return False


def default_export_dir() -> str:
    """挑一个本机确实可写的导出目录（换电脑后 D 盘可能不存在）。"""
    cands = [
        _PREFERRED_EXPORT_DIR,
        os.path.join(os.path.expanduser("~"), "Documents", "微信记录导出"),
        os.path.join(os.path.expanduser("~"), "微信记录导出"),
        os.path.join(os.environ.get("USERPROFILE", os.path.expanduser("~")), "Desktop", "微信记录导出"),
    ]
    for d in cands:
        if _dir_usable(d):
            return d
    return os.getcwd()

SNAPSHOT_DBS = [
    "contact/contact.db",
    "session/session.db",
    "favorite/favorite.db",
    "sns/sns.db",
    "message/message_resource.db",
    "message/message_0.db",
    "message/biz_message_0.db",
    "message/media_0.db",      # 语音音频（VoiceInfo 表，SILK BLOB）
]
# 可选库：缺失不影响快照可用性（早期快照没有它，不该因此判定快照失效）
OPTIONAL_DBS = {"message/media_0.db"}
ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"

# 语音转写缓存（由 wxvoice.py 生成，用系统 Python 3.10 跑）
VOICE_CACHE_FILE = os.path.join(VAULT_DIR, "voice_transcripts.json")

SUB49 = {5: "链接", 6: "文件", 19: "合并转发", 33: "小程序", 36: "小程序",
         51: "视频号", 57: "引用", 87: "视频号"}
TYPE_MAP = {1: "文本", 3: "图片", 34: "语音", 42: "名片", 43: "视频", 47: "表情",
            48: "位置", 50: "通话", 62: "视频", 10000: "系统", 10002: "系统"}


def ensure_dirs():
    for d in (VAULT_DIR, os.path.dirname(DECRYPT_DIR), SNAPSHOT_DIR):
        os.makedirs(d, exist_ok=True)


def load_config() -> dict:
    """读配置；导出目录若在当前机器上不可用（例如从别的电脑拷来的配置），自动纠正。"""
    cfg = {"export_dir": default_export_dir()}
    if os.path.isfile(CONFIG_FILE):
        try:
            saved = json.load(open(CONFIG_FILE, encoding="utf-8"))
        except Exception:
            saved = {}
        if not isinstance(saved, dict):
            saved = {}
        d = str(saved.get("export_dir") or "").strip()
        for k, v in saved.items():
            if k != "export_dir":
                cfg[k] = v
        if d and _dir_usable(d):
            cfg["export_dir"] = d
    return cfg


def save_config(cfg: dict):
    ensure_dirs()
    json.dump(cfg, open(CONFIG_FILE, "w", encoding="utf-8"), ensure_ascii=False, indent=2)


# ----------------------------------------------------------------------
# 目录定位
# ----------------------------------------------------------------------

def find_xwechat_files() -> str | None:
    """定位 xwechat_files 目录（微信聊天数据根）。"""
    # 1) 官方 config ini 指向的数据根（最可靠）
    try:
        import wcdb_key
        db_dir = wcdb_key.auto_detect_db_dir()
        if db_dir and os.path.isdir(db_dir):
            xwf = os.path.dirname(os.path.dirname(db_dir))
            if os.path.basename(xwf).lower() == "xwechat_files":
                return xwf
    except Exception:
        pass

    # 2) 常见盘符浅层扫描
    skip = {"windows", "program files", "program files (x86)", "programdata",
            "$recycle.bin", "system volume information", "appdata", "node_modules"}
    for drive in ("C:\\", "D:\\", "E:\\", "F:\\", "G:\\"):
        if not os.path.isdir(drive):
            continue
        for depth, base in ((0, drive),):
            try:
                entries = list(os.scandir(base))
            except Exception:
                continue
            for e in entries:
                try:
                    if not e.is_dir(follow_symlinks=False):
                        continue
                except Exception:
                    continue
                if e.name.lower() == "xwechat_files":
                    return e.path
                if e.name.lower() in skip or e.name.startswith("."):
                    continue
                try:
                    for e2 in os.scandir(e.path):
                        if e2.is_dir() and e2.name.lower() == "xwechat_files":
                            return e2.path
                except Exception:
                    continue
    return None


def find_wechat3_files() -> str | None:
    """找微信 3.x 的数据目录（WeChat Files）。

    只在没找到 xwechat_files 时用，为的是把「装的是 3.x」和「没找到数据目录」
    分成两个错误码；找不到不代表一定没装过 3.x。
    """
    cands = []
    try:
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Tencent\WeChat") as k:
            v = str(winreg.QueryValueEx(k, "FileSavePath")[0] or "").strip()
        # 默认存「文档」时这个值是 MyDocument:，否则就是用户自选的那个 WeChat Files 目录
        if v and not v.lower().startswith("mydocument:"):
            cands.append(v)
    except Exception:
        pass
    cands.append(os.path.join(os.path.expanduser("~"), "Documents", "WeChat Files"))
    for d in cands:
        if os.path.isdir(d):
            return d
    return None


def list_accounts(xwf: str | None = None) -> list[dict]:
    """列出 xwechat_files 下的账号目录，按最后写入时间倒序。"""
    xwf = xwf or find_xwechat_files()
    if not xwf or not os.path.isdir(xwf):
        return []
    out = []
    for name in os.listdir(xwf):
        ap = os.path.join(xwf, name)
        db = os.path.join(ap, "db_storage")
        if not os.path.isdir(db):
            continue
        newest, n = 0, 0
        for root, _dirs, files in os.walk(db):
            for f in files:
                try:
                    m = os.path.getmtime(os.path.join(root, f))
                    n += 1
                    if m > newest:
                        newest = m
                except OSError:
                    pass
        out.append({"name": name, "dir": ap, "db_storage": db,
                    "files": n, "mtime": newest})
    out.sort(key=lambda x: -x["mtime"])
    return out


def fmt_ts(v, fmt="%Y-%m-%d %H:%M") -> str:
    try:
        return datetime.datetime.fromtimestamp(int(v)).strftime(fmt)
    except Exception:
        return "-"


# ----------------------------------------------------------------------
# 快照状态
# ----------------------------------------------------------------------

def snapshot_state() -> dict:
    """检查本地快照是否就绪。"""
    st = {"ready": False, "dir": SNAPSHOT_DIR, "account": "", "mtime": 0,
          "chats": 0, "missing": [], "optional_missing": [], "reason": ""}
    for rel in SNAPSHOT_DBS:
        p = os.path.join(SNAPSHOT_DIR, rel.replace("/", os.sep))
        if not os.path.isfile(p):
            if rel in OPTIONAL_DBS:
                st["optional_missing"].append(rel)
            else:
                st["missing"].append(rel)
    if st["missing"]:
        st["reason"] = "尚未解密，缺少 %d 个数据库" % len(st["missing"])
        return st
    mf = os.path.join(SNAPSHOT_DIR, "snapshot-manifest.json")
    if os.path.isfile(mf):
        try:
            st["account"] = json.load(open(mf, encoding="utf-8")).get("account_username", "")
        except Exception:
            pass
    msg = os.path.join(SNAPSHOT_DIR, "message", "message_0.db")
    st["mtime"] = os.path.getmtime(msg) if os.path.isfile(msg) else 0
    st["ready"] = True
    return st


def _wal_sidecars(root: str) -> list[str]:
    out = []
    for r, _d, files in os.walk(root):
        for f in files:
            if f.endswith(("-wal", "-shm", "-journal")):
                out.append(os.path.join(r, f))
    return out


def build_snapshot(db_storage: str, decrypt_dir: str = DECRYPT_DIR,
                   progress=None) -> dict:
    """把解密产物按快照契约组装：拷库 + 关 WAL + 清理边车 + 写 manifest。"""
    dec = decrypt_dir
    os.makedirs(SNAPSHOT_DIR, exist_ok=True)
    copied = 0
    for rel in SNAPSHOT_DBS:
        s = os.path.join(dec, rel.replace("/", os.sep))
        d = os.path.join(SNAPSHOT_DIR, rel.replace("/", os.sep))
        if not os.path.isfile(s):
            continue
        os.makedirs(os.path.dirname(d), exist_ok=True)
        shutil.copy2(s, d)
        copied += 1
        if progress:
            progress("组装快照 %d/%d" % (copied, len(SNAPSHOT_DBS)), copied, len(SNAPSHOT_DBS))

    # 关闭 WAL：快照校验会因 -wal/-shm 直接判失败
    for r, _d, files in os.walk(SNAPSHOT_DIR):
        for f in files:
            if f.endswith(".db"):
                try:
                    c = sqlite3.connect(os.path.join(r, f))
                    c.execute("PRAGMA journal_mode=DELETE")
                    c.close()
                except Exception:
                    pass
    for p in _wal_sidecars(SNAPSHOT_DIR):
        try:
            os.remove(p)
        except OSError:
            pass

    # 本人身份：账号目录名通常形如 <user_name>_<4位后缀>（如 wxid_owner_d47b），
    # 而 Name2Id 里存的是去掉后缀的真实 user_name。映射不到就会把「我」判成对方，
    # 导致气泡左右颠倒、统计里「我发出 0 条」。
    acct_dir = os.path.basename(os.path.dirname(db_storage))
    acct = acct_dir
    try:
        con = sqlite3.connect("file:%s?mode=ro" %
                              os.path.join(SNAPSHOT_DIR, "message", "message_0.db").replace("\\", "/"),
                              uri=True)
        con.row_factory = sqlite3.Row
        names = [r["user_name"] for r in con.execute("SELECT DISTINCT user_name FROM Name2Id")
                 if r["user_name"]]
        con.close()
        stem = re.sub(r"_[0-9a-zA-Z]{2,10}$", "", acct_dir)
        if acct_dir in names:
            acct = acct_dir
        elif stem in names:
            acct = stem
        else:
            hit = [n for n in names
                   if not n.endswith("@chatroom") and (acct_dir.startswith(n) or n.startswith(stem))]
            if hit:
                acct = max(hit, key=len)
    except Exception:
        pass
    manifest = {"snapshot_id": _uuid4_canonical(),
                "account_username": acct,
                "account_dir": acct_dir}
    json.dump(manifest, open(os.path.join(SNAPSHOT_DIR, "snapshot-manifest.json"),
                             "w", encoding="utf-8"), ensure_ascii=False, indent=2)
    return {"copied": copied, "account": acct}


def _uuid4_canonical() -> str:
    import uuid
    return str(uuid.uuid4()).lower()


def _db_salts(db_dir: str) -> set:
    """扫出这批数据库的 salt 集合（每库随机，可用来判断密钥是否属于本机）。"""
    try:
        import wcdb_key
        salt_sz = getattr(wcdb_key, "SALT_SZ", 16)
    except Exception:
        salt_sz = 16
    out = set()
    for root, _d, files in os.walk(db_dir):
        for f in files:
            if not f.endswith(".db") or f.endswith(("-wal", "-shm")):
                continue
            try:
                with open(os.path.join(root, f), "rb") as fh:
                    head = fh.read(salt_sz)
            except OSError:
                continue
            if len(head) == salt_sz:
                out.add(head.hex().lower())
    return out


def keys_match_db(db_storage: str, keys_file: str = KEYS_FILE) -> bool:
    """已保存的密钥是否对应当前这批数据库。

    换电脑、换登录账号或微信清空数据后 salt 会变，此时旧密钥解密必然失败，
    必须重新扫描，不能盲目复用。
    """
    try:
        keys = json.load(open(keys_file, encoding="utf-8"))
    except Exception:
        return False
    if not isinstance(keys, dict):
        return False
    saved = {str(v.get("salt", "")).lower()
             for v in keys.values() if isinstance(v, dict) and v.get("salt")}
    if not saved:
        return False
    try:
        return bool(saved & _db_salts(db_storage))
    except Exception:
        return False


def refresh(progress=None, log=None, account_dir=None) -> dict:
    """完整刷新：取密钥 → 解密全部库 → 组装快照。

    progress(text, done, total) / log(text) 为可选回调。
    account_dir 指定账号目录（xwechat_files\\<wxid>）；不给则取最近写入的那个。
    返回 {ok, account, account_dir, decrypted, snapshot, error, code}
    失败时 code 是给调用方判断用的错误码（E_ 开头），error 是给人看的说明。
    """
    def _log(m):
        if log:
            log(m)

    result = {"ok": False, "error": "", "code": ""}
    ensure_dirs()

    if account_dir:
        account_dir = os.path.abspath(account_dir)
        db_storage = os.path.join(account_dir, "db_storage")
        if not os.path.isdir(db_storage):
            result["code"] = "E_NO_ACCOUNT_DIR"
            result["error"] = "账号目录无效（里面没有 db_storage）：%s" % account_dir
            return result
        cur = {"name": os.path.basename(account_dir), "dir": account_dir,
               "db_storage": db_storage,
               "files": sum(len(fs) for _r, _d, fs in os.walk(db_storage))}
    else:
        accounts = list_accounts()
        if not accounts:
            # 装的是 3.x（数据目录叫 WeChat Files）和压根没找到数据目录，给的错误码不一样
            result["code"] = "E_VERSION_UNSUPPORTED" if find_wechat3_files() else "E_NO_ACCOUNT_DIR"
            result["error"] = ("没有找到微信聊天数据目录（xwechat_files）。\n\n"
                               "本工具只支持微信 4.x —— 数据目录名为 xwechat_files。\n"
                               "如果这台电脑的微信是 3.x 版本（目录名为 WeChat Files），\n"
                               "需要先升级微信到 4.x 才能使用。\n\n"
                               "请确认微信已安装并登录过至少一次。")
            return result
        cur = accounts[0]
    db_storage = cur["db_storage"]
    result["account_dir"] = cur["dir"]
    _log("当前账号目录：%s（%d 个库文件）" % (cur["name"], cur["files"]))

    need_scan = True
    if os.path.isfile(KEYS_FILE):
        if keys_match_db(db_storage, KEYS_FILE):
            _log("第 1/3 步：已有可用密钥，跳过读取")
            need_scan = False
        else:
            _log("第 1/3 步：已有密钥与当前数据库不匹配（换了电脑或换了登录账号），重新读取...")
            try:
                os.remove(KEYS_FILE)
            except OSError:
                pass

    if need_scan:
        _log("第 1/3 步：读取密钥（只读扫描微信进程内存，需要微信保持登录运行）...")
        if progress:
            progress("正在读取密钥...", 1, 3)
        wechat_running = True
        try:
            import wcdb_key
            # 先看微信在不在，只为给调用方一个对的错误码；查不出来就当它在，不影响下面
            try:
                wechat_running = wcdb_key._find_wechat_pid_windows() is not None
            except Exception:
                pass
            wcdb_key._scan_memory_raw_key(db_storage, KEYS_FILE)
        except SystemExit:
            pass
        except Exception as e:
            result["code"] = "E_KEY_NOT_FOUND" if wechat_running else "E_WECHAT_NOT_RUNNING"
            result["error"] = "读取密钥失败：%s" % e
            return result
        if not os.path.isfile(KEYS_FILE):
            result["code"] = "E_KEY_NOT_FOUND"
            result["error"] = ("没能取到密钥。请确认：\n"
                               "  1. 微信正在运行且已登录（不能只开窗口没登录）\n"
                               "  2. 微信版本为 4.x\n"
                               "  3. 没有被安全软件拦截\n"
                               "  4. 关掉本程序，右键「以管理员身份运行」再试一次")
            return result

    _log("第 2/3 步：解密全部数据库（逐页 AES-256-CBC）...")
    if progress:
        progress("正在解密数据库...", 2, 3)
    try:
        import wcdb_key
        summary = wcdb_key.decrypt_all(db_storage, DECRYPT_DIR, KEYS_FILE)
        result["decrypted"] = summary
    except SystemExit:
        pass
    except Exception as e:
        result["code"] = "E_DECRYPT_FAILED"
        result["error"] = "解密失败：%s" % e
        return result

    _log("第 3/3 步：组装可查询快照...")
    if progress:
        progress("正在组装快照...", 3, 3)
    try:
        snap = build_snapshot(db_storage, DECRYPT_DIR, progress=None)
        result["snapshot"] = snap
        result["account"] = snap.get("account", "")
    except Exception as e:
        result["code"] = "E_SNAPSHOT_FAILED"
        result["error"] = "组装快照失败：%s" % e
        return result

    if os.path.isfile(CACHE_FILE):
        try:
            os.remove(CACHE_FILE)
        except OSError:
            pass

    result["ok"] = True
    return result


# ----------------------------------------------------------------------
# 会话枚举
# ----------------------------------------------------------------------

def _ro(path: str) -> sqlite3.Connection:
    con = sqlite3.connect("file:%s?mode=ro" % path.replace("\\", "/"), uri=True)
    con.row_factory = sqlite3.Row
    return con


class Vault:
    """快照读取器。"""

    def __init__(self, snap_dir: str = SNAPSHOT_DIR):
        self.snap = snap_dir
        self._me = ""
        self._contacts: dict[str, str] | None = None
        self._n2i: dict[int, str] | None = None
        self._tables: set[str] | None = None
        self._trans: dict | None = None
        # sqlite 连接不能跨线程用（SQLite objects created in a thread can only be
        # used in that same thread）。GUI 里预览在主线程读消息、导出在 QThread 里
        # 再读一次，共用一个连接就会炸 —— 所以每个线程各持一个连接。
        self._local = threading.local()
        self._cons: list[sqlite3.Connection] = []
        self._con_lock = threading.Lock()

    @property
    def transcripts(self) -> dict:
        """语音转写缓存 {svr_id: {t: 文字, d: 时长, chat, ts, model}}。

        由 wxvoice.py 生成；不存在就返回空字典（语音仍会显示时长，但没有文字）。
        """
        if self._trans is None:
            m = {}
            if os.path.isfile(VOICE_CACHE_FILE):
                try:
                    m = json.load(open(VOICE_CACHE_FILE, encoding="utf-8"))
                except Exception:
                    m = {}
            self._trans = m
        return self._trans

    def voice_text(self, body: str, svr) -> dict:
        """给一条语音消息组装 {dur, text, src}。

        dur  秒（优先 XML voicelength，回退转写缓存的解码时长）
        text 转写文字（没有则为空）
        src  'asr' 表示来自本地转写，'' 表示只有时长
        """
        dur = 0.0
        m = re.search(r'voicelength="(\d+)"', body or "")
        if m:
            dur = int(m.group(1)) / 1000.0
        tr = None
        for key in (str(svr), str(svr) + ".0") if svr not in (None, "") else ():
            tr = self.transcripts.get(key)
            if tr:
                break
        if tr:
            if not dur and tr.get("d"):
                dur = float(tr["d"])
            txt = (tr.get("t") or "").strip()
            if txt:
                return {"dur": dur, "text": txt, "src": "asr"}
        return {"dur": dur, "text": "", "src": ""}

    # -- 基础 ---------------------------------------------------------
    @property
    def contact_db(self):
        return os.path.join(self.snap, "contact", "contact.db")

    @property
    def message_db(self):
        return os.path.join(self.snap, "message", "message_0.db")

    @property
    def con(self) -> sqlite3.Connection:
        """当前线程专属的只读连接（跨线程复用会被 sqlite 拒绝）。"""
        c = getattr(self._local, "con", None)
        if c is None:
            c = _ro(self.message_db)
            self._local.con = c
            with self._con_lock:
                self._cons.append(c)
        return c

    def release_thread_conn(self):
        """只关掉**当前线程**的连接（导出线程收尾用）。

        GUI 里每次导出都会起一个新线程，不主动收尾就会一个线程攒一个连接。
        """
        c = getattr(self._local, "con", None)
        if c is None:
            return
        self._local.con = None
        with self._con_lock:
            if c in self._cons:
                self._cons.remove(c)
        try:
            c.close()
        except Exception:
            pass

    @property
    def media_con(self) -> sqlite3.Connection | None:
        """语音库 media_0.db 的只读连接（同样按线程各持一个）；快照里没有这个库时为 None。"""
        if not hasattr(self._local, "vcon"):
            p = os.path.join(self.snap, "message", "media_0.db")
            c = _ro(p) if os.path.isfile(p) else None
            if c is not None:
                with self._con_lock:
                    self._cons.append(c)
            self._local.vcon = c
        return self._local.vcon

    def voice_blob(self, server_id) -> bytes | None:
        """一条语音的原始音频（微信里存的 SILK，开头带一个 0x02 字节）；本机没有这条时返回 None。"""
        c = self.media_con
        if c is None or server_id in (None, ""):
            return None
        row = c.execute("SELECT voice_data FROM VoiceInfo WHERE svr_id = ?",
                        (int(server_id),)).fetchone()
        return bytes(row[0]) if row and row[0] is not None else None

    def close(self):
        with self._con_lock:
            cons, self._cons = self._cons, []
        for c in cons:
            try:
                c.close()
            except Exception:
                pass
        self._local = threading.local()

    @property
    def me(self) -> str:
        """本人在数据库里的 user_name。

        manifest 里可能存的是账号目录名（形如 wxid_owner_d47b），与库里真正的
        user_name 不一致；这里做一次校验和自愈，否则「我」会被判成对方，
        气泡左右颠倒、统计显示「我发出 0 条」。
        """
        if not self._me:
            raw = ""
            mf = os.path.join(self.snap, "snapshot-manifest.json")
            if os.path.isfile(mf):
                try:
                    raw = (json.load(open(mf, encoding="utf-8")).get("account_username") or "").strip()
                except Exception:
                    raw = ""
            names = set(self.n2i.values())
            if raw and raw not in names:
                stem = re.sub(r"_[0-9a-zA-Z]{2,10}$", "", raw)
                if stem in names:
                    raw = stem
                else:
                    # 再退一步：前缀包含关系
                    hit = [n for n in names
                           if n and not n.endswith("@chatroom")
                           and (raw.startswith(n) or n.startswith(stem))]
                    raw = max(hit, key=len) if hit else ""
            self._me = raw or "我"
        return self._me

    @property
    def n2i(self) -> dict[int, str]:
        if self._n2i is None:
            self._n2i = {r["rowid"]: r["user_name"]
                         for r in self.con.execute("SELECT rowid, user_name FROM Name2Id")}
        return self._n2i

    @property
    def tables(self) -> set[str]:
        if self._tables is None:
            self._tables = {r["name"] for r in self.con.execute(
                "SELECT name FROM sqlite_master WHERE type='table'")}
        return self._tables

    def contacts_map(self) -> dict[str, str]:
        if self._contacts is None:
            m = {}
            try:
                cc = _ro(self.contact_db)
                for r in cc.execute("SELECT username, remark, nick_name FROM contact"):
                    u = r["username"] or ""
                    m[u] = (r["remark"] or "").strip() or (r["nick_name"] or "").strip() or u
                cc.close()
            except Exception:
                pass
            self._contacts = m
        return self._contacts

    @staticmethod
    def table_of(username: str) -> str:
        return "Msg_" + hashlib.md5(username.encode()).hexdigest()

    # -- 会话列表 -----------------------------------------------------
    def _collect_all(self, use_cache: bool = True) -> list[dict]:
        """采集 contact 表里全部条目 + 各自的消息统计（结果带缓存）。"""
        st = snapshot_state()
        cache_key = "%s|%s" % (int(st.get("mtime", 0)), st.get("account", ""))
        if use_cache and os.path.isfile(CACHE_FILE):
            try:
                blob = json.load(open(CACHE_FILE, encoding="utf-8"))
                if blob.get("_key") == cache_key:
                    return blob["chats"]
            except Exception:
                pass

        chats = []
        has = set(self.tables)
        try:
            cc = _ro(self.contact_db)
            rows = list(cc.execute(
                "SELECT username, local_type, remark, nick_name, delete_flag, verify_flag FROM contact"))
            cc.close()
        except Exception as e:
            raise RuntimeError("读取联系人失败：%s" % e)

        for r in rows:
            u = r["username"] or ""
            if not u:
                continue
            is_group = u.endswith("@chatroom")
            name = (r["remark"] or "").strip() or (r["nick_name"] or "").strip() or u
            t = self.table_of(u)
            cnt, first, last = 0, 0, 0
            if t in has:
                try:
                    row = self.con.execute(
                        "SELECT COUNT(*) c, MIN(create_time) a, MAX(create_time) m FROM [%s]" % t).fetchone()
                    cnt = row["c"] or 0
                    first = row["a"] or 0
                    last = row["m"] or 0
                except Exception:
                    cnt = 0
            lt = int(r["local_type"] or 0)
            vf = int(r["verify_flag"] or 0)
            # 真人好友：排除群成员（lt=3）、服务号/系统号（verify=24）、无类型条目（lt=0）
            friend = is_group or (lt not in (0, 3) and vf != 24)
            chats.append({
                "kind": "group" if is_group else "contact",
                "name": name,
                "username": u,
                "table": t if cnt else "",
                "count": cnt,
                "first": first,
                "last": last,
                "deleted": bool(r["delete_flag"]),
                "friend": friend,
            })
        chats.sort(key=lambda x: (-x["count"], x["name"]))
        try:
            ensure_dirs()
            json.dump({"_key": cache_key, "chats": chats},
                      open(CACHE_FILE, "w", encoding="utf-8"), ensure_ascii=False)
        except Exception:
            pass
        return chats

    def list_chats(self, include_empty: bool = False, use_cache: bool = True) -> list[dict]:
        """会话列表。默认只给有聊天记录的（可直接导出）；
        include_empty=True 时附带没聊过天的真联系人（群成员、服务号仍被排除）。"""
        chats = self._collect_all(use_cache=use_cache)
        if include_empty:
            return [c for c in chats if c["count"] or c["friend"]]
        return [c for c in chats if c["count"]]

    # -- 消息 ---------------------------------------------------------
    def _content(self, raw, flag) -> str:
        if raw is None:
            return ""
        if isinstance(raw, str):
            b = raw.encode("utf-8", "replace")
        else:
            b = bytes(raw)
        if b[:4] == ZSTD_MAGIC or flag == 4:
            if zstandard is None:
                return "[压缩内容：缺少 zstandard 依赖]"
            try:
                b = zstandard.ZstdDecompressor().decompress(b, max_output_size=8_000_000)
            except Exception:
                return "[压缩内容解码失败]"
        return b.decode("utf-8", "replace")

    @staticmethod
    def kind_of(t: int, c: str = "") -> str:
        if t == 49:
            m = re.search(r"<type>(\d+)</type>", c or "")
            return SUB49.get(int(m.group(1)) if m else 0, "卡片")
        return TYPE_MAP.get(t, "其他")

    @staticmethod
    def _clean(s: str, limit: int = 200) -> str:
        """去掉 XML/转义/字段噪声，压成一行。"""
        if not s:
            return ""
        s = re.sub(r"&lt;[^&]{0,200}?&gt;", " ", s)
        s = re.sub(r"<[^>]{0,300}?>", " ", s)
        s = s.replace("&lt;", " ").replace("&gt;", " ").replace("&amp;", "&")
        s = re.sub(r'\b[a-zA-Z_]\w*="[^"]*"', " ", s)
        s = re.sub(r'\b\w+\s*=\s*"[^"]*"', " ", s)
        s = re.sub(r"[A-Za-z0-9+/]{40,}={0,2}", " ", s)
        s = re.sub(r"wxid_[0-9a-zA-Z_\-]{4,}:?\s*", " ", s)
        s = re.sub(r"(?:^|\s)\d{1,12}(?:\s+\d{1,12}){2,}(?=\s|$)", " ", s)
        s = re.sub(r"\b(?:img|msg|appmsg|refermsg|svrid|fromusr|chatusr|displayname|"
                   r"aeskey|cdnurl|cdnthumburl|fileext|totallen|attachid|appid|"
                   r"videomsg|md5|emoji|customsmiley)\b", " ", s)
        s = re.sub(r"\s+", " ", s).strip()
        return s.strip(" :;,")[:limit]

    @classmethod
    def readable(cls, t: int, c: str) -> str:
        k = cls.kind_of(t, c)
        if k == "文本":
            return re.sub(r"[ \t]+", " ", c).strip()
        if k == "系统":
            return cls._clean(c, 160)
        if k in ("图片", "表情", "语音", "视频", "通话"):
            return "[%s]" % k
        if k == "位置":
            m = re.search(r'label="([^"]*)"', c) or re.search(r"<label>(.*?)</label>", c, re.S)
            return "[位置] " + cls._clean(m.group(1), 60) if m else "[位置]"
        if k == "名片":
            m = re.search(r'nickname="([^"]*)"', c) or re.search(r"<nickname>(.*?)</nickname>", c, re.S)
            return ("[名片] " + cls._clean(m.group(1), 40)) if m else "[名片]"
        if t == 49:
            st = re.search(r"<type>(\d+)</type>", c)
            st = int(st.group(1)) if st else 0
            ti = re.search(r"<title>(.*?)</title>", c, re.S)
            ti = cls._clean(ti.group(1), 80) if ti else ""
            if st == 19:
                return "[合并转发] " + ti
            if st == 57:
                ref = re.search(r"<refermsg>.*?<content>(.*?)</content>", c, re.S)
                rt = cls._clean(ref.group(1), 50) if ref else ""
                if rt:
                    return "[引用：%s] %s" % (rt, ti)
                return "[引用一条消息] %s" % ti
            return ("[%s] %s" % (k, ti)).strip()
        return "[%s]" % k

    def messages(self, chat: dict, start: int | None = None, end: int | None = None,
                 limit: int | None = None, newest: bool = False,
                 after_id: int | None = None) -> list[dict]:
        """读取一个会话的消息，返回清洗后的记录。

        after_id：只要 local_id 比它大的消息（增量续传）。比按时间截取稳——
        偶尔有消息的到达顺序和时间先后对不上，按 local_id 取才不漏。
        """
        if not chat.get("table"):
            return []
        t = chat["table"]
        cols = {r["name"] for r in self.con.execute("PRAGMA table_info([%s])" % t)}
        cflag = "WCDB_CT_message_content" if "WCDB_CT_message_content" in cols else None
        svrcol = "server_id" if "server_id" in cols else None
        sel = "SELECT local_id, real_sender_id, local_type, create_time, message_content"
        if cflag:
            sel += ", %s" % cflag
        if svrcol:
            sel += ", server_id"
        sel += " FROM [%s]" % t
        where, args = [], []
        if start:
            where.append("create_time >= ?")
            args.append(int(start))
        if end:
            where.append("create_time <= ?")
            args.append(int(end))
        if after_id:
            where.append("local_id > ?")
            args.append(int(after_id))
        if where:
            sel += " WHERE " + " AND ".join(where)
        sel += " ORDER BY create_time DESC, local_id DESC" if newest else " ORDER BY create_time, local_id"
        if limit:
            sel += " LIMIT %d" % int(limit)

        is_group = chat["kind"] == "group"
        cmap = self.contacts_map() if is_group else {}
        me = self.me
        recs = []
        for r in self.con.execute(sel, args):
            lt = int(r["local_type"] or 0) & 0xFFFFFFFF
            raw = self._content(r["message_content"], r[cflag] if cflag else None)
            su = self.n2i.get(r["real_sender_id"], "") or ""
            body = raw
            m = re.match(r"^(wxid_[0-9a-zA-Z_\-]+|[a-zA-Z0-9_\-]+@(?:chatroom|openim)):\s*\n?", body)
            if m and (not su or m.group(1) == su):
                su, body = (su or m.group(1)), body[m.end():]
            if su == me:
                who = "我"
            elif is_group:
                who = cmap.get(su, "") or su or "未知成员"
            else:
                who = chat["name"]
            rec = {
                "local_id": int(r["local_id"] or 0),
                "server_id": r["server_id"] if svrcol else None,
                "ts": int(r["create_time"] or 0),
                "type": lt,
                "kind": self.kind_of(lt, body),
                "who": who,
                "me": who == "我",
                "text": self.readable(lt, body),
            }
            if lt == 34:      # 语音：补时长 + 转写文字（有缓存时）
                v = self.voice_text(body, r["server_id"] if svrcol else None)
                rec["voice"] = v
                if v["text"]:
                    head = ("[语音 %.1f秒]" % v["dur"]) if v["dur"] else "[语音]"
                    rec["text"] = "%s %s" % (head, v["text"])
                elif v["dur"]:
                    rec["text"] = "[语音 %.1f秒]" % v["dur"]
            recs.append(rec)
        if newest:
            recs.reverse()
        return recs

    # -- 导出 ---------------------------------------------------------
    def export(self, chat: dict, fmt=("md", "html"), out_dir: str | None = None,
               start: int | None = None, end: int | None = None,
               base: str | None = None) -> dict:
        out_dir = out_dir or load_config().get("export_dir") or DEFAULT_EXPORT_DIR
        os.makedirs(out_dir, exist_ok=True)
        recs = self.messages(chat, start=start, end=end)
        if not recs:
            raise RuntimeError("该会话在选定范围内没有消息")

        if not base:
            base = _safe_name(chat["name"])

        mine = sum(1 for x in recs if x["me"])
        days = len({fmt_ts(x["ts"], "%Y-%m-%d") for x in recs})
        kinds: dict[str, int] = {}
        for x in recs:
            kinds[x["kind"]] = kinds.get(x["kind"], 0) + 1

        paths = {}
        if "md" in fmt:
            p = os.path.join(out_dir, base + ".md")
            open(p, "w", encoding="utf-8").write(
                self._render_md(chat, recs, mine, days, kinds))
            paths["md"] = p
        if "html" in fmt:
            p = os.path.join(out_dir, base + ".html")
            open(p, "w", encoding="utf-8").write(
                self._render_html(chat, recs, mine, days, kinds))
            paths["html"] = p
        if "txt" in fmt:
            p = os.path.join(out_dir, base + ".txt")
            open(p, "w", encoding="utf-8").write(
                self._render_txt(chat, recs, mine, days, kinds))
            paths["txt"] = p
        if "docx" in fmt:
            p = os.path.join(out_dir, base + ".docx")
            self._render_docx(chat, recs, mine, days, kinds, p)
            paths["docx"] = p
        return {"paths": paths, "count": len(recs), "mine": mine,
                "theirs": len(recs) - mine, "days": days, "kinds": kinds,
                "first": recs[0]["ts"], "last": recs[-1]["ts"]}

    # -- 批量导出 ------------------------------------------------------
    def export_many(self, chats: list, fmt=("md", "html"), out_dir: str | None = None,
                    progress=None, batch_dir: bool = True,
                    start: int | None = None, end: int | None = None) -> dict:
        """一个会话一个文件。>1 个会话时自动建带时间戳的子目录，避免散落一地。

        progress: 可选回调 progress(done, total, chat, ok, msg)
        返回 {ok, dir, files, failed, total, messages, skipped}
        """
        out_dir = out_dir or load_config().get("export_dir") or DEFAULT_EXPORT_DIR
        chats = [c for c in chats if c.get("table")]
        if not chats:
            raise RuntimeError("没有可导出的会话")
        if batch_dir and len(chats) > 1:
            sub = "批量导出-%s" % datetime.datetime.now().strftime("%Y%m%d-%H%M")
            out_dir = os.path.join(out_dir, sub)
        os.makedirs(out_dir, exist_ok=True)

        files, failed, total_msg, skipped, used = [], [], 0, [], set()
        for i, c in enumerate(chats, 1):
            # 名字必须在**写入前**定下来（写完再改名会记出错路径、且互相覆盖）
            base = _free_base(_safe_name(c["name"]), used)
            try:
                r = self.export(c, fmt=fmt, out_dir=out_dir, start=start, end=end, base=base)
                files += list(r["paths"].values())
                total_msg += r["count"]
                ok, msg = True, "%d 条" % r["count"]
            except Exception as e:
                ok, msg = False, str(e)
                failed.append({"name": c["name"], "error": msg})
                skipped.append(c["name"])
            if progress:
                try:
                    progress(i, len(chats), c, ok, msg)
                except Exception:
                    pass
        return {"ok": not failed, "dir": out_dir, "files": files,
                "failed": failed, "total": len(chats), "messages": total_msg,
                "skipped": skipped}

    def _render_txt(self, chat, recs, mine, days, kinds) -> str:
        """纯文本版：不带任何标记符号，方便直接读、搜索、丢给别的程序。"""
        L = ["聊天记录导出 · %s" % chat["name"],
             "消息总数：%d（我发出 %d / 对方 %d）" % (len(recs), mine, len(recs) - mine),
             "时间范围：%s ～ %s" % (fmt_ts(recs[0]["ts"], "%Y-%m-%d %H:%M"),
                                 fmt_ts(recs[-1]["ts"], "%Y-%m-%d %H:%M")),
             "活跃天数：%d" % days,
             "消息类型：" + "、".join("%s %d" % (k, v)
                                 for k, v in sorted(kinds.items(), key=lambda x: -x[1]))]
        vn, vt = _voice_stat(recs)
        if vn:
            L.append("语音消息：%d 条，其中 %d 条已本地转文字" % (vn, vt))
        L += ["=" * 50, ""]
        cur = None
        for x in recs:
            d = fmt_ts(x["ts"], "%Y-%m-%d")
            if d != cur:
                cur = d
                wd = "一二三四五六日"[datetime.datetime.fromtimestamp(x["ts"]).weekday()]
                L += ["%s（周%s）" % (d, wd), ""]
            L.append("%s  %s：%s" % (fmt_ts(x["ts"], "%H:%M"),
                                   "我" if x["me"] else x["who"],
                                   x["text"] or ("[%s]" % x["kind"])))
        L += ["", "=" * 50,
              "导出自本机微信本地库 · %s · 图片/视频内容不可见，语音为本地离线转写"
              % datetime.datetime.now().strftime("%Y-%m-%d %H:%M")]
        return "\n".join(L)

    def _render_md(self, chat, recs, mine, days, kinds) -> str:
        me = self.me
        head = [
            "# 聊天记录导出 · %s" % chat["name"], "",
            "- 消息总数：%d（我发出 %d / 对方 %d）" % (len(recs), mine, len(recs) - mine),
            "- 时间范围：%s ～ %s" % (fmt_ts(recs[0]["ts"], "%Y-%m-%d %H:%M"),
                                  fmt_ts(recs[-1]["ts"], "%Y-%m-%d %H:%M")),
            "- 活跃天数：%d" % days,
            "- 消息类型：" + "、".join("%s %d" % (k, v)
                                  for k, v in sorted(kinds.items(), key=lambda x: -x[1])),
            "", "---", "",
        ]
        out, cur = [], None
        for x in recs:
            d = fmt_ts(x["ts"], "%Y-%m-%d")
            if d != cur:
                cur = d
                wd = "一二三四五六日"[datetime.datetime.fromtimestamp(x["ts"]).weekday()]
                out += ["", "## %s（周%s）" % (d, wd), ""]
            who = "我" if x["me"] else x["who"]
            out.append("**%s %s**：%s  " % (fmt_ts(x["ts"], "%H:%M"), who,
                                          x["text"] or ("[%s]" % x["kind"])))
        return "\n".join(head + out)

    def _render_html(self, chat, recs, mine, days, kinds) -> str:
        name = _esc(chat["name"])
        rows, cur = [], None
        for x in recs:
            d = fmt_ts(x["ts"], "%Y-%m-%d")
            if d != cur:
                cur = d
                wd = "一二三四五六日"[datetime.datetime.fromtimestamp(x["ts"]).weekday()]
                rows.append('<div class="day"><span>%s 星期%s</span></div>' % (d, wd))
            is_me = x["me"]
            who = "我" if is_me else x["who"]
            av = "我" if is_me else (x["who"][:1] or "对")
            body = x["text"] or ("[%s]" % x["kind"])
            v = x.get("voice") or {}
            if x["kind"] == "文本":
                inner = _esc(body)
            elif x["kind"] == "语音" and v.get("text"):
                d = " · %.1f 秒" % v["dur"] if v.get("dur") else ""
                inner = ('<div class="vq">语音%s · 本地转写</div>'
                         '<div class="vtx">%s</div>' % (d, _esc(v["text"])))
            else:
                inner = '<i class="ph">%s</i>' % _esc(body)
            rows.append(
                '<div class="row %s"><div class="av">%s</div><div class="blk">'
                '<div class="who">%s %s</div><div class="bub">%s</div></div></div>'
                % ("me" if is_me else "you", _esc(av), _esc(who),
                   fmt_ts(x["ts"], "%H:%M"), inner))
        stat = "共 <b>%d</b> 条 · 我发出 %d / 对方 %d · 活跃 %d 天 · %s" % (
            len(recs), mine, len(recs) - mine, days,
            "、".join("%s %d" % (k, v) for k, v in sorted(kinds.items(), key=lambda x: -x[1])))
        return HTML_TPL.format(title=name, stat=stat, body="\n".join(rows),
                               stamp=datetime.datetime.now().strftime("%Y-%m-%d %H:%M"))

    def _render_docx(self, chat, recs, mine, days, kinds, path):
        """Word 版：按天分组、左右分栏（我右 / 对方左）、气泡底纹。

        python-docx 只在需要时导入——没装也不影响其它格式导出。
        """
        from docx import Document
        from docx.shared import Pt, Cm
        from docx.enum.text import WD_ALIGN_PARAGRAPH as AL

        doc = Document()
        sec = doc.sections[0]
        sec.left_margin = sec.right_margin = Cm(2.0)
        sec.top_margin = sec.bottom_margin = Cm(1.8)
        normal = doc.styles["Normal"]
        normal.font.size = Pt(10.5)
        _dx_eastasia(normal, "微软雅黑")

        h = doc.add_paragraph()
        h.alignment = AL.CENTER
        _dx_run(h, chat["name"], size=16, bold=True, color="1B1F1C")
        st = doc.add_paragraph()
        st.alignment = AL.CENTER
        _dx_run(st, "%s · 共 %d 条 · 我发出 %d / 对方 %d · 活跃 %d 天 · %s" % (
            "群聊" if chat["kind"] == "group" else "单聊", len(recs), mine,
            len(recs) - mine, days,
            "、".join("%s %d" % (k, v) for k, v in sorted(kinds.items(), key=lambda x: -x[1]))),
            size=9, color="8A9490")
        vn, vt = _voice_stat(recs)
        if vn:
            vp = doc.add_paragraph()
            vp.alignment = AL.CENTER
            _dx_run(vp, "语音消息 %d 条，其中 %d 条已本地转文字" % (vn, vt),
                    size=9, color="8A9490")

        cur = None
        for x in recs:
            d = fmt_ts(x["ts"], "%Y-%m-%d")
            if d != cur:
                cur = d
                wd = "一二三四五六日"[datetime.datetime.fromtimestamp(x["ts"]).weekday()]
                dp = doc.add_paragraph()
                dp.alignment = AL.CENTER
                dp.paragraph_format.space_before = Pt(14)
                dp.paragraph_format.space_after = Pt(6)
                _dx_run(dp, "%s 星期%s" % (d, wd), size=9, bold=True, color="9AA39D")

            is_me = bool(x["me"])
            who = "我" if is_me else (x["who"] or "对方")
            al = AL.RIGHT if is_me else AL.LEFT

            p1 = doc.add_paragraph()
            p1.alignment = al
            p1.paragraph_format.space_before = Pt(7)
            p1.paragraph_format.space_after = Pt(1)
            p1.paragraph_format.left_indent = Cm(3.6) if is_me else Cm(0)
            p1.paragraph_format.right_indent = Cm(0) if is_me else Cm(3.6)
            _dx_run(p1, "%s  %s" % (who, fmt_ts(x["ts"], "%H:%M")), size=8.5, color="8A9490")

            p2 = doc.add_paragraph()
            p2.alignment = al
            p2.paragraph_format.space_before = Pt(0)
            p2.paragraph_format.space_after = Pt(2)
            p2.paragraph_format.left_indent = Cm(3.6) if is_me else Cm(0)
            p2.paragraph_format.right_indent = Cm(0) if is_me else Cm(3.6)
            _dx_shade(p2, "E4F7DA" if is_me else "F3F5F3")

            body = x["text"] or ("[%s]" % x["kind"])
            v = x.get("voice") or {}
            if x["kind"] == "语音":
                sec_txt = ""
                if v.get("dur"):
                    sec_txt = "语音 %.1f 秒" % v["dur"]
                if v.get("text"):
                    _dx_run(p2, v["text"], size=10.5, color="1B1F1C")
                    _dx_note(p2, "（%s · 本地转写）" % sec_txt if sec_txt else "（本地转写）")
                else:
                    _dx_run(p2, "[语音%s]" % (" %.1f 秒" % v["dur"] if v.get("dur") else ""),
                            size=10.5, color="6B756E")
                    _dx_note(p2, "（未转文字）")
            elif x["kind"] == "文本":
                _dx_run(p2, body, size=10.5, color="1B1F1C")
            else:
                _dx_run(p2, body, size=10.5, color="6B756E")

        tail = doc.add_paragraph()
        tail.alignment = AL.CENTER
        tail.paragraph_format.space_before = Pt(18)
        _dx_run(tail, "导出自本机微信本地库 · %s · 图片/视频内容不可见，语音为本地离线转写"
                % datetime.datetime.now().strftime("%Y-%m-%d %H:%M"), size=8.5, color="A6AEAA")
        doc.save(path)


def _voice_stat(recs) -> tuple:
    """(语音条数, 其中已转文字的条数)"""
    vn = sum(1 for x in recs if x.get("voice"))
    vt = sum(1 for x in recs if (x.get("voice") or {}).get("text"))
    return vn, vt


def _safe_name(name: str) -> str:
    """会话名 → 可用作文件名的字符串。

    2026-10-19 起**不再加「单人聊天-」「群聊-」前缀**，直接用会话名当文件名。
    """
    return re.sub(r'[\\/:*?"<>|]', "_", name or "").strip() or "未命名"


def _free_base(safe: str, used: set) -> str:
    """批量导出时给每个会话定一个互不冲突的文件名主干。

    - 只在**本次批量内**去重（两个不同会话恰好同名时加序号）；
      **不查磁盘**——重复导出同一个会话本来就该覆盖旧文件。
    - 会话名过长会被截断（Windows 整条路径有 260 字符上限，
      群里那种超长名 + 深层导出目录很容易撞线）。
    """
    base = safe
    if len(base) > 72:
        base = base[:72]
    if base not in used:
        used.add(base)
        return base
    i = 2
    while "%s(%d)" % (base, i) in used:
        i += 1
    base = "%s(%d)" % (base, i)
    used.add(base)
    return base


def _dx_eastasia(style, name: str):
    """Word 中文字体必须同时设 w:eastAsia，否则只改了西文字体。"""
    from docx.oxml.ns import qn
    style.font.name = name
    rpr = style.element.get_or_add_rPr()
    rf = rpr.get_or_add_rFonts()
    rf.set(qn("w:eastAsia"), name)


def _dx_run(par, text: str, size: float = 10.5, bold: bool = False,
            color: str = "1B1F1C", name: str = "微软雅黑"):
    from docx.shared import Pt, RGBColor
    from docx.oxml.ns import qn
    r = par.add_run(text)
    r.font.size = Pt(size)
    r.font.bold = bold
    r.font.name = name
    r.font.color.rgb = RGBColor.from_string(color)
    r._element.rPr.rFonts.set(qn("w:eastAsia"), name)
    return r


def _dx_note(par, text: str):
    """正文后面的小字注释（语音时长 / 转写来源）。"""
    return _dx_run(par, text, size=8, color="8A9490")


def _dx_shade(par, fill: str):
    """段落底纹（模拟气泡底色）。"""
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn
    pPr = par._p.get_or_add_pPr()
    shd = OxmlElement("w:shd")
    shd.set(qn("w:val"), "clear")
    shd.set(qn("w:color"), "auto")
    shd.set(qn("w:fill"), fill)
    pPr.append(shd)


def _esc(s: str) -> str:
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


HTML_TPL = """<!DOCTYPE html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>聊天记录 · {title}</title>
<style>
*{{box-sizing:border-box}}
body{{margin:0;padding:0;background:#ededed;color:#111;
 font-family:-apple-system,"PingFang SC","Microsoft YaHei","Segoe UI",sans-serif;
 line-height:1.6;-webkit-font-smoothing:antialiased}}
.head{{position:sticky;top:0;z-index:9;background:rgba(237,237,237,.94);
 border-bottom:1px solid #dcdcdc;padding:14px 20px}}
.head h1{{margin:0;font-size:17px;font-weight:650;letter-spacing:-.2px}}
.head .stat{{margin-top:5px;font-size:12.5px;color:#6b6b6b}}
.head .stat b{{color:#2f7a52;font-weight:600}}
.wrap{{max-width:760px;margin:0 auto;padding:18px 16px 60px}}
.day{{text-align:center;margin:26px 0 16px}}
.day span{{display:inline-block;background:#d3d3d3;color:#fff;font-size:12px;
 padding:3px 11px;border-radius:11px}}
.row{{display:flex;margin:0 0 16px;align-items:flex-start;gap:9px}}
.row.me{{flex-direction:row-reverse}}
.av{{flex:0 0 34px;width:34px;height:34px;border-radius:5px;display:flex;
 align-items:center;justify-content:center;font-size:13px;font-weight:600;color:#fff}}
.row.me .av{{background:#4c8d5f}}
.row.you .av{{background:#7d8b93}}
.blk{{max-width:76%}}
.row.me .blk{{align-items:flex-end;display:flex;flex-direction:column}}
.who{{font-size:11.5px;color:#8a8a8a;margin:0 2px 3px}}
.bub{{position:relative;padding:9px 13px;border-radius:7px;font-size:14.5px;
 word-break:break-word;white-space:pre-wrap;box-shadow:0 1px 1px rgba(0,0,0,.05)}}
.row.you .bub{{background:#fff}}
.row.me .bub{{background:#95ec69}}
.bub .ph{{color:#7a7a7a;font-style:normal}}
.bub .ph::before{{content:"";display:inline-block;width:7px;height:7px;border-radius:2px;
 background:#b9b9b9;margin-right:6px;vertical-align:1px}}
.bub .vq{{font-size:11.5px;color:#6b7d63;margin-bottom:3px;letter-spacing:.2px}}
.bub .vtx{{font-size:14.5px}}
.foot{{max-width:760px;margin:0 auto;padding:0 20px 40px;font-size:12px;
 color:#8a8a8a;text-align:center}}
</style></head><body>
<div class="head">
  <h1>聊天记录 · {title}</h1>
  <div class="stat">{stat}</div>
</div>
<div class="wrap">
{body}
</div>
<div class="foot">导出自本机微信本地库 · {stamp} · 图片/语音/视频内容不可见</div>
</body></html>"""
