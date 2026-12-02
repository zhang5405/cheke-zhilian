import dayjs from "dayjs";
import type { Contact, ImportedCustomer } from "./types";

/** 显示名：备注优先，没备注用昵称，都没有就用 ID */
export const displayName = (c: Contact) => c.remark || c.nickname || c.contact_id;

/** 25-03-02 这样的短日期；跨年的记录带年号才分得清 */
export const shortDate = (iso: string | null) => (iso ? dayjs(iso).format("YY-MM-DD") : "—");

/** 最近的日子只写月日，往年的才带年号：11-27、25-03-02 */
export function recentDate(iso: string | null, now: number = Date.now()): string {
  if (!iso) return "—";
  const d = dayjs(iso);
  return d.isSame(now, "year") ? d.format("MM-DD") : d.format("YY-MM-DD");
}

/** 一段聊天时间：同一年只写一次年号，26-06-30 ~ 10-08 */
export function dateRange(from: string | null, to: string | null): string {
  if (!from || !to) return `${shortDate(from)} ~ ${shortDate(to)}`;
  const a = dayjs(from);
  const b = dayjs(to);
  return `${shortDate(from)} ~ ${a.isSame(b, "year") ? b.format("MM-DD") : shortDate(to)}`;
}

export const fmtInt = (n: number) => n.toLocaleString("zh-CN");

/**
 * 导入前粗估要花的 token。
 *
 * 每条消息连正文带「谁在什么时候说的」这些包装，先按 40 个算。这是个量级，
 * 等标签抽取的提示词定了、拿真实数据量过再改。
 */
export const TOKENS_PER_MESSAGE = 40;

export const estimateTokens = (messages: number) => messages * TOKENS_PER_MESSAGE;

export const fmtTokens = (tokens: number) =>
  tokens >= 10000 ? `${(tokens / 10000).toFixed(1)} 万` : fmtInt(tokens);

/**
 * 断联有多久，分成五档，从 0（刚聊过）到 4（很久没聊）。
 * 「沉睡客户」是断联超过 30 天，所以第 2 档往上都算沉睡。
 */
export function coldLevel(days: number | null): number | null {
  if (days === null) return null;
  if (days <= 7) return 0;
  if (days <= 30) return 1;
  if (days <= 90) return 2;
  if (days <= 180) return 3;
  return 4;
}

export const COLD_LABELS = ["刚聊过", "一周多", "一个月以上", "三个月以上", "半年以上"];

/** 一个联系人的导入状态 */
export type ImportState = "none" | "stale" | "done";

/**
 * 拿扫描清单和库里的记录对一下：这个人导入过没有，导入之后有没有新消息。
 *
 * 有新消息的判断：微信里的消息数比导入那一刻多了，或者最后一条的时间变了。
 * 这里只比数字和时间，不碰聊天内容。
 */
export function importState(
  c: Pick<Contact, "contact_id" | "msg_count" | "last_msg_at">,
  imported: Map<string, ImportedCustomer>,
): ImportState {
  const rec = imported.get(c.contact_id);
  if (!rec) return "none";
  const grew =
    c.msg_count > rec.wx_msg_count ||
    (!!c.last_msg_at && !!rec.wx_last_msg_ts && c.last_msg_at !== rec.wx_last_msg_ts);
  return grew ? "stale" : "done";
}

/** 导入状态的标签文字。「已导入」带上日期，跨年的记录带年号才分得清 */
export function importStateLabel(state: ImportState, importedAt?: string): string {
  if (state === "none") return "未导入";
  if (state === "stale") return "有新消息";
  return `已导入 ${recentDate(importedAt ?? null)}`;
}
