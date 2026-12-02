# -*- coding: utf-8 -*-
"""一个假的模型服务，说的是 OpenAI 兼容协议。给主程序做端到端测试用，不联网、不要 key。

    python fake_model.py            # 默认监听 127.0.0.1:18100

主程序里配一套模型配置，接口地址填 http://127.0.0.1:18100/v1 ，key 随便留空。
它会装成：

- 聊天模型（流式和不流式都行）：按提示词的内容回不同的话——
  - 连通性测试回「通了」
  - 写话术：回三版，其中「价格型」故意写了「保证」「全城最低」，好让主程序的检查抓出来、重写一遍
  - 重写一版：回一条干净的
  - 认车（表格里没有的那段话）：回两台车的 JSON
  - 标签抽取：回一份带证据的标签
- 向量模型：按文字的 hash 给 8 维向量，文字里带「空间」「七座」的朝同一个方向偏
- 转写（audio/transcriptions，multipart）：收到的必须带着 WAV，回一句编好的话
- 分析「李哥」时：第一回回 401（模拟 key 不对），之后头两回回 429（模拟限流），好看出程序怎么应对

全部内容都是编的，一个真名都没有。
"""
import hashlib
import json
import math
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

HOST, PORT = "127.0.0.1", 18100

HIT_COUNTS = {}

SCRIPTS = """【价格型】
张师傅，您说预算八九万落地，这台哈弗 H6 7.8 万，保证是全城最低价，过来看看？
【情感型】
张师傅，家里两个孩子又要拉点货，上次您说想要空间大的。刚到一台七座的白色 H6，7.8 万，后排能放平。有空带家里人来看看？
【稀缺型】
白色那台哈弗 H6 到店了，就这一台。您说要拉点货，正合适，这周都在店里，有空来看看？"""

REWRITTEN = "张师傅，上回您说要空间大、能拉货。刚到一台七座白色哈弗H6，7.8 万，后排能放平。有空来看看？"

VEHICLES = {
    "vehicles": [
        {"title": "2019款 丰田 卡罗拉 1.2 白", "brand": "丰田", "model": "卡罗拉", "year": 2019, "mileage": 60000, "price": 7.5,
         "body_type": "轿车", "transmission": "自动", "displacement": 1.2, "color": "白", "license_city": "", "highlights": "一手车",
         "description": "19年卡罗拉 1.2T 白 6万公里 7.5万，一手车"},
        {"title": "2021款 五菱 宏光 面包车", "brand": "五菱", "model": "宏光", "year": 2021, "mileage": 39000, "price": 4.0,
         "body_type": "面包车", "transmission": "手动", "displacement": 1.5, "color": "银", "license_city": "", "highlights": "能装",
         "description": "五菱宏光 2021年 3.9万公里 4万 银色 能装"},
    ]
}

TAGS = {
    "summary": "编的客户：问过白色的车，还没定。",
    "budget_wan": None,
    "tags": [{"key": "intent_level", "value": "B", "confidence": 0.9, "evidence_ids": [1], "evidence_text": "你好"}],
}


def reply_for(body):
    messages = body.get("messages") or []
    system = "\n".join(str(m.get("content", "")) for m in messages if m.get("role") == "system")
    user = "\n".join(str(m.get("content", "")) for m in messages if m.get("role") == "user")
    both = system + "\n" + user
    if "连通性测试" in both:
        return "通了"
    # 重写要先认：重写的提示词里也可能带着车的介绍
    if "只重写一版" in system:
        return json.dumps({"text": REWRITTEN}, ensure_ascii=False)
    if "车的介绍" in user and "JSON" in system:
        return "```json\n" + json.dumps(VEHICLES, ensure_ascii=False) + "\n```"
    if "写话术" in system or "【价格型】" in user:
        return SCRIPTS
    if "二手车销售助理" in system and "标签" in system:
        return json.dumps(TAGS, ensure_ascii=False)
    return "通了"


def embedding_for(text):
    seed = int(hashlib.md5(text.encode("utf-8")).hexdigest()[:8], 16)
    vector = [math.sin(seed * (i + 1) * 0.37) for i in range(8)]
    if "空间" in text or "七座" in text or "大" in text:
        vector[0] += 2.0
    norm = math.sqrt(sum(v * v for v in vector)) or 1.0
    return [round(v / norm, 6) for v in vector]


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # 别把提示词打到屏幕上
        pass

    def _send(self, body, content_type, status=200):
        data = body.encode("utf-8") if isinstance(body, str) else body
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _json(self, obj, status=200):
        self._send(json.dumps(obj, ensure_ascii=False), "application/json; charset=utf-8", status)

    def do_GET(self):
        if urlsplit(self.path).path.rstrip("/").endswith("/models"):
            self._json({"object": "list", "data": [{"id": "fake-chat", "object": "model"}, {"id": "fake-embed", "object": "model"}]})
        else:
            self._json({"error": {"message": "not found"}}, 404)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b"{}"
        path = urlsplit(self.path).path.rstrip("/")
        # 转写接口是 multipart 表单，不是 JSON，单独处理
        if path.endswith("/audio/transcriptions"):
            self._transcribe(raw)
            return
        try:
            body = json.loads(raw.decode("utf-8") or "{}")
        except ValueError:
            self._json({"error": {"message": "bad json"}}, 400)
            return
        model = body.get("model", "")
        if path.endswith("/embeddings"):
            inputs = body.get("input")
            if isinstance(inputs, str):
                inputs = [inputs]
            data = [{"object": "embedding", "index": i, "embedding": embedding_for(t)} for i, t in enumerate(inputs or [])]
            self._json({"object": "list", "data": data, "model": model, "usage": {"prompt_tokens": 3, "total_tokens": 3}})
            return
        if not path.endswith("/chat/completions"):
            self._json({"error": {"message": "not found"}}, 404)
            return
        # 模拟分析「李哥」（聊天里说了「十万左右的白色SUV」的那位）时的两种失败，好看出程序怎么应对：
        # 第一次遇到他回 401（key 不对那种，程序该停下）；之后头两回回 429（限流，程序该多等一阵再试）
        prompt = " ".join(str(m.get("content", "")) for m in body.get("messages") or [])
        if "十万左右的白色SUV" in prompt and "转写" not in prompt:
            HIT_COUNTS["李哥"] = HIT_COUNTS.get("李哥", 0) + 1
            if HIT_COUNTS["李哥"] == 1:
                self._json({"error": {"code": "1002", "message": "Authorization Token 非法"}}, 401)
                return
            if HIT_COUNTS["李哥"] <= 3:
                self._json({"error": {"code": "1305", "message": "该模型当前访问量过大，请稍后重试"}}, 429)
                return
        text = reply_for(body)
        if body.get("stream"):
            self._stream(text, model)
            return
        self._json({
            "id": "fake", "object": "chat.completion", "model": model,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 100, "completion_tokens": max(1, len(text) // 2), "total_tokens": 100 + len(text) // 2},
        })

    def _transcribe(self, raw):
        """假的转写：收到的得是带着 WAV 的表单。按 WAV 的时长回一句编好的话。"""
        if b"audio/wav" not in raw or b"RIFF" not in raw:
            self._json({"error": {"message": "no wav in the form"}}, 400)
            return
        at = raw.find(b"RIFF")
        data_len = int.from_bytes(raw[at + 40:at + 44], "little")
        rate = int.from_bytes(raw[at + 24:at + 28], "little")
        seconds = data_len / rate / 2.0 if rate else 0.0
        text = "这是假的转写：我想要一台白色的卡罗拉，预算八万左右" if seconds > 0.2 else "（太短）"
        self._json({"text": text, "model": "fake-asr", "seconds": round(seconds, 2)})

    def _stream(self, text, model):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()
        # 一块 4 个字，标题会被切在两块之间；每块之间歇一下，看得出是在流
        pieces = [text[i:i + 4] for i in range(0, len(text), 4)] or [""]
        try:
            for n, piece in enumerate(pieces):
                chunk = {"id": "fake", "object": "chat.completion.chunk", "model": model,
                         "choices": [{"index": 0, "delta": {"content": piece}, "finish_reason": None}]}
                self.wfile.write(f"data: {json.dumps(chunk, ensure_ascii=False)}\n\n".encode("utf-8"))
                self.wfile.flush()
                time.sleep(0.04)
            last = {"id": "fake", "object": "chat.completion.chunk", "model": model,
                    "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 100, "completion_tokens": max(1, len(text) // 2)}}
            self.wfile.write(f"data: {json.dumps(last, ensure_ascii=False)}\n\n".encode("utf-8"))
            self.wfile.write(b"data: [DONE]\n\n")
            self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass
        self.close_connection = True


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else PORT
    server = ThreadingHTTPServer((HOST, port), Handler)
    sys.stdout.reconfigure(encoding="utf-8")
    print(f"假的模型服务开在 http://{HOST}:{port}/v1 ，Ctrl+C 停", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
