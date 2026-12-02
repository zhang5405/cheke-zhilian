import { useEffect, useMemo, useRef, useState, type Ref } from "react";
import { Button } from "antd";
import dayjs from "dayjs";
import { fmtInt } from "../lib/format";

/** 聊天记录里的一条。导入前的预览和客户详情用的都是这个形状 */
export interface TimelineLine {
  /** 这条消息的编号。预览里是引擎那边的 local_id，客户详情里是库里的 id */
  local_id: number;
  sent_at: string;
  sender: "me" | "them" | string;
  sender_name: string;
  msg_type: string;
  content: string;
  media_type: string;
  voice: { duration_sec: number; transcript: string } | null;
}

/** 一次先显示最新的多少条，免得几千条一起画出来卡住 */
const CHUNK = 300;

/**
 * 聊天时间线：按天分组，我说的靠右，对方说的靠左。
 * `highlightId` 指定的那一条会高亮并滚到眼前（从标签的证据跳过来的时候用）。
 */
export default function ChatTimeline({
  lines,
  group,
  highlightId,
}: {
  lines: TimelineLine[];
  group: boolean;
  highlightId?: number | null;
}) {
  const [shown, setShown] = useState(CHUNK);
  // 要跳过去的那条要是还没显示出来，就先把它放出来
  const needed = useMemo(() => {
    if (highlightId == null) return 0;
    const index = lines.findIndex((line) => line.local_id === highlightId);
    return index < 0 ? 0 : lines.length - index;
  }, [lines, highlightId]);
  const count = Math.min(lines.length, Math.max(shown, needed));
  const hidden = lines.length - count;
  const visible = lines.slice(hidden);

  const highlighted = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (highlightId != null) highlighted.current?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, [highlightId, hidden]);

  const days = useMemo(() => {
    const byDay = new Map<string, TimelineLine[]>();
    for (const line of visible) {
      const key = dayjs(line.sent_at).format("YYYY-MM-DD");
      byDay.set(key, [...(byDay.get(key) ?? []), line]);
    }
    return Array.from(byDay, ([day, items]) => ({ day, items }));
    // visible 每次渲染都是新数组，按它的内容算依赖
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [visible.length, hidden, lines]);

  return (
    <div className="chat">
      {hidden > 0 && (
        <div className="chat-more">
          <Button size="small" onClick={() => setShown((n) => n + CHUNK)}>
            显示更早的 {fmtInt(hidden)} 条
          </Button>
        </div>
      )}
      {days.map(({ day, items }) => (
        <div key={day} className="chat-day">
          <div className="chat-date">
            <span>{dayjs(day).format("YYYY年M月D日")}</span>
          </div>
          {items.map((line) => (
            <ChatBubble
              key={line.local_id}
              line={line}
              group={group}
              highlighted={line.local_id === highlightId}
              ref={line.local_id === highlightId ? highlighted : undefined}
            />
          ))}
        </div>
      ))}
    </div>
  );
}

function ChatBubble({
  line,
  group,
  highlighted,
  ref,
}: {
  line: TimelineLine;
  group: boolean;
  highlighted: boolean;
  ref?: Ref<HTMLDivElement>;
}) {
  const mine = line.sender === "me";
  // 图片、文件、链接这些只有标记，没有内容，画得淡一点
  const marker = line.msg_type !== "text" && !line.voice;
  return (
    <div ref={ref} className={`bubble-row ${mine ? "me" : "them"}`}>
      {/* 群聊里对方不止一个人，要写清楚是谁说的 */}
      {!mine && group && <div className="bubble-name">{line.sender_name}</div>}
      <div className={`bubble ${mine ? "me" : "them"}${marker ? " marker" : ""}${highlighted ? " hl" : ""}`}>
        {line.voice ? (
          <>
            <span className="voice-mark">语音 {line.voice.duration_sec.toFixed(1)} 秒</span>
            {line.voice.transcript && <span className="voice-text">{line.voice.transcript}</span>}
          </>
        ) : (
          <span className="bubble-text">{line.content || "—"}</span>
        )}
        <span className="bubble-time">{dayjs(line.sent_at).format("HH:mm")}</span>
      </div>
    </div>
  );
}
