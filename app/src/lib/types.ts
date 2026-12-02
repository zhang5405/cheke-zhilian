/** 引擎协议里的数据结构。字段和 微信记录导出工具\engine_cli.py 的输出一一对应，别随意改。 */

export type ContactType = "single" | "group";

export interface Contact {
  contact_id: string;
  nickname: string;
  remark: string;
  type: ContactType;
  msg_count: number;
  voice_count: number;
  image_count: number;
  /** 带时区的 ISO 8601 */
  first_msg_at: string | null;
  last_msg_at: string | null;
  /** 扫描那一刻算的断联天数 */
  inactive_days: number | null;
  /** 最后一条消息的可读文本，最多 60 个字符 */
  last_msg_preview: string;
  last_msg_sender: "me" | "them" | "";
  /** false 的是服务号、系统号之类 */
  is_friend: boolean;
}

export interface ScanResult {
  scan_id: string;
  account: { wxid: string; nickname: string; data_dir: string };
  scanned_at: string;
  total_contacts: number;
  contacts: Contact[];
  warnings: string[];
}

export interface EngineProgress {
  stage: string;
  percent: number;
  current: string;
  eta_sec: number | null;
}

export interface EngineError {
  code: string;
  message: string;
}

export interface EngineStatus {
  found: boolean;
  path: string;
  busy: boolean;
}

/* ---------- 入库。字段对应 src-tauri\src\import.rs 和 db.rs 里带 Serialize 的结构 ---------- */

/** 入库过程中的进度 */
export interface ImportProgress {
  /** exporting：引擎在导出；writing：往加密库里写 */
  phase: "exporting" | "writing";
  /** 整体进度，0 ~ 100 */
  percent: number;
  done: number;
  total: number;
}

/** 一个客户在加密库里的情况 */
export interface ImportedCustomer {
  contact_id: string;
  /** 最近一次导入的时间，带时区 */
  imported_at: string;
  /** 库里这个客户有几条消息 */
  msg_count: number;
  /** 最近一次导入那一刻，微信里一共有几条 */
  wx_msg_count: number;
  wx_last_msg_ts: string | null;
  last_imported_msg_ts: string | null;
}

export interface FailedContact {
  contact_id: string;
  message: string;
}

export interface ImportSummary {
  job_id: number;
  /** 处理了的客户数 */
  customers: number;
  /** 其中之前导入过、这次只补新增消息的 */
  incremental: number;
  messages_added: number;
  messages_duplicates: number;
  /** 存下来的带音频的语音条数 */
  voice_files: number;
  /** 本机已经没有音频的语音条数 */
  voice_missing: number;
  failed: FailedContact[];
  seconds: number;
  /** 导出目录没删干净时是它的位置；正常是 null */
  leftover_dir: string | null;
}

/* ---------- 导入前预览。对应 src-tauri\src\import.rs 里的 ChatPreview、ChatLine ---------- */

export interface ChatVoice {
  duration_sec: number;
  /** 本机转写缓存里已有的文字，没有就是空字符串 */
  transcript: string;
}

/** 预览里的一条消息。字段的意思和引擎导出的一样 */
export interface ChatLine {
  local_id: number;
  sent_at: string;
  sender: "me" | "them" | string;
  sender_name: string;
  msg_type: string;
  content: string;
  media_type: string;
  voice: ChatVoice | null;
}

export interface ChatPreview {
  contact_id: string;
  nickname: string;
  remark: string;
  is_group: boolean;
  /** 最近的几条，按时间正序 */
  lines: ChatLine[];
  leftover_dir: string | null;
}

/* ---------- 客户库与标签。对应 src-tauri\src\tags.rs 和 extract.rs ---------- */

/** 客户库里的一行 */
export interface LibraryRow {
  id: number;
  name: string;
  nickname: string;
  isGroup: boolean;
  msgCount: number;
  /** 库里最后一条消息的时间 */
  lastMsgAt: string | null;
  inactiveDays: number | null;
  intentLevel: "A" | "B" | "C" | "D" | null;
  /** 预算，万元 */
  budgetMin: number | null;
  budgetMax: number | null;
  brandPref: string | null;
  profileExtractedAt: string | null;
  profileSummary: string | null;
  tagCount: number;
  /** 分析之后又导入了新消息，画像可能过时了 */
  stale: boolean;
  /** 还没转写的语音条数（本机有音频的） */
  voicePending: number;
}

/** 一条标签：值 + 置信度 + 原文证据 */
export interface Tag {
  id: number;
  /** 意向层、需求层、心理层、行为层、基础层、其他 */
  category: string;
  key: string;
  value: string;
  confidence: number | null;
  /** 证据指向的那条消息（库里消息的 id） */
  evidenceMessageId: number | null;
  /** 模型引用的原话。和那条消息对不上时是 null */
  evidenceText: string | null;
  evidenceTime: string | null;
  correctedByUser: boolean;
  /** model 是模型给的，rule 是程序算的 */
  source: "model" | "rule" | string;
}

export interface CustomerDetail {
  row: LibraryRow;
  tags: Tag[];
  /** 全部聊天记录，按时间正序 */
  messages: ChatLine[];
  note: string | null;
  model: string | null;
}

export interface ExtractProgress {
  /** working：在看某个人；retry：模型那边限流了，等几秒自动重试；finished：全部结束 */
  phase: "working" | "retry" | "finished";
  done: number;
  total: number;
  id?: number;
  name?: string;
  /** retry 时的说明：为什么等 */
  message?: string;
  /** retry 时等几秒 */
  waitSec?: number;
}

export interface ExtractFailed {
  id: number;
  name: string;
  message: string;
}

export interface ExtractSummary {
  done: number;
  failed: ExtractFailed[];
  promptTokens: number;
  completionTokens: number;
  reasoningTokens: number;
  seconds: number;
  modelMs: number;
  cancelled: boolean;
  /** 配置出了问题，后面的人没再分析。这里是原因 */
  stoppedEarly: string | null;
  model: string;
  provider: string;
}

/* ---------- 设置。对应 src-tauri\src\models.rs 和 ai.rs ---------- */

export interface Provider {
  id: number;
  name: string;
  baseUrl: string;
  /** 后 4 位。没设 key 是 null */
  keyLast4: string | null;
  /** 每百万 token 的价格（元），没填是 null */
  priceIn: number | null;
  priceOut: number | null;
  /** 每次请求额外带上的参数，JSON 文本 */
  extraJson: string;
}

/** 保存时传给 Rust 的内容。id 为空是新建；apiKey 为空表示不改 key */
export interface ProviderInput {
  id?: number | null;
  name: string;
  baseUrl: string;
  apiKey?: string | null;
  priceIn?: number | null;
  priceOut?: number | null;
  extraJson?: string | null;
}

/** 一类任务的调法 */
export interface Routing {
  task: string;
  providerId: number | null;
  modelName: string;
  temperature: number;
  maxTokens: number;
  timeoutSec: number;
  retries: number;
  /** 语音转写走哪条路：空或 api 走接口，local 在本机跑模型 */
  engine?: string;
}

export interface ModelList {
  models: string[];
  latencyMs: number;
}

export interface TestReport {
  latencyMs: number;
  model: string;
  reply: string;
  promptTokens: number;
}

export interface UsageRow {
  task: string;
  modelName: string;
  calls: number;
  promptTokens: number;
  completionTokens: number;
  estCost: number;
}

/* ---------- 车源。对应 src-tauri\src\vehicle_parse.rs 的 VehicleInput、vehicles.rs ---------- */

/** 一台车的各项。价格是万，里程是公里。字符串项空的就是没填 */
export interface VehicleInput {
  title: string;
  brand: string;
  model: string;
  year: number | null;
  mileage: number | null;
  price: number | null;
  bodyType: string;
  transmission: string;
  displacement: number | null;
  color: string;
  licenseCity: string;
  highlights: string;
  description: string;
  /** active 在售，sold 已售 */
  status: "active" | "sold" | string;
}

/** 库里的一台车 */
export interface Vehicle extends VehicleInput {
  id: number;
  createdAt: string;
  updatedAt: string;
}

/** 车源有哪些项：[字段名, 给销售看的叫法] */
export type VehicleField = [string, string];

export interface SheetPreview {
  fileName: string;
  /** 这本表格里所有工作表的名字 */
  sheets: string[];
  /** 这次读的是哪一张 */
  sheet: string;
  /** 表头。空表头补成「第N列」，重复的加了序号 */
  headers: string[];
  /** 表头下面的前 200 行 */
  rows: string[][];
  /** 连表头一共多少行 */
  totalRows: number;
  /** 程序按表头的字猜的记法：字段名 → 第几列 */
  guess: Record<string, number>;
  /** 上次导过表头一样的表时用的记法。没有是 null */
  remembered: Record<string, number> | null;
}

export interface ImportPlan {
  filePath: string;
  sheet: string | null;
  /** 表头在第几行，从 0 数 */
  headerRow: number;
  mapping: Record<string, number>;
}

export interface SkippedRow {
  /** 在表格里的行号，从 1 数 */
  row: number;
  reason: string;
  preview: string;
}

export interface ImportResult {
  added: number;
  duplicates: number;
  skipped: SkippedRow[];
}

/** 存下来的表格记法。下次表头一样（`filePattern`）自动套上 */
export interface Template {
  id: number;
  name: string;
  filePattern: string;
  mapping: Record<string, number>;
  updatedAt: string;
}

export interface Added {
  added: number;
  duplicates: number;
}

/* ---------- 向量与匹配。对应 src-tauri\src\vectors.rs 和 matching.rs ---------- */

export interface EmbedStatus {
  configured: boolean;
  provider: string;
  model: string;
  customersDone: number;
  customersTotal: number;
  vehiclesDone: number;
  vehiclesTotal: number;
}

export interface EmbedSummary {
  customersDone: number;
  vehiclesDone: number;
  seconds: number;
  model: string | null;
  /** 向量有几维 */
  dim: number | null;
}

export interface EmbedProgress {
  phase: "working" | "retry" | "finished";
  done: number;
  total: number;
  message?: string;
  waitSec?: number;
}

/** 一条加减分：为什么、客户说过的哪句话 */
export interface Reason {
  /** 加了几分、减了几分。0 分的只是提一句 */
  points: number;
  text: string;
  /** 客户说过的原话 */
  quote: string | null;
  evidenceMessageId: number | null;
}

/** 一台车和一个客户配得怎么样 */
export interface VehicleMatch extends Vehicle {
  score: number;
  reasons: Reason[];
  /** 配了向量模型才有：意思上有多像，0 到 1 */
  similarity: number | null;
}

/** 一个客户和一台车配得怎么样 */
export interface CustomerMatch extends LibraryRow {
  score: number;
  reasons: Reason[];
  similarity: number | null;
}

/** 硬条件不符、没往上排的车 */
export interface Excluded {
  id: number;
  title: string;
  reason: string;
}

export interface VehicleMatches {
  items: VehicleMatch[];
  excluded: Excluded[];
  /** 这一次用上向量的意思相近了没有 */
  semantic: boolean;
}

export interface CustomerMatches {
  items: CustomerMatch[];
  /** 预算、车型对不上，没列的客户数 */
  unfit: number;
  /** 明确说了不买的 */
  notBuying: number;
  /** 还没分析的 */
  unanalyzed: number;
  semantic: boolean;
}

/* ---------- 话术。对应 src-tauri\src\scripts.rs ---------- */

export interface ScriptPick {
  id: string;
  label: string;
  hint: string;
}

export interface ScriptScene extends ScriptPick {
  /** 这个场景得选一台车 */
  needsVehicle: boolean;
  /** 还要销售补的一格 */
  extra: { key: string; label: string; placeholder: string; required: boolean } | null;
}

export interface ScriptOptions {
  scenes: ScriptScene[];
  tones: ScriptPick[];
  angles: ScriptPick[];
  /** 效果标记：空、sent、replied、visited */
  outcomes: string[];
}

export interface ScriptRequest {
  customerId: number;
  scene: string;
  tone: string;
  vehicleId: number | null;
  extra?: string | null;
  note?: string | null;
  /** 只要哪几版。不给就是三版都要 */
  angles?: string[] | null;
}

export interface Script {
  id: number;
  /** 一次生成的几版是同一批 */
  batch: string;
  customerId: number;
  customerName: string;
  vehicleId: number | null;
  scene: string;
  tone: string;
  angle: string;
  /** 现在的文字，改过就是改过的 */
  content: string;
  /** 模型最初写的，改过以后留着对照 */
  original: string | null;
  /** 程序检查出来、重写以后还在的毛病 */
  warnings: string[];
  model: string | null;
  favorite: boolean;
  /** 空：没发。sent 已发、replied 已回、visited 已到店 */
  outcome: string;
  createdAt: string;
  updatedAt: string;
}

export interface Generation {
  batch: string;
  scripts: Script[];
  model: string;
  provider: string;
  latencyMs: number;
  promptTokens: number;
  completionTokens: number;
}

export interface ScriptProgress {
  /** start 开始；retry 限流在等；angle 某一版开始写了；delta 新出来的字；rewrite 某一版要重写；
   *  replace 某一版换成了重写的；checked 某一版检查完了；finished 全部结束 */
  phase: "start" | "retry" | "angle" | "delta" | "rewrite" | "replace" | "checked" | "finished";
  batch?: string;
  angles?: string[];
  scene?: string;
  tone?: string;
  angle?: string;
  delta?: string;
  text?: string;
  /** 为什么要重写 */
  why?: string;
  warnings?: string[];
  message?: string;
  waitSec?: number;
  generation?: Generation;
  truncated?: boolean;
}

/* ---------- 工作台。对应 src-tauri\src\workbench.rs ---------- */

export interface Overview {
  /** 导入过的客户 */
  customers: number;
  analyzed: number;
  intentA: number;
  intentB: number;
  /** 意向 A、B，八到三十天没聊：再不跟就凉了 */
  cooling: number;
  /** 分析过的客户里三十天以上没聊的 */
  sleeping: number;
  /** 分析之后又聊了的 */
  stale: number;
  /** 在售的车 */
  vehicles: number;
  sentToday: number;
  repliedToday: number;
}

export interface ActionVehicle {
  id: number;
  title: string;
  price: number | null;
  score: number;
  /** 对得上的第一条理由 */
  reason: string;
}

/** 清单上的一个人：客户库里那一行，加该联系的程度、为什么、最该推的车 */
export interface WorkAction extends LibraryRow {
  priority: number;
  why: string;
  vehicle: ActionVehicle | null;
  contactedToday: boolean;
}

export interface ActionList {
  items: WorkAction[];
  /** 列得出来的客户一共有多少 */
  total: number;
}

export interface MonthStat {
  /** 2026-11 */
  month: string;
  sent: number;
  /** 回了的，含到店的 */
  replied: number;
  visited: number;
  /** 发的时候已经三十天以上没聊、后来回了的 */
  reactivated: number;
}

/* ---------- 语音转写。对应 src-tauri\src\asr.rs ---------- */

export interface PendingVoice {
  messageId: number;
  customerId: number;
  customerName: string;
  durationSec: number | null;
  sender: "me" | "them" | string;
}

export interface AsrFailed {
  messageId: number;
  customerName: string;
  message: string;
}

export interface AsrSummary {
  done: number;
  failed: AsrFailed[];
  seconds: number;
  model: string;
  provider: string;
  cancelled: boolean;
  /** 配置出了问题，后面的没再转 */
  stoppedEarly: string | null;
  /** 转过语音的客户里，之前分析过标签的那些：建议重新分析 */
  analyzedCustomers: number[];
}

export interface AsrProgress {
  /** working：正在听某一条；retry：模型限流了，等几秒自动重试；finished：全部结束 */
  phase: "working" | "retry" | "finished";
  done: number;
  total: number;
  /** 正在听谁的 */
  name?: string;
  id?: number;
  /** finished 时：这次转过的客户 */
  customers?: number[];
  message?: string;
  waitSec?: number;
}

/* ---------- 本机转写 ---------- */

export interface LocalModelStatus {
  dir: string;
  installed: boolean;
  bytesDone: number;
  bytesTotal: number;
  engine: string;
}

export interface ModelProgress {
  phase: "downloading" | "verifying" | "finished";
  done?: number;
  total?: number;
  file?: string;
}

/* ---------- 分析标签的估时 ---------- */

export interface ExtractEstimate {
  perCustomerMs: number;
  basedOn: number;
  /** false：没有逐个客户的记录，是按调用记录粗估的 */
  exact: boolean;
}
