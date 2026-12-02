import type { LibraryRow, Vehicle } from "./types";

/** 四类任务。`ready` 是这一类在程序里接上了没有 */
export const TASKS: { id: string; label: string; ready: boolean }[] = [
  { id: "extract", label: "画像标签抽取", ready: true },
  { id: "copy", label: "话术生成", ready: true },
  { id: "embed", label: "向量检索", ready: true },
  { id: "asr", label: "语音转写", ready: true },
];

export const taskLabel = (id: string) => TASKS.find((t) => t.id === id)?.label ?? id;

/** 走接口时转写模型的填法。要的是语音识别模型，不是聊天模型 */
export const ASR_HINT =
  "走接口要填语音识别模型：智谱填 glm-asr-2512（一段最多 30 秒，程序会自己切段）；硅基流动填 FunAudioLLM/SenseVoiceSmall；OpenAI 填 whisper-1。按量计费。填好点「测试连接」。";

/** 本机转写模型的说明 */
export const LOCAL_ASR_HINT =
  "在本机跑：下载一次模型（239 MB），以后转写都在这台电脑上做，不联网、不花钱。中文、英文、粤语都认。";

/** 本机转写模型的名字 */
export const LOCAL_MODEL_LABEL = "SenseVoice Small（中英日韩粤）";

/** 话术用的模型。规划写的是「话术用旗舰」；免费的 Flash 也能写，慢一些、偶尔平一些 */
export const COPY_HINT =
  "写话术用的是这一行的模型。规划建议话术用旗舰模型（比如 GLM-4.7、deepseek-chat）；用 GLM-4.7-Flash 这类免费的也能写，慢一些。温度默认 0.8，写得活一点。";

/** 话术的六个场景 */
export const SCENE_LABELS: Record<string, string> = {
  wake: "断联激活", arrival: "新车到店", bargain: "砍价应对", holiday: "节日关怀", price_drop: "降价通知", compare: "竞品对比",
};

/** 效果标记的说法 */
export const OUTCOME_LABELS: Record<string, string> = { "": "未发", sent: "已发", replied: "已回", visited: "已到店" };

/** 向量模型的填法。向量模型和聊天模型是两种东西，名字里一般带 embedding 或 bge */
export const EMBED_HINT =
  "这里要填向量模型，不是聊天模型。智谱填 embedding-3，硅基流动填 BAAI/bge-m3，通义填 text-embedding-v3。填好点「测试连接」，通了才行。";

/** 车身类型的常见叫法。录入表单的下框用 */
export const BODY_TYPES = ["轿车", "SUV", "MPV", "面包车", "皮卡", "跑车"];

export const TRANSMISSIONS = ["自动", "手动"];

/** 车源有哪些项、给销售看的叫法。和 Rust 那边 `vehicles::FIELDS` 一致 */
export const VEHICLE_FIELDS: [string, string][] = [
  ["title", "标题"], ["brand", "品牌"], ["model", "车型"], ["year", "年款"], ["mileage", "里程"], ["price", "价格"],
  ["bodyType", "车身类型"], ["transmission", "变速箱"], ["displacement", "排量"], ["color", "颜色"],
  ["licenseCity", "上牌地"], ["highlights", "卖点"], ["description", "描述"],
];

/** 车源每一项的说明。字段名和 Rust 那边 `vehicles::FIELDS` 一致 */
export const FIELD_NOTES: Record<string, string> = {
  title: "给销售看的一句话。不填的话，程序用下面认出来的拼一个",
  brand: "丰田、宝马、比亚迪",
  model: "凯美瑞、A4L、Model 3",
  year: "四位数的年款，2019",
  mileage: "公里数，60000",
  price: "万元，9.5",
  bodyType: "轿车、SUV、MPV……",
  transmission: "自动、手动",
  displacement: "升，1.5",
  color: "白、黑、银灰",
  licenseCity: "上牌的城市，杭州",
  highlights: "卖点，用顿号分开",
  description: "车况、配置、来历，想写什么写什么",
};

/** 数字不带多余的零：6 → 6，6.5 → 6.5，12.8 → 12.8 */
const plain = (n: number) => String(Number(n.toFixed(2)));

/** 价格：9.5 万。没填的说「价格没填」，匹配时没法和预算比 */
export const priceText = (price: number | null) => (price === null ? "价格没填" : `${plain(price)} 万`);

/** 里程：6 万公里、6.5 万公里、62345 公里 */
export function mileageText(mileage: number | null): string {
  if (mileage === null) return "里程没填";
  if (mileage >= 10000 && mileage % 100 === 0) return `${plain(mileage / 10000)} 万公里`;
  return `${mileage.toLocaleString("zh-CN")} 公里`;
}

/** 一台车的几个要点，按固定顺序。没填的不列 */
export function vehicleFacts(v: Pick<Vehicle, "year" | "bodyType" | "transmission" | "displacement" | "color" | "licenseCity">): string[] {
  const facts: string[] = [];
  if (v.year !== null) facts.push(`${v.year}款`);
  if (v.bodyType) facts.push(v.bodyType);
  if (v.transmission) facts.push(v.transmission);
  if (v.displacement !== null) facts.push(`排量 ${plain(v.displacement)}`);
  if (v.color) facts.push(v.color);
  if (v.licenseCity) facts.push(`${v.licenseCity}牌`);
  return facts;
}

/**
 * 预置的模型服务商。接口地址、默认模型都能改。
 * 智谱那条带了一个额外参数：把「思考」关掉，不然免费的 Flash 模型光思考就把额度用完了。
 */
export const PROVIDER_PRESETS: { id: string; name: string; baseUrl: string; model: string; extraJson: string; note: string }[] = [
  {
    id: "zhipu",
    name: "智谱",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    model: "GLM-4.7-Flash",
    extraJson: '{"thinking": {"type": "disabled"}}',
    note: "智谱 GLM-4.5 以后的模型默认会先「思考」再回答，又慢又费额度，这里默认关掉了。想要更准可以自己打开。",
  },
  { id: "deepseek", name: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", model: "deepseek-chat", extraJson: "{}", note: "" },
  { id: "moonshot", name: "Kimi", baseUrl: "https://api.moonshot.cn/v1", model: "moonshot-v1-8k", extraJson: "{}", note: "" },
  { id: "qwen", name: "通义千问", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", model: "qwen-plus", extraJson: "{}", note: "" },
  { id: "siliconflow", name: "硅基流动", baseUrl: "https://api.siliconflow.cn/v1", model: "Qwen/Qwen2.5-7B-Instruct", extraJson: "{}", note: "" },
  {
    id: "ollama",
    name: "Ollama（本机）",
    baseUrl: "http://localhost:11434/v1",
    model: "qwen3:8b",
    extraJson: "{}",
    note: "要先在本机装好 Ollama、拉下模型。API key 可以不填。",
  },
];

/** 标签的五层，顺序和规划 2.2 节一致。「其他」是模型自己起的 key */
export const LAYERS = ["意向层", "需求层", "心理层", "行为层", "基础层", "其他"];

/** 标签的 key → 给销售看的名字 */
export const TAG_LABELS: Record<string, string> = {
  intent_level: "意向等级",
  buy_time: "购车时间",
  decision_role: "谁拍板",
  budget: "预算",
  brand_pref: "关注的车型",
  body_pref: "车型类别",
  usage: "用途",
  new_or_used: "新旧要求",
  trade_in: "置换",
  finance: "贷款",
  sensitive_point: "在意",
  resistance: "顾虑",
  viewed_cars: "看过的车",
  active_hours: "活跃时段",
  inactive_days: "断联",
  gender: "性别",
  age_band: "年龄段",
  occupation: "职业",
  city: "城市",
};

export const tagLabel = (key: string) => TAG_LABELS[key] ?? key;

/** 意向等级的说法和含义 */
export const INTENTS: Record<string, { label: string; hint: string }> = {
  A: { label: "近期要买", hint: "一个月内明确要买，在谈具体的车或价格" },
  B: { label: "需求清楚", hint: "需求清楚，还在看、在比较" },
  C: { label: "问过不急", hint: "问过聊过，但不急或者态度含糊" },
  D: { label: "意向低", hint: "明确不买了、已在别处买好，或者只是闲聊" },
};

/** 分析一批客户大概要多久，给人看的一句话。没记录时是 null */
export function estimateText(
  count: number,
  estimate: { perCustomerMs: number; basedOn: number; exact: boolean } | null,
): string | null {
  if (!estimate || count === 0) return null;
  const per = estimate.perCustomerMs / 1000;
  const minutes = Math.round((per * count) / 60);
  const totalText =
    minutes < 1
      ? "不到 1 分钟"
      : minutes < 60
        ? `大概要 ${minutes} 分钟`
        : `大概要 ${Math.floor(minutes / 60)} 小时${minutes % 60 ? ` ${minutes % 60} 分钟` : ""}`;
  const perText = per >= 90 ? `${Math.round(per / 60)} 分钟` : `${Math.round(per)} 秒`;
  const based = estimate.exact ? `按最近 ${estimate.basedOn} 个客户的记录` : "按最近的调用记录粗估";
  return `${based}，每个客户大约 ${perText}，这 ${count} 个${totalText}。`;
}

/** 预算（万元）怎么写：8–10 万、8 万左右、10 万以内、8 万起 */
export function budgetText(min: number | null, max: number | null): string {
  if (min === null && max === null) return "—";
  if (min !== null && max !== null) return min === max ? `${min} 万左右` : `${min}–${max} 万`;
  if (min === null) return `${max} 万以内`;
  return `${min} 万起`;
}

/** 一行客户的状态文字：没分析、已分析、分析之后又有了新消息 */
export function profileState(row: Pick<LibraryRow, "profileExtractedAt" | "stale">): { kind: "none" | "done" | "stale"; label: string } {
  if (!row.profileExtractedAt) return { kind: "none", label: "未分析" };
  if (row.stale) return { kind: "stale", label: "有新消息" };
  return { kind: "done", label: "已分析" };
}
