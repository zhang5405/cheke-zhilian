# -*- coding: utf-8 -*-
"""
微信记录导出 —— 命令行引擎（供「车客智联」主程序以 sidecar 方式调用）

不启界面，只靠 --out 目录里的文件和退出码通信：

  --scan    只建索引、不导消息
            → <out>/contacts.json                  联系人清单
  --export  按联系人选择性导出（--contact-ids 指定人；--since/--until 圈时间；
            --resume-file 按人增量续传；--last N 只取最新几条，预览用）
            → <out>/messages/<contact_id>.json     每个联系人一个文件
            → <out>/media/voice_<server_id>.silk   语音的原始音频
            → <out>/export-result.json             汇总

两种命令都会把进度写到 <out>/progress.json（整文件替换，可轮询）、把引擎日志写到
<out>/engine.log，并往 stdout 写 JSON 行（{"event": "progress"|"done"|"error", ...}）。
打包成窗口程序后调用方不一定拿得到 stdout，以 progress.json 和结果文件为准。

结果文件里的路径都相对 --out（如 messages\\wxid_aaa.json、media\\voice_123.silk），
时间都是带时区的 ISO 8601。引擎只往 --out 里写、不删任何东西；contacts.json、
messages/、media/ 都是明文，调用方导入完该清就清。

调用方以结果文件为准，别只看退出码：引擎被安全软件之类的外部程序强行结束时，
退出码可能仍是 0，但 contacts.json / export-result.json 不在、progress.json 停在中途。
progress.json 的 stage 是 "done" 且结果文件在，才算成功。

退出码：0 成功 · 1 失败 · 2 参数错误 · 3 部分成功（明细见 export-result.json）
"""
from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import os
import re
import sys
import time
import traceback
import uuid

import vault_core as C

PROTOCOL_VERSION = 1

EXIT_OK, EXIT_ERROR, EXIT_USAGE, EXIT_PARTIAL = 0, 1, 2, 3

# 扫描各阶段在总进度里占的区间（百分数）
STAGE_SPAN = {"key": (0, 10), "decrypt": (10, 80), "snapshot": (80, 90), "indexing": (90, 100)}

# 消息类别（Vault.readable 给的中文）→ 协议里的英文类型
KIND_TO_TYPE = {
    "文本": "text", "图片": "image", "语音": "voice", "视频": "video", "表情": "emoji",
    "位置": "location", "通话": "call", "名片": "card", "系统": "system",
    "链接": "link", "文件": "file", "合并转发": "forward", "小程序": "miniapp",
    "视频号": "channels", "引用": "quote",
}
# 各类型对应的 media_type；图片、文件只给标记，不导内容
MEDIA_BY_TYPE = {"voice": "voice", "image": "image_mark", "file": "file"}

# wcdb_key.decrypt_all 不回报进度，只按顺序打日志；靠这几行算进度
_RE_DB_TOTAL = re.compile(r"找到 (\d+) 个数据库文件")
_RE_DB_START = re.compile(r"解密: (.+?) \([\d.]+MB\)")
_RE_DB_SKIP = re.compile(r"SKIP: (.+?) \(无密钥\)")
_RE_DB_PAGES = re.compile(r"进度: (\d+)/(\d+)")
_DB_ENDS = ("OK!", "[WARN] SQLite 验证失败", "[ERROR]")


# ---------------------------------------------------------------- 小工具
def _iso(ts) -> str:
    """Unix 秒 → 带本机时区的 ISO 8601，如 2025-03-02T14:21:00+08:00。"""
    return datetime.datetime.fromtimestamp(ts).astimezone().isoformat(timespec="seconds")


def _pct(stage: str, fraction: float) -> float:
    lo, hi = STAGE_SPAN[stage]
    return lo + (hi - lo) * max(0.0, min(1.0, fraction))


def _split_ids(text) -> list:
    return [s for s in re.split(r"[,\s;，；]+", text or "") if s]


def _parse_time(text: str, end_of_day: bool = False) -> int:
    """--since / --until 的取值 → Unix 秒。

    接受 2025-01-02、2025-01-02 14:21:05、2025-01-02T14:21:05（可带时区），或直接的 Unix 秒。
    只给日期时：--since 算当天 0 点，--until 算当天最后一秒（两端都是闭区间）。
    """
    text = (text or "").strip()
    if re.fullmatch(r"\d{9,}", text):
        return int(text)
    try:
        dt = datetime.datetime.fromisoformat(text)
    except ValueError:
        raise ValueError("看不懂的时间「%s」，请用 2025-01-02 或 2025-01-02 14:21:05 这样的写法" % text)
    if end_of_day and re.fullmatch(r"\d{4}-\d{1,2}-\d{1,2}", text):
        dt += datetime.timedelta(days=1, seconds=-1)
    if dt.tzinfo is None:
        dt = dt.astimezone()          # 没写时区就按本机时区
    return int(dt.timestamp())


def _token_to_id(value) -> int:
    """续传点 → local_id。接受引擎给过的 "rowid:123"，也接受裸数字。"""
    s = str(value).strip()
    if ":" in s:
        kind, _, s = s.partition(":")
        if kind.strip().lower() != "rowid":
            raise ValueError("不认识的续传点「%s」" % value)
    try:
        return int(s)
    except ValueError:
        raise ValueError("不认识的续传点「%s」" % value)


def _read_resume(path) -> dict:
    """读 --resume-file：{contact_id: 续传点}。"""
    if not path:
        return {}
    with open(path, encoding="utf-8-sig") as f:
        obj = json.load(f)
    if not isinstance(obj, dict):
        raise ValueError("续传点文件应该是一个 JSON 对象：{contact_id: 续传点}")
    return {str(k): _token_to_id(v) for k, v in obj.items()}


def _file_id(contact_id: str) -> str:
    """联系人 ID → 文件名主干。ID 里有文件名不许的字符时就替换掉，并补一段哈希保证不撞名。"""
    safe = re.sub(r'[\\/:*?"<>|\s]+', "_", contact_id or "").strip("._")
    if not safe or safe != contact_id:
        safe = "%s_%s" % (safe or "contact",
                          hashlib.md5((contact_id or "").encode("utf-8")).hexdigest()[:8])
    return safe


def _write_json(path, obj, indent=None):
    """先写临时文件再替换，免得调用方读到写了一半的 JSON。"""
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(obj, f, ensure_ascii=False, indent=indent)
    os.replace(tmp, path)


def _stdout_emit(obj) -> None:
    """往 stdout 写一行 JSON。打包成窗口程序后 stdout 可能是空的，拿不到就算了。"""
    try:
        # 纯 ASCII：管道按什么编码解码都不会出错
        sys.stdout.write(json.dumps(obj, ensure_ascii=True) + "\n")
        sys.stdout.flush()
    except Exception:
        pass


def _stderr(text) -> None:
    try:
        sys.stderr.write(text + "\n")
        sys.stderr.flush()
    except Exception:
        pass


# ---------------------------------------------------------------- 进度与日志
class Progress:
    """进度：整文件替换地写 <out>/progress.json，同时往 stdout 发 JSON 行。

    两次更新隔不到 0.2 秒就不重复写（换阶段除外）。替换的瞬间调用方正好开着这个文件的
    话，Windows 上会替换失败，这次跳过就行，下次还会写。
    """

    def __init__(self, out_dir, emit):
        self.path = os.path.join(out_dir, "progress.json")
        self.emit = emit
        self.state = {"stage": "starting", "percent": 0, "current": "", "eta_sec": None}
        self._stage, self._t0, self._done0, self._last = None, 0.0, None, 0.0

    def update(self, stage, percent, current="", done=None, total=None, force=False):
        now = time.time()
        if stage != self._stage:
            self._stage, self._t0, self._done0 = stage, now, done
            force = True
        eta = None
        if total and done is not None and self._done0 is not None and done > self._done0:
            eta = int((total - done) * (now - self._t0) / (done - self._done0))
        if not force and now - self._last < 0.2:
            return
        self._last = now
        self.state = {"stage": stage, "percent": round(percent), "current": current,
                      "eta_sec": eta, "updated_at": _iso(now)}
        self._write()

    def done(self):
        self.state = {"stage": "done", "percent": 100, "current": "", "eta_sec": 0,
                      "updated_at": _iso(time.time())}
        self._write()

    def error(self, code, message):
        self.state = {"stage": "error", "percent": self.state.get("percent", 0), "current": "",
                      "error_code": code, "message": message, "updated_at": _iso(time.time())}
        self._write()

    def _write(self):
        self.emit({"event": "progress", **self.state})
        try:
            tmp = self.path + ".tmp"
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump(self.state, f, ensure_ascii=False)
            os.replace(tmp, self.path)
        except OSError:
            pass


class _Log:
    """引擎日志：先攒在内存，结束时整份写到 engine.log；出错时带上末尾几行。"""

    def __init__(self):
        self.lines = []

    def __call__(self, text):
        stamp = datetime.datetime.now().strftime("%H:%M:%S")
        for s in (str(text).splitlines() or [""]):
            self.lines.append("%s  %s" % (stamp, s))

    def save(self, path):
        try:
            with open(path, "w", encoding="utf-8") as f:
                f.write("\n".join(self.lines) + "\n")
        except Exception:
            pass


class DecryptTracker:
    """顶替 wcdb_key._print：把它的日志行留档，顺便算出解密进度。

    按库计数：已完成的库 + 当前库按页数的零头。日志格式对不上时进度就停在
    「解密」这一步的起点，不影响解密本身。
    """

    def __init__(self, log, on_fraction):
        self.log, self.on_fraction = log, on_fraction
        self.total = self.done = 0
        self._buf = ""
        self._cur = None
        self._pages = 0.0
        self._closed = False

    def __call__(self, *a, **kw):
        text = " ".join(str(x) for x in a)
        if kw.get("end", "\n") != "\n":       # 「解密: xxx.db ...」这行是分两截打的
            self._buf += text
            return
        line, self._buf = self._buf + text, ""
        self._line(line)

    def close(self):
        """解密阶段结束时调一次：把最后一个库算作完成，之后就不再报进度。"""
        line, self._buf = self._buf, ""
        if line:
            self._line(line)                  # 只打了半行就中断的那种
        self._finish()
        self._report()
        self._closed = True

    def _line(self, line):
        self.log(line)
        m = _RE_DB_TOTAL.search(line)
        if m:
            self.total = int(m.group(1))
        if _RE_DB_SKIP.search(line):
            self.done += 1                    # 没有密钥的库：decrypt_all 直接跳过
        m = _RE_DB_START.search(line)
        if m:
            self._finish()                    # 上一库没打出结束行（中途出错）也算它结束
            self._cur, self._pages = m.group(1), 0.0
        m = _RE_DB_PAGES.search(line)
        if m:
            self._pages = int(m.group(1)) / max(1, int(m.group(2)))
        if self._cur and any(k in line for k in _DB_ENDS):
            self._finish()                    # 小库很快：「解密: xxx」和「OK!」在同一行
        self._report()

    def _finish(self):
        if self._cur:
            self.done, self._cur, self._pages = self.done + 1, None, 0.0

    def _report(self):
        if self._closed:                      # 阶段已经翻篇了，别再把进度拉回「解密」
            return
        self.on_fraction((self.done + self._pages) / self.total if self.total else 0.0)


# ---------------------------------------------------------------- 联系人与消息
def _contact_names(vault) -> dict:
    """{username: (昵称, 备注)}。Vault.contacts_map() 给的是「备注优先的显示名」，这里要分开的两个。"""
    m = {}
    try:
        cc = C._ro(vault.contact_db)
        for r in cc.execute("SELECT username, nick_name, remark FROM contact"):
            if r["username"]:
                m[r["username"]] = ((r["nick_name"] or "").strip(), (r["remark"] or "").strip())
        cc.close()
    except Exception:
        pass
    return m


def _contact_item(vault, chat, names, now) -> dict:
    """contacts.json 里的一个联系人。"""
    counts = {}
    if chat.get("table"):
        try:
            for r in vault.con.execute(
                    "SELECT local_type & 4294967295 AS t, COUNT(*) AS c FROM [%s] GROUP BY t"
                    % chat["table"]):
                counts[int(r["t"])] = int(r["c"])
        except Exception:
            counts = {}
    preview, sender = "", ""
    if chat.get("table") and chat.get("last"):
        try:
            last = vault.messages(chat, newest=True, limit=1)
        except Exception:
            last = []
        if last:
            preview, sender = last[0]["text"][:60], "me" if last[0]["me"] else "them"
    nick, remark = names.get(chat["username"], ("", ""))
    if not nick and not remark:
        nick = chat["name"]
    return {
        "contact_id": chat["username"],
        "nickname": nick,
        "remark": remark,
        "type": "group" if chat["kind"] == "group" else "single",
        "msg_count": int(chat["count"] or 0),
        "voice_count": counts.get(34, 0),
        "image_count": counts.get(3, 0),
        "first_msg_at": _iso(chat["first"]) if chat.get("first") else None,
        "last_msg_at": _iso(chat["last"]) if chat.get("last") else None,
        "inactive_days": max(0, (now - int(chat["last"])) // 86400) if chat.get("last") else None,
        "last_msg_preview": preview,
        "last_msg_sender": sender,
        "is_friend": bool(chat.get("friend")),
    }


def _write_voice(vault, server_id, out_dir, warnings):
    """把一条语音的音频落盘，返回相对 --out 的路径；本机没有这条音频时返回 None。"""
    if server_id in (None, ""):
        return None
    try:
        blob = vault.voice_blob(server_id)
    except Exception as e:
        blob = None
        warnings.append("语音 %s 的音频读不出来：%s" % (server_id, e))
    if not blob:
        return None
    rel = os.path.join("media", "voice_%s.silk" % server_id)
    path = os.path.join(out_dir, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    # 同一条语音重复导出时内容不会变，大小一样就不重写
    if not (os.path.isfile(path) and os.path.getsize(path) == len(blob)):
        tmp = path + ".tmp"
        with open(tmp, "wb") as f:
            f.write(blob)
        os.replace(tmp, path)
    return rel


def _export_contact(vault, chat, names, out_dir, since, until, after_id, last,
                    media, warnings) -> dict:
    """导出一个联系人，返回它在 per_contact 里的那一项。"""
    recs = vault.messages(chat, start=since, end=until, after_id=after_id,
                          limit=last or None, newest=bool(last))
    cid = chat["username"]
    nick, remark = names.get(cid, ("", ""))
    msgs, missing = [], 0
    for rec in recs:
        mtype = KIND_TO_TYPE.get(rec["kind"], "other")
        item = {
            "local_id": rec["local_id"],
            "sent_at": _iso(rec["ts"]),
            "sender": "me" if rec["me"] else "them",
            "sender_name": rec["who"],
            "type": mtype,
            "content": rec["text"],
            "media_type": MEDIA_BY_TYPE.get(mtype, "none"),
            "media_file": None,
            "voice": None,
        }
        if mtype == "voice":
            v = rec.get("voice") or {}
            item["voice"] = {"duration_sec": round(float(v.get("dur") or 0), 1),
                             "transcript": (v.get("text") or "").strip()}
            item["content"] = "[语音 %.1f秒]" % v["dur"] if v.get("dur") else "[语音]"
            rel = _write_voice(vault, rec.get("server_id"), out_dir, warnings)
            if rel:
                item["media_file"] = rel
                media["voice_files"] += 1
            else:
                missing += 1
                media["voice_missing"] += 1
        elif mtype == "image":
            media["image_marks"] += 1
        elif mtype == "file":
            media["file_marks"] += 1
        msgs.append(item)

    entry = {"contact_id": cid, "messages_exported": len(msgs), "message_range": None,
             "resume_token": None, "status": "ok", "file": None, "error": None,
             "voice_missing": missing}
    if not recs:
        # 范围内没有新消息：续传点原样带回去，调用方不会因此丢了位置
        entry["resume_token"] = "rowid:%d" % after_id if after_id is not None else None
        return entry
    entry["message_range"] = [_iso(recs[0]["ts"]), _iso(recs[-1]["ts"])]
    entry["resume_token"] = "rowid:%d" % max(r["local_id"] for r in recs)
    rel = os.path.join("messages", _file_id(cid) + ".json")
    _write_json(os.path.join(out_dir, rel), {
        "contact_id": cid, "nickname": nick, "remark": remark,
        "type": "group" if chat["kind"] == "group" else "single",
        "message_count": len(msgs), "messages": msgs,
    })
    entry["file"] = rel
    # 有语音在本机没有音频：消息都在，只是这部分听不了、转不了
    entry["status"] = "partial" if missing else "ok"
    return entry


def _entry_failed(cid, error) -> dict:
    return {"contact_id": cid, "messages_exported": 0, "message_range": None,
            "resume_token": None, "status": "failed", "file": None, "error": error,
            "voice_missing": 0}


# ---------------------------------------------------------------- 两条命令
def _fail(prog, log, code, message, result=None, out_dir=None) -> tuple:
    log("失败 %s：%s" % (code, message))
    if result is not None:
        result["errors"].append({"code": code, "message": message})
        _write_json(os.path.join(out_dir, "export-result.json"), result, indent=2)
    prog.error(code, message)
    prog.emit({"event": "error", "code": code, "message": message,
               "log_tail": log.lines[-20:]})
    return EXIT_ERROR, None


def _cmd_scan(args, prog, log) -> tuple:
    C.ensure_dirs()

    def on_progress(_text, step, _total):
        # refresh 的三步：1 取密钥（已有可用密钥时没有这一步）→ 2 解密 → 3 组装快照
        if step == 2:
            prog.update("decrypt", _pct("decrypt", 0), done=0.0, total=1.0)
        elif step == 3:
            tracker.close()
            prog.update("snapshot", _pct("snapshot", 0))
        else:
            prog.update("key", _pct("key", 0))

    tracker = DecryptTracker(log, lambda f: prog.update("decrypt", _pct("decrypt", f),
                                                        done=f, total=1))
    patched = None
    try:
        import wcdb_key
        patched, wcdb_key._print = wcdb_key._print, tracker
    except Exception:
        pass          # 这里挂不上只是没有解密进度，refresh 自己会报错
    try:
        res = C.refresh(progress=on_progress, log=log, account_dir=args.account_dir)
    finally:
        tracker.close()
        if patched is not None:
            wcdb_key._print = patched

    if not res.get("ok"):
        return _fail(prog, log, res.get("code") or "E_SCAN_FAILED",
                     res.get("error") or "扫描失败")
    st = C.snapshot_state()
    if not st["ready"]:
        return _fail(prog, log, "E_SNAPSHOT_FAILED", "快照不完整，缺少：%s" % "、".join(st["missing"]))

    warnings = []
    dec = res.get("decrypted") or {}
    if dec.get("failed"):
        warnings.append("%d 个数据库没有解密（没有对应密钥或校验没过），这部分记录会缺"
                        % dec["failed"])

    # 建索引：只统计、不导消息
    vault = C.Vault()
    try:
        names = _contact_names(vault)
        me = vault.me
        chats = sorted(vault.list_chats(), key=lambda c: -(c.get("last") or 0))
        now = int(time.time())
        items = []
        for i, chat in enumerate(chats, 1):
            items.append(_contact_item(vault, chat, names, now))
            prog.update("indexing", _pct("indexing", i / len(chats) if chats else 1),
                        "message table %d/%d" % (i, len(chats)), done=i, total=len(chats))
    finally:
        vault.close()

    scan_id = str(uuid.uuid4())
    _write_json(os.path.join(args.out, "contacts.json"), {
        "protocol_version": PROTOCOL_VERSION,
        "scan_id": scan_id,
        "account": {"wxid": me, "nickname": names.get(me, ("", ""))[0],
                    "data_dir": res.get("account_dir") or args.account_dir or ""},
        "scanned_at": _iso(int(time.time())),
        "total_contacts": len(items),
        "contacts": items,
        "warnings": warnings,
    }, indent=2)
    return EXIT_OK, {"scan_id": scan_id, "total_contacts": len(items), "warnings": warnings}


def _cmd_export(args, prog, log) -> tuple:
    if not C.snapshot_state()["ready"]:
        return _fail(prog, log, "E_NO_SNAPSHOT", "本机还没有可用的数据快照，请先执行 --scan。")

    ids = _split_ids(args.contact_ids)
    media = {"voice_files": 0, "image_marks": 0, "file_marks": 0, "voice_missing": 0}
    per, warnings = [], []
    vault = C.Vault()
    try:
        names = _contact_names(vault)
        by_id = {c["username"]: c for c in vault.list_chats(include_empty=True)}
        os.makedirs(os.path.join(args.out, "messages"), exist_ok=True)
        for i, cid in enumerate(ids, 1):
            chat = by_id.get(cid)
            if chat is None:
                entry = _entry_failed(cid, "当前数据里没有这个联系人（没聊过，或这台电脑登录的不是这个账号）")
            else:
                try:
                    entry = _export_contact(vault, chat, names, args.out, args.since_ts,
                                            args.until_ts, args.resume.get(cid), args.last,
                                            media, warnings)
                except Exception as e:
                    entry = _entry_failed(cid, "%s: %s" % (type(e).__name__, e))
                    log("导出失败 %s：%s" % (cid, entry["error"]))
            per.append(entry)
            prog.update("exporting", 100.0 * i / len(ids), "%d/%d" % (i, len(ids)),
                        done=i, total=len(ids))
    finally:
        vault.close()

    failed = [e for e in per if e["status"] == "failed"]
    result = {
        "protocol_version": PROTOCOL_VERSION,
        "export_id": str(uuid.uuid4()),
        "exported_at": _iso(int(time.time())),
        "out_dir": args.out,
        "contact_ids": ids,
        "exported_messages": sum(e["messages_exported"] for e in per),
        "media": {"voice_files": media["voice_files"], "image_marks": media["image_marks"],
                  "file_marks": media["file_marks"], "voice_missing": media["voice_missing"],
                  "media_dir": os.path.join("media", ""),
                  # 音频是微信里原样存的 SILK_V3，开头多一个 0x02 字节，解码前要去掉
                  "voice_format": "silk_v3", "voice_prefix_bytes": 1},
        "per_contact": per,
        "warnings": warnings,
        "errors": [],
    }
    if len(failed) == len(per):
        return _fail(prog, log, "E_EXPORT_FAILED",
                     "%d 个联系人全部导出失败，明细见 per_contact。" % len(per),
                     result, args.out)
    if failed:
        result["errors"].append({"code": "E_EXPORT_PARTIAL",
                                 "message": "%d/%d 个联系人导出失败，可以只重试失败的"
                                            % (len(failed), len(per))})
    _write_json(os.path.join(args.out, "export-result.json"), result, indent=2)
    return (EXIT_PARTIAL if failed else EXIT_OK), {
        "export_id": result["export_id"], "exported_messages": result["exported_messages"],
        "warnings": warnings}


# ---------------------------------------------------------------- 入口
def handles(argv) -> bool:
    """命令行里带了 --scan / --export / --help 就走引擎模式，不启界面。

    只认这几个：其余参数原样留给图形界面（双击启动、--selftest 都不受影响）。
    """
    return any(a in ("--scan", "--export", "--help", "-h") for a in argv)


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        prog="微信记录导出", allow_abbrev=False,
        description="微信聊天记录引擎：扫描建索引，或按联系人选择性导出。"
                    "只靠 --out 目录里的文件和退出码通信。",
        epilog="退出码：0 成功 · 1 失败 · 2 参数错误 · 3 部分成功（明细见 export-result.json）")
    cmd = ap.add_mutually_exclusive_group(required=True)
    cmd.add_argument("--scan", action="store_true",
                     help="只建索引不导消息，产出 <out>/contacts.json")
    cmd.add_argument("--export", action="store_true",
                     help="按联系人导出消息，产出 <out>/messages/、media/、export-result.json")
    ap.add_argument("--out", required=True,
                    help="输出目录（不存在会自动创建；引擎只往里写，不删东西）")
    ap.add_argument("--account-dir",
                    help="--scan 用：账号目录 xwechat_files\\<wxid>；不给则取最近写入的那个")
    ap.add_argument("--contact-ids",
                    help="--export 用：联系人 ID，逗号分隔（取自 contacts.json 的 contact_id）")
    ap.add_argument("--since",
                    help="--export 用：只要这个时间之后的消息，如 2025-01-01 或 2025-01-02 14:21:05")
    ap.add_argument("--until", help="--export 用：只要这个时间之前的消息（只给日期时含当天）")
    ap.add_argument("--resume-file",
                    help="--export 用：增量续传点 JSON（{contact_id: 续传点}），"
                         "命中的联系人只导续传点之后的消息")
    ap.add_argument("--last", type=int, metavar="N", help="--export 用：每个联系人只导最新 N 条")
    return ap


def _validate(ap, args) -> None:
    """补上 argparse 管不到的规则；不合格就 ap.error（退出码 2）。"""
    args.command = "scan" if args.scan else "export"
    if args.command == "scan":
        used = [a for a in ("contact_ids", "since", "until", "resume_file", "last")
                if getattr(args, a) is not None]
        if used:
            ap.error("%s 只用于 --export" % " / ".join("--" + a.replace("_", "-") for a in used))
        return
    if args.account_dir:
        ap.error("--account-dir 只用于 --scan")
    if not _split_ids(args.contact_ids):
        ap.error("--export 需要用 --contact-ids 指定至少一个联系人")
    if args.last is not None and args.last <= 0:
        ap.error("--last 必须是正整数")
    try:
        args.since_ts = _parse_time(args.since) if args.since else None
        args.until_ts = _parse_time(args.until, end_of_day=True) if args.until else None
        args.resume = _read_resume(args.resume_file)
        if args.since_ts and args.until_ts and args.since_ts > args.until_ts:
            raise ValueError("--since 不能晚于 --until")
    except (ValueError, OSError) as e:
        ap.error(str(e))


def main(argv=None) -> int:
    argv = sys.argv[1:] if argv is None else list(argv)
    ap = build_parser()
    try:
        args = ap.parse_args(argv)
        _validate(ap, args)
    except SystemExit as e:          # --help（0）或参数错误（2）：argparse 已经打印过说明了
        return int(e.code or 0)
    args.out = os.path.abspath(os.path.expanduser(args.out))

    try:
        os.makedirs(args.out, exist_ok=True)
    except OSError as e:
        _stderr("输出目录不可用：%s" % e)
        _stdout_emit({"event": "error", "code": "E_OUT_DIR", "message": str(e)})
        return EXIT_ERROR

    prog, log = Progress(args.out, _stdout_emit), _Log()
    prog.update("starting", 0)
    try:
        if args.command == "scan":
            code, extra = _cmd_scan(args, prog, log)
        else:
            code, extra = _cmd_export(args, prog, log)
        if extra is not None:
            prog.done()
            prog.emit({"event": "done", "command": args.command, "exit_code": code, **extra})
        return code
    except Exception as e:
        log(traceback.format_exc())
        return _fail(prog, log, "E_INTERNAL", "%s: %s" % (type(e).__name__, e))[0]
    finally:
        log.save(os.path.join(args.out, "engine.log"))


if __name__ == "__main__":
    sys.exit(main())
