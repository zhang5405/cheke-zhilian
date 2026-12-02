# -*- coding: utf-8 -*-
"""生成主程序做端到端测试用的虚构素材：一份联系人清单、一份引擎导出目录。

全是编的联系人，一个真名都没有。做法和 test_engine_cli.py 一样：在临时目录里造一份
假快照，把 LOCALAPPDATA 指过去，让引擎对着它干活，真实的微信数据碰都不碰。

    python make_fixtures.py

产出（都在这个目录下）：
    contacts.json     扫描会得到的东西（手工按引擎的索引逻辑拼的，因为 --scan 一定会先
                      去解密真实数据库，没法对着假快照跑）
    export/           引擎 --export 的真实产出：export-result.json、messages/、media/
"""
import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))                 # 项目根：客户建档匹配\
TOOL = os.path.join(ROOT, "微信记录导出工具")
sys.stdout.reconfigure(encoding="utf-8")

# 时间基准：150 天前的 0 点
import datetime
DAY = 86400
T0 = int(datetime.datetime.combine(datetime.date.today() - datetime.timedelta(days=150), datetime.time()).timestamp())

SANDBOX = os.path.join(tempfile.gettempdir(), "zcode_fixture_sandbox")
LOCAL = os.path.join(SANDBOX, "LocalAppData")
os.environ["LOCALAPPDATA"] = LOCAL          # 引擎的路径都是导入时按 LOCALAPPDATA 算的
SNAP = os.path.join(LOCAL, "YichenWeChatVault", "snapshot")
shutil.rmtree(SANDBOX, ignore_errors=True)

ME, AAA, BBB, CCC, ROOM, MEMBER, SERVICE = "wxid_me", "wxid_aaa", "wxid_bbb", "wxid_ccc", "wxid_ddd", "12345@chatroom", "wxid_member"
VOICE = b"\x02#!SILK_V3" + bytes(range(256)) * 4


def mk(username, rows):
    """rows: (local_id, server_id, local_type, 发送者 rowid, 时间, 内容)"""
    t = "Msg_" + hashlib.md5(username.encode()).hexdigest()
    con.execute("CREATE TABLE [%s] (local_id INTEGER PRIMARY KEY, server_id INTEGER, local_type INTEGER, "
                "real_sender_id INTEGER, create_time INTEGER, message_content TEXT)" % t)
    con.executemany("INSERT INTO [%s] VALUES (?, ?, ?, ?, ?, ?)" % t, rows)


for rel in ("contact/contact.db", "favorite/favorite.db", "session/session.db", "sns/sns.db",
            "message/message_resource.db", "message/message_0.db", "message/biz_message_0.db", "message/media_0.db"):
    p = os.path.join(SNAP, rel.replace("/", os.sep))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    sqlite3.connect(p).close()
json.dump({"snapshot_id": "fixture", "account_username": ME, "account_dir": ME + "_abcd"},
          open(os.path.join(SNAP, "snapshot-manifest.json"), "w", encoding="utf-8"), ensure_ascii=False)

cc = sqlite3.connect(os.path.join(SNAP, "contact", "contact.db"))
cc.execute("CREATE TABLE contact (id INTEGER PRIMARY KEY, username TEXT, local_type INTEGER, delete_flag INTEGER, "
           "verify_flag INTEGER, remark TEXT, nick_name TEXT)")
cc.executemany("INSERT INTO contact (username, local_type, delete_flag, verify_flag, remark, nick_name) VALUES (?, ?, 0, ?, ?, ?)", [
    (ME, 1, 0, "", "我自己"),
    (AAA, 1, 0, "李哥-思域", "李哥"),
    (BBB, 1, 0, "", "王姐"),
    (CCC, 1, 0, "张师傅-凯美瑞", "张师傅"),
    (ROOM, 0, 0, "", "车友群"),
    (SERVICE, 0, 24, "", "某服务号"),
    ("wxid_nochat", 1, 0, "", "没聊过的人"),
])
cc.commit()
cc.close()

con = sqlite3.connect(os.path.join(SNAP, "message", "message_0.db"))
con.execute("CREATE TABLE Name2Id (user_name TEXT PRIMARY KEY, is_session INTEGER)")
for i, u in enumerate([ME, AAA, BBB, CCC, MEMBER], 1):      # rowid 依次是 1..5
    con.execute("INSERT INTO Name2Id (rowid, user_name, is_session) VALUES (?, ?, 0)", (i, u))
mk(AAA, [
    (1, 0, 1, 2, T0, "wxid_aaa:\n你好，在吗"),
    (2, 0, 1, 1, T0 + 60, "在的哥，最近在看什么车"),
    (3, 0, (5 << 32) | 3, 2, T0 + 120, ""),
    (4, 1001, 34, 2, T0 + 180, '<msg><voicemsg voicelength="3200"/></msg>'),
    (5, 1002, 34, 1, T0 + 240, '<msg><voicemsg voicelength="1500"/></msg>'),
    (6, 0, 49, 2, T0 + 300, "<msg><appmsg><title>合同.pdf</title><type>6</type></appmsg></msg>"),
    (7, 0, 49, 2, T0 + 360, "<msg><appmsg><title>看车攻略</title><type>5</type></appmsg></msg>"),
    (8, 0, 1, 1, T0 + 420, "  多个   空格  的文本 "),
])
mk(BBB, [
    (1, 0, 1, 3, T0 + DAY * 145, "预算八万以内"),
    (2, 0, 1, 1, T0 + DAY * 145 + 60, "好的王姐"),
])
mk(CCC, [
    (1, 0, 1, 4, T0 + DAY * 120, "白色那台还有吗"),
    (2, 0, 1, 1, T0 + DAY * 120 + 30, "还在，周末来看"),
    (3, 1003, 34, 4, T0 + DAY * 120 + 60, '<msg><voicemsg voicelength="9000"/></msg>'),
])
mk(ROOM, [
    (1, 0, 1, 5, T0 + DAY * 100, "wxid_member:\n群里说话"),
    (2, 0, 1, 1, T0 + 50, "wxid_me:\n我最早说的一句"),
])
mk(SERVICE, [(i, 0, 1, 0, T0 + 10 + i, "通知 %d" % i) for i in range(3)])
con.commit()
con.close()

vv = sqlite3.connect(os.path.join(SNAP, "message", "media_0.db"))
vv.execute("CREATE TABLE VoiceInfo (chat_name_id INTEGER, create_time INTEGER, local_id INTEGER, svr_id INTEGER, "
           "voice_data BLOB, data_index TEXT)")
vv.execute("INSERT INTO VoiceInfo VALUES (0, ?, 0, 1001, ?, '0')", (T0 + 180, VOICE))
vv.execute("INSERT INTO VoiceInfo VALUES (0, ?, 0, 1003, ?, '0')", (T0 + DAY * 120 + 60, VOICE + b"\x00\x01\x02"))
vv.commit()
vv.close()

# ---- 1. 联系人清单：调用引擎自己的索引函数对着假快照生成 ----
sys.path.insert(0, TOOL)
import engine_cli as E          # noqa: E402  前面已经把 LOCALAPPDATA 指到沙箱了
import vault_core as C          # noqa: E402
vault = C.Vault()
names = E._contact_names(vault)
me = vault.me
now = int(datetime.datetime.now().timestamp())
items = [E._contact_item(vault, chat, names, now)
         for chat in sorted(vault.list_chats(), key=lambda c: -(c.get("last") or 0))]
vault.close()
contacts = {
    "protocol_version": 1, "scan_id": "fixture-scan",
    "account": {"wxid": me, "nickname": names.get(me, ("", ""))[0], "data_dir": "fixture"},
    "scanned_at": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
    "total_contacts": len(items), "contacts": items, "warnings": [],
}
json.dump(contacts, open(os.path.join(HERE, "contacts.json"), "w", encoding="utf-8"), ensure_ascii=False, indent=1)

# ---- 2. 导出目录：真的跑一遍引擎的 --export（只读假快照，不解密真实库）----
out = os.path.join(HERE, "export")
shutil.rmtree(out, ignore_errors=True)
ids = ",".join(c["contact_id"] for c in items)
r = subprocess.run([sys.executable, "engine_cli.py", "--export", "--out", out, "--contact-ids", ids],
                   cwd=TOOL, capture_output=True)
rc = r.returncode
# 引擎日志里只有沙箱路径，不需要留
for name in ("progress.json", "engine.log"):
    try:
        os.remove(os.path.join(out, name))
    except OSError:
        pass
shutil.rmtree(SANDBOX, ignore_errors=True)

print("contacts.json：%d 个联系人" % len(items))
print("export/：退出码 %d，文件 %s" % (rc, sorted(os.listdir(out))))
if rc != 0:
    print(r.stderr.decode("utf-8", "replace")[-600:])
    sys.exit(1)
