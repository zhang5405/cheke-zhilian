# -*- coding: utf-8 -*-
"""验证密钥复用与失效检测。"""
import os
import sys
import json
import shutil
import tempfile
import time

ROOT = os.path.dirname(os.path.abspath(__file__))
TMP = os.path.join(tempfile.gettempdir(), "wx_keyreuse_test")
shutil.rmtree(TMP, ignore_errors=True)
os.makedirs(TMP, exist_ok=True)
os.environ["LOCALAPPDATA"] = TMP

sys.path.insert(0, ROOT)
import vault_core as C

out = []


def P(*a):
    s = " ".join(str(x) for x in a)
    out.append(s)
    print(s, flush=True)


# 这是需要真实数据的手工验证脚本，路径从环境变量取：
#   WX_DB_STORAGE  微信数据库目录，形如 D:\xwechat_files\wxid_xxx\db_storage
#   WX_KEYS_JSON   已经扫描出来的密钥文件，形如 %LOCALAPPDATA%\YichenWeChatVault\all_keys.json
DB = os.environ.get("WX_DB_STORAGE", "")
REAL_KEYS = os.environ.get("WX_KEYS_JSON", "")
if not (DB and REAL_KEYS):
    print("SKIP：没设置 WX_DB_STORAGE / WX_KEYS_JSON，跳过需要真实数据的验证。")
    sys.exit(0)
if not (os.path.isdir(DB) and os.path.isfile(REAL_KEYS)):
    print("SKIP：WX_DB_STORAGE 或 WX_KEYS_JSON 指向的路径不存在。")
    sys.exit(0)

P("== 1. 密钥有效性判定 ==")
P("   真实密钥 vs 真实数据库 ->", C.keys_match_db(DB, REAL_KEYS), "（期望 True）")

# 伪造一份「别的电脑的密钥」
fake = os.path.join(TMP, "fake_keys.json")
src = json.load(open(REAL_KEYS, encoding="utf-8"))
bad = {}
for k, v in src.items():
    if isinstance(v, dict):
        v = dict(v)
        v["salt"] = "00" * 16
    bad[k] = v
json.dump(bad, open(fake, "w", encoding="utf-8"), ensure_ascii=False)
P("   伪造密钥（salt 全 0） ->", C.keys_match_db(DB, fake), "（期望 False）")

P("")
P("== 2. 隔离环境连续两次 refresh ==")
logs = []
res1 = C.refresh(progress=lambda *a: None, log=lambda m: logs.append(m))
P("   第 1 次：ok=%s account=%s" % (res1.get("ok"), res1.get("account")))
for m in logs:
    P("      " + m)

logs2 = []
t0 = time.time()
res2 = C.refresh(progress=lambda *a: None, log=lambda m: logs2.append(m))
dt = time.time() - t0
P("   第 2 次：ok=%s 耗时 %.1fs" % (res2.get("ok"), dt))
for m in logs2:
    P("      " + m)

skipped = any("已有可用密钥" in m for m in logs2)
P("")
P("复用生效（第 2 次跳过密钥扫描）:", skipped)

P("")
P("== 3. 密钥失效后能否自动重取 ==")
kf = os.path.join(TMP, "YichenWeChatVault", "all_keys.json")
json.dump(bad, open(kf, "w", encoding="utf-8"), ensure_ascii=False)
logs3 = []
res3 = C.refresh(progress=lambda *a: None, log=lambda m: logs3.append(m))
P("   ok=%s account=%s" % (res3.get("ok"), res3.get("account")))
for m in logs3:
    P("      " + m)
rescanned = any("不匹配" in m for m in logs3)
P("   侦测到失效并重新扫描:", rescanned)

P("")
ok = (C.keys_match_db(DB, REAL_KEYS) and not C.keys_match_db(DB, fake)
      and res1.get("ok") and res2.get("ok") and skipped and rescanned and res3.get("ok"))
P("KEYREUSE_" + ("OK" if ok else "FAIL"))
open(os.path.join(tempfile.gettempdir(), "wx_keyreuse.txt"), "w", encoding="utf-8").write("\n".join(out))
