# -*- coding: utf-8 -*-
"""模拟一台全新电脑：本地 vault 为空，从零跑一次完整首次扫描流程。

不影响现有快照 —— LOCALAPPDATA 被重定向到临时目录。
"""
import os
import sys
import json
import shutil
import tempfile
import time

ROOT = os.path.dirname(os.path.abspath(__file__))
TMP = os.path.join(tempfile.gettempdir(), "wx_fresh_test")
LOG = os.path.join(tempfile.gettempdir(), "wx_fresh.txt")

shutil.rmtree(TMP, ignore_errors=True)
os.makedirs(TMP, exist_ok=True)
os.environ["LOCALAPPDATA"] = TMP          # 必须在 import vault_core 之前
os.environ["WXGUI_FRESH_TEST"] = "1"

sys.path.insert(0, ROOT)

out = []


def P(*a):
    s = " ".join(str(x) for x in a)
    out.append(s)
    print(s, flush=True)
    try:
        with open(LOG, "w", encoding="utf-8") as f:
            f.write("\n".join(out))
    except Exception:
        pass


try:
    import vault_core as C

    P("== 模拟全新电脑 ==")
    P("LOCALAPPDATA ->", os.environ["LOCALAPPDATA"])
    P("VAULT_DIR    ->", C.VAULT_DIR)
    P("快照目录是否存在:", os.path.isdir(C.SNAPSHOT_DIR))

    st = C.snapshot_state()
    P("快照就绪:", st["ready"], "| 原因:", st["reason"], "| 缺:", st["missing"])

    P("")
    P("== 导出目录：D 盘存在 vs 不存在 ==")
    P("  本机默认 ->", C.default_export_dir())
    C._PREFERRED_EXPORT_DIR = r"Z:\不存在的盘\导出"
    P("  无 D 盘时回退 ->", C.default_export_dir())

    P("")
    P("== 定位微信数据目录（换电脑后路径不同）==")
    xwf = C.find_xwechat_files()
    P("xwechat_files ->", xwf)
    for a in C.list_accounts(xwf):
        P("   账号目录: %-28s 库文件 %3d  最后写入 %s"
          % (a["name"], a["files"], time.strftime("%Y-%m-%d %H:%M", time.localtime(a["mtime"]))))

    P("")
    P("== 完整刷新：取密钥 → 解密 → 组装快照 ==")
    t0 = time.time()
    res = C.refresh(progress=lambda t, d, tot: None, log=lambda m: P("    " + m))
    P("耗时 %.1fs" % (time.time() - t0))
    P("ok:", res.get("ok"), "| account:", res.get("account"))
    if res.get("error"):
        P("ERROR:", res["error"])
    d = res.get("decrypted")
    if isinstance(d, dict):
        P("解密摘要:", json.dumps({k: v for k, v in list(d.items())[:3]}, ensure_ascii=False)[:240])

    if not res.get("ok"):
        P("FRESH_FAIL")
        raise SystemExit(1)

    st2 = C.snapshot_state()
    P("")
    P("刷新后 → 快照就绪:", st2["ready"], "| manifest 账号:", st2["account"])
    mf = json.load(open(os.path.join(C.SNAPSHOT_DIR, "snapshot-manifest.json"), encoding="utf-8"))
    P("manifest:", json.dumps(mf, ensure_ascii=False))

    P("")
    P("== 本人身份识别与导出校验 ==")
    v = C.Vault()
    P("Vault.me ->", v.me)
    chats = v.list_chats(use_cache=False)
    P("会话数: %d （群 %d / 单聊 %d）"
      % (len(chats), sum(1 for c in chats if c["kind"] == "group"),
         sum(1 for c in chats if c["kind"] == "contact")))
    P("Top5:", [(c["name"][:12], c["count"]) for c in chats[:5]])

    tgt = next((c for c in chats if c["count"]), None)
    if tgt:
        msgs = v.messages(tgt)
        mine = sum(1 for m in msgs if m["me"])
        P("%s: %d 条，我发出 %d，对方 %d" % (tgt["name"][:12], len(msgs), mine, len(msgs) - mine))
        for m in msgs[:4]:
            P("    %-6s me=%-5s %s" % (m["who"][:6], m["me"], (m["text"] or "")[:30]))
    else:
        P("没有可校验的会话")

    P("")
    P("== 导出落盘 ==")
    r = v.export(chats[0], fmt=("md", "html"), out_dir=os.path.join(TMP, "out"))
    P("导出「%s」%d 条 →" % (chats[0]["name"][:16], r["count"]))
    for k, p in r["paths"].items():
        P("    %-4s %9s B  %s" % (k, format(os.path.getsize(p), ","), os.path.basename(p)))
    P("全新电脑首次使用链路 OK")
except SystemExit:
    raise
except Exception:
    import traceback
    P("EXCEPTION:")
    P(traceback.format_exc())
    P("FRESH_FAIL")
