# -*- coding: utf-8 -*-
"""命令行引擎自检：在临时目录里造一份假快照，把 --scan / --export 的协议和错误路径走一遍。

不碰真实微信数据（LOCALAPPDATA 指到临时目录之后才导入 vault_core）。
日志写到 %TEMP%\\wx_enginecli.txt
"""
import contextlib
import datetime
import io
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import traceback

ROOT = os.path.dirname(os.path.abspath(__file__))
TMP = os.path.join(tempfile.gettempdir(), "wx_enginecli_test")
shutil.rmtree(TMP, ignore_errors=True)
os.makedirs(TMP, exist_ok=True)
os.environ["LOCALAPPDATA"] = TMP          # 必须在导入 vault_core 之前：它的路径是导入时算好的
os.environ["QT_QPA_PLATFORM"] = "offscreen"

sys.path.insert(0, ROOT)
import vault_core as C
import engine_cli as E
import wcdb_key as K

GUI_DIR = os.path.join(TMP, "gui_export_dir")
os.makedirs(GUI_DIR, exist_ok=True)
C.default_export_dir = lambda: GUI_DIR    # 别去探测用户真实的导出目录
K._print = lambda *a, **kw: None           # 自检过程不往控制台打引擎日志

ORIG = {"refresh": C.refresh, "list_accounts": C.list_accounts,
        "find_wechat3_files": C.find_wechat3_files, "build_snapshot": C.build_snapshot,
        "scan_key": K._scan_memory_raw_key, "find_pid": K._find_wechat_pid_windows,
        "pids": K._get_pids_windows, "decrypt_all": K.decrypt_all}

out_lines, fails = [], []


def P(*a):
    s = " ".join(str(x) for x in a)
    out_lines.append(s)
    print(s, flush=True)


def expect(name, cond, detail=""):
    tail = ("   <- %s" % (detail,)) if (detail and not cond) else ""
    P("  ok    " + name if cond else "FAIL   " + name + tail)
    if not cond:
        fails.append(name)


def run(argv):
    """跑一次命令行，返回 (退出码, stdout 里的 JSON 行, stderr, stdout 原文)。"""
    buf, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(err):
        code = E.main(argv)
    raw = buf.getvalue()
    events = [json.loads(ln) for ln in raw.splitlines() if ln.startswith("{")]
    return code, events, err.getvalue(), raw


def load(out_dir, rel):
    with open(os.path.join(out_dir, rel), encoding="utf-8") as f:
        return json.load(f)


def fake_refresh_ok(account_dir=None):
    """假的 refresh：什么都不做，直接说扫描成功（快照已经提前造好了）。"""
    def _refresh(progress=None, log=None, account_dir=None):
        if progress:
            progress("正在解密数据库...", 2, 3)
        if log:
            log("假扫描完成")
        return {"ok": True, "account": "wxid_me", "account_dir": account_dir or ACCT,
                "decrypted": {"success": 2, "failed": 1, "total": 3}}
    return _refresh


# ---------------------------------------------------------------- 造一份假快照
# 时间基准：100 天前的 0 点（本机时区），下面所有消息时间都由它推出来
DAY = 86400
T0 = int(datetime.datetime.combine(datetime.date.today() - datetime.timedelta(days=100),
                                   datetime.time()).timestamp())
ACCT = os.path.join("D:", "xwechat_files", "wxid_me_ab12")
SNAP = C.SNAPSHOT_DIR
VOICE = b"\x02#!SILK_V3" + bytes(range(256)) * 4

for rel in C.SNAPSHOT_DBS:
    p = os.path.join(SNAP, rel.replace("/", os.sep))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    sqlite3.connect(p).close()
json.dump({"snapshot_id": "fake", "account_username": "wxid_me", "account_dir": "wxid_me_ab12"},
          open(os.path.join(SNAP, "snapshot-manifest.json"), "w", encoding="utf-8"), ensure_ascii=False)

cc = sqlite3.connect(os.path.join(SNAP, "contact", "contact.db"))
cc.execute("CREATE TABLE contact (id INTEGER PRIMARY KEY, username TEXT, local_type INTEGER, "
           "delete_flag INTEGER, verify_flag INTEGER, remark TEXT, nick_name TEXT)")
cc.executemany("INSERT INTO contact (username, local_type, delete_flag, verify_flag, remark, nick_name) "
               "VALUES (?, ?, 0, ?, ?, ?)", [
    ("wxid_me", 1, 0, "", "我自己"),
    ("wxid_aaa", 1, 0, "李哥-思域", "李哥"),
    ("wxid_bbb", 1, 0, "", "王姐"),
    ("12345@chatroom", 0, 0, "", "车友群"),
    ("gh_service", 0, 24, "", "某服务号"),
    ("wxid_empty", 1, 0, "", "没聊过的人"),
])
cc.commit()
cc.close()

mm = sqlite3.connect(os.path.join(SNAP, "message", "message_0.db"))
mm.execute("CREATE TABLE Name2Id (user_name TEXT PRIMARY KEY, is_session INTEGER)")
for u in ("wxid_me", "wxid_aaa", "wxid_bbb", "12345@chatroom", "wxid_member"):
    mm.execute("INSERT INTO Name2Id (user_name, is_session) VALUES (?, 0)", (u,))
ME, AAA, BBB, ROOM, MEMBER = 1, 2, 3, 4, 5      # rowid


def mk(username, rows):
    """rows: (local_id, server_id, local_type, 发送者 rowid, 时间, 内容)"""
    t = C.Vault.table_of(username)
    mm.execute("CREATE TABLE [%s] (local_id INTEGER PRIMARY KEY, server_id INTEGER, local_type INTEGER, "
               "real_sender_id INTEGER, create_time INTEGER, message_content TEXT)" % t)
    mm.executemany("INSERT INTO [%s] VALUES (?, ?, ?, ?, ?, ?)" % t, rows)


mk("wxid_aaa", [
    (1, 0, 1, AAA, T0, "wxid_aaa:\n你好，在吗"),
    (2, 0, 1, ME, T0 + 60, "在的哥，最近在看什么车"),
    (3, 0, (5 << 32) | 3, AAA, T0 + 120, ""),                       # 图片：高位带子类型
    (4, 1001, 34, AAA, T0 + 180, '<msg><voicemsg voicelength="3200"/></msg>'),
    (5, 1002, 34, ME, T0 + 240, '<msg><voicemsg voicelength="1500"/></msg>'),
    (6, 0, 49, AAA, T0 + 300, "<msg><appmsg><title>合同.pdf</title><type>6</type></appmsg></msg>"),
    (7, 0, 49, AAA, T0 + 360, "<msg><appmsg><title>文章</title><type>5</type></appmsg></msg>"),
    (8, 0, 1, ME, T0 + 420, "  多个   空格  的文本 "),
])
mk("wxid_bbb", [
    (1, 0, 1, BBB, T0 + DAY * 95, "预算八万以内"),
    (2, 0, 1, ME, T0 + DAY * 95 + 60, "好的王姐"),
])
mk("12345@chatroom", [
    (1, 0, 1, MEMBER, T0 + DAY * 90, "wxid_member:\n群里说话"),
    (2, 0, 1, ME, T0 + 50, "wxid_me:\n我最早说的一句"),
])
mk("gh_service", [(i, 0, 1, 0, T0 + 10 + i, "通知 %d" % i) for i in range(3)])
mm.commit()
mm.close()

vv = sqlite3.connect(os.path.join(SNAP, "message", "media_0.db"))
vv.execute("CREATE TABLE VoiceInfo (chat_name_id INTEGER, create_time INTEGER, local_id INTEGER, "
           "svr_id INTEGER, voice_data BLOB, data_index TEXT)")
vv.execute("INSERT INTO VoiceInfo VALUES (0, ?, 0, 1001, ?, '0')", (T0 + 180, VOICE))
vv.commit()
vv.close()

# 假的账号目录（给 refresh 的错误路径用）
ACCT_REAL = os.path.join(TMP, "xwechat_files", "wxid_test")
DB_STORAGE = os.path.join(ACCT_REAL, "db_storage")
os.makedirs(os.path.join(DB_STORAGE, "message"), exist_ok=True)
with open(os.path.join(DB_STORAGE, "message", "message_0.db"), "wb") as f:
    f.write(b"\x11" * 8192)                       # 前 16 字节就是 salt

try:
    # ------------------------------------------------------------ 基础
    P("")
    P("== 1. 分流与参数检查 ==")
    expect("不带 --scan/--export 不进引擎模式", not E.handles([]) and not E.handles(["--selftest"]))
    expect("带 --scan 进引擎模式", E.handles(["--scan", "--out", "x"]))
    expect("带 --export 进引擎模式", E.handles(["--export", "--out", "x"]))
    # --help 也必须走引擎：否则会按老行为把图形界面开起来，调用方就一直等不到它退出
    expect("带 --help / -h 进引擎模式（而不是开界面）", E.handles(["--help"]) and E.handles(["-h"]))
    expect("别的参数不碰：照旧留给图形界面", not E.handles(["--version"]) and not E.handles(["-platform", "offscreen"]))
    expect("--scan 缺 --out → 退出码 2", run(["--scan"])[0] == 2)
    expect("--export 缺 --contact-ids → 退出码 2", run(["--export", "--out", "x"])[0] == 2)
    expect("--scan 带 --since → 退出码 2",
           run(["--scan", "--out", "x", "--since", "2025-01-01"])[0] == 2)
    expect("--export 带 --account-dir → 退出码 2",
           run(["--export", "--out", "x", "--contact-ids", "a", "--account-dir", "y"])[0] == 2)
    expect("时间写得看不懂 → 退出码 2",
           run(["--export", "--out", "x", "--contact-ids", "a", "--since", "明天"])[0] == 2)
    expect("--last 不是正数 → 退出码 2",
           run(["--export", "--out", "x", "--contact-ids", "a", "--last", "0"])[0] == 2)
    expect("--since 晚于 --until → 退出码 2",
           run(["--export", "--out", "x", "--contact-ids", "a",
                "--since", "2026-02-01", "--until", "2026-01-01"])[0] == 2)
    code, _ev, _err, raw = run(["--help"])
    expect("--help → 退出码 0 且打印了说明",
           code == 0 and "--scan" in raw and "--export" in raw and "退出码" in raw)
    code = run(["-h"])[0]
    expect("-h → 退出码 0", code == 0)

    P("")
    P("== 2. 时间 / 续传点 / 文件名 ==")
    d = datetime.date(2025, 1, 2)
    mid = int(datetime.datetime.combine(d, datetime.time()).timestamp())
    expect("只给日期：--since 算 0 点", E._parse_time("2025-01-02") == mid)
    expect("只给日期：--until 算当天最后一秒", E._parse_time("2025-01-02", end_of_day=True) == mid + DAY - 1)
    expect("带时分秒（空格写法）", E._parse_time("2025-01-02 14:21:05") == mid + 14 * 3600 + 21 * 60 + 5)
    expect("带时分秒（T 写法）", E._parse_time("2025-01-02T14:21:05") == mid + 14 * 3600 + 21 * 60 + 5)
    expect("Unix 秒原样接受", E._parse_time("1735776000") == 1735776000)
    try:
        E._parse_time("2025-13-40")
        bad = False
    except ValueError:
        bad = True
    expect("不存在的日期报错", bad)
    expect("续传点 rowid:123", E._token_to_id("rowid:123") == 123 and E._token_to_id(123) == 123)
    try:
        E._token_to_id("ts:5")
        bad = False
    except ValueError:
        bad = True
    expect("不认识的续传点报错", bad)
    fid = E._file_id("wxid_aaa")
    weird = E._file_id("a/b:c")
    expect("文件名：普通 ID 原样", fid == "wxid_aaa")
    expect("文件名：非法字符被换掉且不撞名",
           "/" not in weird and ":" not in weird and weird != E._file_id("a_b_c"))

    P("")
    P("== 3. refresh 的错误码（直接调，内部步骤打桩）==")
    KEYS = C.KEYS_FILE
    SALT = "11" * 16


    def reset():
        for f in (KEYS,):
            if os.path.isfile(f):
                os.remove(f)


    def restore():
        C.refresh, C.list_accounts = ORIG["refresh"], ORIG["list_accounts"]
        C.find_wechat3_files, C.build_snapshot = ORIG["find_wechat3_files"], ORIG["build_snapshot"]
        K._scan_memory_raw_key, K._find_wechat_pid_windows = ORIG["scan_key"], ORIG["find_pid"]
        K._get_pids_windows, K.decrypt_all = ORIG["pids"], ORIG["decrypt_all"]


    real_refresh = ORIG["refresh"]
    try:
        reset()
        C.list_accounts = lambda xwf=None: []
        C.find_wechat3_files = lambda: None
        r = real_refresh()
        expect("找不到数据目录 → E_NO_ACCOUNT_DIR", r["code"] == "E_NO_ACCOUNT_DIR" and not r["ok"], r.get("code"))
        C.find_wechat3_files = lambda: "X:\\WeChat Files"
        r = real_refresh()
        expect("装的是 3.x → E_VERSION_UNSUPPORTED", r["code"] == "E_VERSION_UNSUPPORTED", r.get("code"))

        r = real_refresh(account_dir=os.path.join(TMP, "没有这个目录"))
        expect("账号目录无效 → E_NO_ACCOUNT_DIR", r["code"] == "E_NO_ACCOUNT_DIR", r.get("code"))

        C.list_accounts = lambda xwf=None: [
            {"name": "wxid_test", "dir": ACCT_REAL, "db_storage": DB_STORAGE, "files": 1, "mtime": 0}]
        K._find_wechat_pid_windows = lambda: None


        def not_running():
            raise RuntimeError("Weixin.exe 未运行")


        K._get_pids_windows = not_running
        r = real_refresh()
        expect("微信没运行 → E_WECHAT_NOT_RUNNING",
               r["code"] == "E_WECHAT_NOT_RUNNING" and "Weixin.exe 未运行" in r["error"], r.get("code"))

        reset()
        K._find_wechat_pid_windows = lambda: 4242
        K._scan_memory_raw_key = lambda db, kf: None          # 扫了但没扫到
        r = real_refresh()
        expect("没取到密钥 → E_KEY_NOT_FOUND", r["code"] == "E_KEY_NOT_FOUND", r.get("code"))


        def key_scan_blows(db, kf):
            raise RuntimeError("内存读不了")


        reset()
        K._scan_memory_raw_key = key_scan_blows
        r = real_refresh()
        expect("微信在运行但取密钥出错 → E_KEY_NOT_FOUND", r["code"] == "E_KEY_NOT_FOUND", r.get("code"))
        K._find_wechat_pid_windows = lambda: None
        r = real_refresh()
        expect("微信没运行且取密钥出错 → E_WECHAT_NOT_RUNNING",
               r["code"] == "E_WECHAT_NOT_RUNNING", r.get("code"))

        reset()
        json.dump({"message\\message_0.db": {"salt": SALT, "enc_key": "00" * 32}},
                  open(KEYS, "w", encoding="utf-8"))
        K.decrypt_all = lambda db, out, kf: (_ for _ in ()).throw(RuntimeError("解密炸了"))
        r = real_refresh()
        expect("已有可用密钥时跳过读取；解密出错 → E_DECRYPT_FAILED",
               r["code"] == "E_DECRYPT_FAILED" and "解密炸了" in r["error"], r.get("code"))

        K.decrypt_all = lambda db, out, kf: {"success": 1, "failed": 0, "total": 1}


        def snap_blows(db_storage, decrypt_dir, progress=None):
            raise RuntimeError("组装炸了")


        C.build_snapshot = snap_blows
        r = real_refresh()
        expect("组装快照出错 → E_SNAPSHOT_FAILED", r["code"] == "E_SNAPSHOT_FAILED", r.get("code"))

        C.build_snapshot = lambda db_storage, decrypt_dir, progress=None: {"copied": 1, "account": "wxid_test"}
        r = real_refresh()
        expect("一切正常 → ok 且没有错误码", r["ok"] and r["code"] == "" and r["account_dir"] == ACCT_REAL, r)
        r = real_refresh(account_dir=ACCT_REAL + os.sep)
        expect("指定账号目录（带结尾斜杠也能用）→ ok",
               r["ok"] and r["account_dir"] == ACCT_REAL and r["account"] == "wxid_test", r)
    finally:
        restore()
        reset()

    # ------------------------------------------------------------ --scan
    P("")
    P("== 4. --scan 失败时 ==")
    OUT = os.path.join(TMP, "out_scan_fail")
    code, ev, _err, _raw = run(["--scan", "--out", OUT, "--account-dir", os.path.join(TMP, "没这个账号")])
    st = load(OUT, "progress.json")
    expect("退出码 1", code == 1)
    expect("progress.json 记下阶段和错误码", st["stage"] == "error" and st["error_code"] == "E_NO_ACCOUNT_DIR", st)
    expect("stdout 最后一行是 error 事件", ev[-1]["event"] == "error" and ev[-1]["code"] == "E_NO_ACCOUNT_DIR", ev[-1:])
    expect("没写 contacts.json", not os.path.exists(os.path.join(OUT, "contacts.json")))
    expect("写了 engine.log", os.path.isfile(os.path.join(OUT, "engine.log")))

    P("")
    P("== 5. --scan 走真 refresh（取密钥后的步骤打桩）==")
    reset()
    json.dump({"message\\message_0.db": {"salt": SALT, "enc_key": "00" * 32}},
              open(KEYS, "w", encoding="utf-8"))
    C.list_accounts = lambda xwf=None: [
        {"name": "wxid_me_ab12", "dir": ACCT, "db_storage": DB_STORAGE, "files": 1, "mtime": 0}]


    def fake_decrypt(db, out, kf):
        K._print("=" * 60)
        K._print("找到 4 个数据库文件\n")
        for rel in ("a.db", "b.db", "c.db", "d.db"):
            if rel == "d.db":
                K._print("SKIP: d.db (无密钥)")
                continue
            K._print("解密: %s (1.0MB) ..." % rel, end=" ")
            K._print("  HMAC OK, 256 pages")
            K._print("  进度: 128/256 (50.0%)")
            K._print("  OK! 表: t1, t2")
        K._print("结果: 3 成功, 1 失败, 共 4 个")
        return {"success": 3, "failed": 1, "total": 4}


    K.decrypt_all = fake_decrypt
    C.build_snapshot = lambda db_storage, decrypt_dir, progress=None: {"copied": 8, "account": "wxid_me"}
    OUT = os.path.join(TMP, "out_scan_real")
    print_before = K._print
    code, ev, _err, _raw = run(["--scan", "--out", OUT])
    restore()
    stages = [e["stage"] for e in ev if e.get("event") == "progress"]
    stages = [s for i, s in enumerate(stages) if i == 0 or s != stages[i - 1]]     # 去掉连续重复
    pcts = [e["percent"] for e in ev if e.get("event") == "progress"]
    expect("退出码 0", code == 0)
    expect("阶段依次走过 解密 → 快照 → 建索引 → 完成（密钥可复用所以没有取密钥这一步）",
           stages == ["starting", "decrypt", "snapshot", "indexing", "done"], stages)
    expect("进度百分比只增不减", pcts == sorted(pcts) and pcts[-1] == 100, pcts)
    log_text = open(os.path.join(OUT, "engine.log"), encoding="utf-8").read()
    expect("wcdb_key 的日志被接住并留档",
           "解密: c.db (1.0MB)" in log_text and "假扫描" not in log_text and "当前账号目录" in log_text)
    expect("stdout 里只有 JSON 行（引擎日志没漏进来）",
           all(not ln.strip() or ln.startswith("{") for ln in _raw.splitlines()),
           [ln for ln in _raw.splitlines() if ln.strip() and not ln.startswith("{")][:3])
    expect("用完把 wcdb_key._print 还原回去", K._print is print_before)
    expect("stdout 最后一行是 done 事件", ev[-1]["event"] == "done" and ev[-1]["exit_code"] == 0, ev[-1:])
    doc = load(OUT, "contacts.json")
    expect("progress.json 最后是完成态", load(OUT, "progress.json")["stage"] == "done")
    expect("没留下 .tmp 文件", not any(f.endswith(".tmp") for f in os.listdir(OUT)))

    P("")
    P("== 6. contacts.json 内容 ==")
    cs = doc["contacts"]
    by = {c["contact_id"]: c for c in cs}
    expect("有记录的 4 个联系人都在（没聊过的不列）", doc["total_contacts"] == 4 and "wxid_empty" not in by, list(by))
    expect("按最后聊天时间倒序", [c["contact_id"] for c in cs] == ["wxid_bbb", "12345@chatroom", "wxid_aaa", "gh_service"],
           [c["contact_id"] for c in cs])
    expect("有 scan_id / scanned_at / account",
           len(doc["scan_id"]) == 36
           and datetime.datetime.fromisoformat(doc["scanned_at"]).utcoffset()
           == datetime.datetime.now().astimezone().utcoffset(), doc["scanned_at"])
    expect("账号信息", doc["account"]["wxid"] == "wxid_me" and doc["account"]["nickname"] == "我自己"
           and doc["account"]["data_dir"] == ACCT, doc["account"])
    a = by["wxid_aaa"]
    expect("昵称和备注分开给", a["nickname"] == "李哥" and a["remark"] == "李哥-思域", a)
    expect("消息数 / 语音数（按低 32 位算）/ 图片数（高位带子类型也算）",
           (a["msg_count"], a["voice_count"], a["image_count"]) == (8, 2, 1), a)
    expect("类型与是否好友", a["type"] == "single" and a["is_friend"] is True
           and by["12345@chatroom"]["type"] == "group" and by["gh_service"]["is_friend"] is False)
    expect("首末消息时间带时区",
           a["first_msg_at"] == E._iso(T0) and a["last_msg_at"] == E._iso(T0 + 420), (a["first_msg_at"], a["last_msg_at"]))
    now = int(datetime.datetime.now().timestamp())
    expect("断联天数（允许差 1 秒边界）",
           abs(by["wxid_bbb"]["inactive_days"] - (now - T0 - DAY * 95 - 60) // DAY) <= 1,
           by["wxid_bbb"]["inactive_days"])
    expect("最后一条摘要：取最新一条、压成一行、我发的",
           a["last_msg_preview"] == "多个 空格 的文本" and a["last_msg_sender"] == "me", a["last_msg_preview"])
    expect("群里最后一条是群友发的 → them", by["12345@chatroom"]["last_msg_sender"] == "them")
    expect("解密有库失败时给出警告", len(doc["warnings"]) == 1 and "1 个数据库" in doc["warnings"][0], doc["warnings"])

    # ------------------------------------------------------------ --export
    P("")
    P("== 7. --export 整个导出 ==")
    C.refresh = fake_refresh_ok()
    OUT = os.path.join(TMP, "out_export")
    ids = "wxid_aaa, wxid_bbb"
    code, ev, _err, _raw = run(["--export", "--out", OUT, "--contact-ids", ids])
    res = load(OUT, "export-result.json")
    expect("退出码 0", code == 0)
    expect("stdout 最后一行是 done 事件", ev[-1]["event"] == "done" and ev[-1]["exit_code"] == 0, ev[-1:])
    expect("汇总：人数 / 消息数 / 媒体计数",
           res["contact_ids"] == ["wxid_aaa", "wxid_bbb"] and res["exported_messages"] == 10
           and res["media"]["voice_files"] == 1 and res["media"]["voice_missing"] == 1
           and res["media"]["image_marks"] == 1 and res["media"]["file_marks"] == 1,
           (res["contact_ids"], res["exported_messages"], res["media"]))
    expect("没有错误", res["errors"] == [])
    per = res["per_contact"]
    expect("有语音没音频 → partial；其余 ok",
           [p["status"] for p in per] == ["partial", "ok"] and per[0]["voice_missing"] == 1,
           [(p["status"], p["voice_missing"]) for p in per])
    expect("时间范围与续传点",
           per[0]["message_range"] == [E._iso(T0), E._iso(T0 + 420)] and per[0]["resume_token"] == "rowid:8"
           and per[1]["resume_token"] == "rowid:2", per)
    expect("文件路径相对 --out", per[0]["file"] == os.path.join("messages", "wxid_aaa.json")
           and res["media"]["media_dir"] == os.path.join("media", ""), per[0]["file"])
    expect("输出目录自动建出来了", os.path.isdir(os.path.join(OUT, "messages")) and os.path.isdir(os.path.join(OUT, "media")))

    ma = load(OUT, per[0]["file"])
    msgs = ma["messages"]
    expect("联系人文件的抬头与条数", ma["contact_id"] == "wxid_aaa" and ma["nickname"] == "李哥"
           and ma["remark"] == "李哥-思域" and ma["type"] == "single" and ma["message_count"] == 8)
    expect("消息按时间正序、local_id 递增", [m["local_id"] for m in msgs] == list(range(1, 9)))
    expect("类型：文本/图片/语音/文件/链接",
           [m["type"] for m in msgs] == ["text", "text", "image", "voice", "voice", "file", "link", "text"],
           [m["type"] for m in msgs])
    expect("media_type：none/voice/image_mark/file",
           [m["media_type"] for m in msgs] == ["none", "none", "image_mark", "voice", "voice", "file", "none", "none"])
    expect("谁发的（sender_name 沿用界面里的叫法：自己叫「我」）",
           [m["sender"] for m in msgs] == ["them", "me", "them", "them", "me", "them", "them", "me"]
           and msgs[1]["sender_name"] == "我" and msgs[0]["sender_name"] == "李哥-思域",
           [(m["sender"], m["sender_name"]) for m in msgs])
    expect("文本：去掉发送者前缀、压掉多余空格",
           msgs[0]["content"] == "你好，在吗" and msgs[7]["content"] == "多个 空格 的文本", msgs[0]["content"])
    expect("时间带时区", msgs[0]["sent_at"] == E._iso(T0))
    expect("语音：时长、标记、已有转写文字单独给",
           msgs[3]["voice"] == {"duration_sec": 3.2, "transcript": ""} and msgs[3]["content"] == "[语音 3.2秒]"
           and msgs[4]["content"] == "[语音 1.5秒]", (msgs[3]["voice"], msgs[3]["content"]))
    vrel = os.path.join("media", "voice_1001.silk")
    expect("有音频的语音给了文件，没有的给 null",
           msgs[3]["media_file"] == vrel and msgs[4]["media_file"] is None, (msgs[3]["media_file"], msgs[4]["media_file"]))
    with open(os.path.join(OUT, vrel), "rb") as f:
        expect("语音文件内容与库里的一致", f.read() == VOICE)

    P("")
    P("== 8. --export 增量、时间范围、只取最新 ==")


    def export(tag, out_name, extra, want_ids, want_status=None, want_token=None, want_range=True):
        o = os.path.join(TMP, out_name)
        c, e, _err, _raw = run(["--export", "--out", o, "--contact-ids", "wxid_aaa"] + extra)
        r = load(o, "export-result.json")
        p = r["per_contact"][0]
        got = [m["local_id"] for m in load(o, p["file"])["messages"]] if p["file"] else []
        expect("%s → 消息 %s、续传点 %s" % (tag, got, p["resume_token"]),
               c == 0 and got == want_ids and p["resume_token"] == want_token
               and (want_status is None or p["status"] == want_status)
               and ((p["message_range"] is not None) == want_range),
               (c, got, p["resume_token"], p["status"], p["message_range"]))
        return r, p


    def resume_file(obj, name):
        p = os.path.join(TMP, name)
        json.dump(obj, open(p, "w", encoding="utf-8"))
        return p


    export("续传点 rowid:6", "out_resume1", ["--resume-file", resume_file({"wxid_aaa": "rowid:6"}, "r1.json")],
           [7, 8], want_token="rowid:8")
    export("续传点写成裸数字 6", "out_resume2", ["--resume-file", resume_file({"wxid_aaa": 6}, "r2.json")],
           [7, 8], want_token="rowid:8")
    export("已经到头（续传点 rowid:8）", "out_resume3",
           ["--resume-file", resume_file({"wxid_aaa": "rowid:8", "别人": 3}, "r3.json")],
           [], want_token="rowid:8", want_range=False)
    expect("到头时不写空文件", load(os.path.join(TMP, "out_resume3"), "export-result.json")["per_contact"][0]["file"] is None)

    d0 = datetime.date.fromtimestamp(T0).isoformat()


    def at(sec):
        return datetime.datetime.fromtimestamp(T0 + sec).strftime("%Y-%m-%d %H:%M:%S")


    export("--since 只给日期（当天 0 点起）", "out_since1", ["--since", d0], list(range(1, 9)), want_token="rowid:8")
    export("--until 只给日期（含当天）", "out_until1", ["--until", d0], list(range(1, 9)), want_token="rowid:8")
    export("--since 带时分秒", "out_since2", ["--since", at(300)], [6, 7, 8], want_token="rowid:8")
    export("--until 带时分秒", "out_until2", ["--until", at(180)], [1, 2, 3, 4], want_token="rowid:4")
    export("--since + --until", "out_range", ["--since", at(120), "--until", at(300)], [3, 4, 5, 6], want_token="rowid:6")
    export("范围里一条都没有", "out_none", ["--since", "2099-01-01"], [], want_token=None, want_range=False)
    export("--last 2（最新两条，仍然正序）", "out_last", ["--last", "2"], [7, 8], want_token="rowid:8")

    P("")
    P("== 9. --export 出错时 ==")
    OUT = os.path.join(TMP, "out_partial")
    code, ev, _err, _raw = run(["--export", "--out", OUT, "--contact-ids", "wxid_aaa,nope"])
    res = load(OUT, "export-result.json")
    expect("有人不存在 → 退出码 3 + E_EXPORT_PARTIAL",
           code == 3 and res["errors"][0]["code"] == "E_EXPORT_PARTIAL"
           and [p["status"] for p in res["per_contact"]] == ["partial", "failed"]
           and "没有这个联系人" in res["per_contact"][1]["error"], (code, res["errors"]))
    expect("成功的那个人照常导出", res["exported_messages"] == 8 and os.path.isfile(os.path.join(OUT, res["per_contact"][0]["file"])))
    expect("这种情况下 stdout 最后是 done（带 exit_code 3）", ev[-1]["event"] == "done" and ev[-1]["exit_code"] == 3, ev[-1:])

    OUT = os.path.join(TMP, "out_allfail")
    code, ev, _err, _raw = run(["--export", "--out", OUT, "--contact-ids", "nope,alsonope"])
    res = load(OUT, "export-result.json")
    expect("全部失败 → 退出码 1 + E_EXPORT_FAILED",
           code == 1 and res["errors"][-1]["code"] == "E_EXPORT_FAILED" and ev[-1]["event"] == "error", (code, res["errors"]))

    OUT = os.path.join(TMP, "out_bad_resume")
    expect("续传点文件不是 JSON 对象 → 退出码 2",
           run(["--export", "--out", OUT, "--contact-ids", "wxid_aaa",
                "--resume-file", resume_file([1, 2], "bad.json")])[0] == 2)
    expect("续传点文件不存在 → 退出码 2",
           run(["--export", "--out", OUT, "--contact-ids", "wxid_aaa",
                "--resume-file", os.path.join(TMP, "不存在.json")])[0] == 2)
    open(os.path.join(TMP, "a.txt"), "w").close()          # 先放一个同名文件，目录就建不出来
    expect("输出目录建不出来 → 退出码 1",
           run(["--export", "--out", os.path.join(TMP, "a.txt", "deeper"),
                "--contact-ids", "wxid_aaa"])[0] == 1)

    P("")
    P("== 10. 没有快照时 ==")
    away = SNAP + ".away"
    os.rename(SNAP, away)
    try:
        OUT = os.path.join(TMP, "out_nosnap")
        code, ev, _err, _raw = run(["--export", "--out", OUT, "--contact-ids", "wxid_aaa"])
        st = load(OUT, "progress.json")
        expect("没快照 → 退出码 1 + E_NO_SNAPSHOT",
               code == 1 and ev[-1]["code"] == "E_NO_SNAPSHOT" and st["error_code"] == "E_NO_SNAPSHOT", (code, ev[-1:]))
    finally:
        os.rename(away, SNAP)

    P("")
    P("== 11. 解密进度解析（直接喂日志行）==")
    got = []
    tr = E.DecryptTracker(lambda s: None, got.append)
    tr("找到 3 个数据库文件\n")
    tr("=" * 60)
    tr("解密: a.db (0.1MB) ...", end=" ")
    tr("  HMAC OK, 12 pages")
    tr("  OK! 表: t1")
    tr("解密: b.db (50.0MB) ...", end=" ")
    tr("  HMAC OK, 12800 pages")
    tr("  进度: 6400/12800 (50.0%)")
    tr("  进度: 12800/12800 (100.0%)")
    tr("  OK! 表: t2")
    tr("SKIP: nokey.db (无密钥)")
    tr.close()
    expect("进度按「已完成的库 + 当前库的零头」走",
           [round(g * 3, 6) for g in got] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.5, 2.0, 2.0, 3.0, 3.0], got)

    got2 = []
    tr2 = E.DecryptTracker(lambda s: None, got2.append)
    tr2("找到 1 个数据库文件\n")
    tr2("解密: c.db (1.0MB) ...", end=" ")
    tr2("  [ERROR] Page 1 HMAC 验证失败! salt: 00")
    tr2.close()
    expect("解密失败的库也算走完", tr2.done == 1 and got2[-1] == 1.0, (tr2.done, got2))

    got3 = []
    tr3 = E.DecryptTracker(lambda s: None, got3.append)
    tr3("解密: c.db (1.0MB) ...", end=" ")
    tr3.close()
    expect("解密到一半被打断：最后一个库也算走完", tr3.done == 1 and got3[-1] == 0.0, (tr3.done, got3))

    P("")
    P("== 12. 图形界面没被带坏（离屏，仍用假快照）==")
    from PyQt6.QtWidgets import QApplication
    import main as M
    app = QApplication([])
    w = M.MainWindow(auto=False)      # auto=True 是 150ms 后才加载，自检里直接调 bootstrap
    w.show()
    w.bootstrap()
    app.processEvents()
    expect("界面读到 4 个会话", len(w.chats) == 4 and w.stack.currentIndex() == 1, len(w.chats))
    d = os.path.join(TMP, "gui_export")
    os.makedirs(d, exist_ok=True)
    kinds_ok = True
    for c in w.chats:
        w.load_preview(c)
        r = w.vault.export(c, fmt=("md", "html", "txt", "docx"), out_dir=d)
        kinds_ok = kinds_ok and len(r["paths"]) == 4 and r["count"] == c["count"]
    expect("预览 + 四种格式导出都正常", kinds_ok)
    rm = w.vault.export_many(w.chats[:3], fmt=("docx", "txt"), out_dir=d)
    expect("批量导出正常", rm["ok"] and rm["total"] == 3 and len(rm["files"]) == 6, (rm["ok"], rm["total"]))
    w.vault.close()
    w.close()

except Exception:
    P("")
    P("SELFTEST_FAIL")
    P(traceback.format_exc())
    fails.append("异常")

P("")
P("共 %d 项没通过" % len(fails))
for f in fails:
    P("   - " + f)
P("ENGINECLI_" + ("OK" if not fails else "FAIL"))
open(os.path.join(tempfile.gettempdir(), "wx_enginecli.txt"), "w", encoding="utf-8").write("\n".join(out_lines))
sys.exit(0 if not fails else 1)
