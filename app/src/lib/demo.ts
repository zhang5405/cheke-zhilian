import type {
  ChatLine, ChatPreview, Contact, CustomerDetail, CustomerMatches, EmbedStatus, ImportSummary, ImportedCustomer,
  ActionList, LibraryRow, MonthStat, Overview, Provider, Routing, ScanResult, Script, ScriptOptions, SheetPreview, Tag,
  UsageRow, Vehicle, VehicleInput, VehicleMatches, WorkAction,
} from "./types";

/** `daysAgo` 天前、`hour` 点钟的 ISO 时间 */
const demoTime = (now: number, daysAgo: number, hour: number) =>
  new Date(now - daysAgo * 86_400_000 - hour * 3_600_000).toISOString();

/**
 * 虚构的联系人。只在浏览器里打开 `#demo` 时用来预览界面，一个真名都没有。
 * 想核对表格、筛选、温度条长什么样，不必去动真实数据。
 */
export const demoScan = (now = Date.now()): ScanResult => {
  const at = (daysAgo: number, hour: number) => demoTime(now, daysAgo, hour);

  const single = (
    id: string, nickname: string, remark: string, msg: number, voice: number, image: number,
    first: number, last: number, preview: string, sender: "me" | "them", friend = true,
  ): Contact => ({
    contact_id: id, nickname, remark, type: "single",
    msg_count: msg, voice_count: voice, image_count: image,
    first_msg_at: at(first, 9), last_msg_at: at(last, 14), inactive_days: last,
    last_msg_preview: preview, last_msg_sender: sender, is_friend: friend,
  });

  const contacts: Contact[] = [
    single("wxid_demo01", "李哥", "李哥-思域", 87, 12, 30, 270, 106, "落地别超过10万啊", "them"),
    single("wxid_demo02", "王姐", "", 63, 2, 9, 150, 4, "这周有空，过来看看车", "them"),
    single("wxid_demo03", "张师傅", "张师傅-凯美瑞", 214, 8, 41, 400, 12, "白色那台还有吗", "them"),
    single("wxid_demo04", "刘总", "", 156, 0, 22, 320, 41, "最近价格再帮我留意下", "me"),
    single("wxid_demo05", "陈晨", "", 9, 1, 3, 60, 3, "好的谢谢", "me"),
    single("wxid_demo06", "赵哥", "赵哥-帕萨特", 132, 5, 18, 380, 75, "预算十五六万落地", "them"),
    single("wxid_demo07", "孙丽", "", 48, 0, 11, 200, 28, "孩子上学远，想换个空间大的", "them"),
    single("wxid_demo08", "周老板", "周老板-批发", 520, 30, 160, 720, 2, "明天那批车发我看看", "them"),
    single("wxid_demo09", "吴倩", "", 26, 3, 6, 95, 130, "[图片]", "them"),
    single("wxid_demo10", "郑先生", "", 77, 4, 12, 540, 210, "再考虑考虑，家里还没商量好", "them"),
    single("wxid_demo11", "冯姐", "", 12, 0, 2, 330, 260, "先不换了", "them"),
    single("wxid_demo12", "蒋先生", "蒋先生-探岳", 301, 15, 60, 610, 6, "贷款方案发我一份", "them"),
    single("wxid_demo13", "韩阿姨", "", 5, 2, 0, 400, 340, "[语音 12.0秒]", "them"),
    {
      contact_id: "demo@chatroom", nickname: "车友交流群", remark: "", type: "group",
      msg_count: 1280, voice_count: 44, image_count: 310, first_msg_at: at(600, 8), last_msg_at: at(1, 21),
      inactive_days: 1, last_msg_preview: "周末有人去看车吗", last_msg_sender: "them", is_friend: true,
    },
    single("gh_demo", "某出行服务号", "", 36, 0, 4, 180, 20, "您有一条新的行程提醒", "them", false),
  ];

  return {
    scan_id: "demo",
    account: { wxid: "demo", nickname: "示例账号", data_dir: "" },
    scanned_at: new Date(now).toISOString(),
    total_contacts: contacts.length,
    contacts,
    warnings: [],
  };
};

/**
 * 虚构的「已导入」记录，要和 demoScan 用同一个 now。
 * 张师傅导入之后没有新消息；蒋先生导入之后又聊了 21 条。
 */
export const demoImported = (now = Date.now()): ImportedCustomer[] => [
  {
    contact_id: "wxid_demo03", imported_at: demoTime(now, 10, 11), msg_count: 214, wx_msg_count: 214,
    wx_last_msg_ts: demoTime(now, 12, 14), last_imported_msg_ts: demoTime(now, 12, 14),
  },
  {
    contact_id: "wxid_demo12", imported_at: demoTime(now, 4, 16), msg_count: 280, wx_msg_count: 280,
    wx_last_msg_ts: demoTime(now, 9, 14), last_imported_msg_ts: demoTime(now, 9, 14),
  },
];

/** 虚构的一次导入结果：有一个人没导出来 */
export const demoImportSummary = (): ImportSummary => ({
  job_id: 7,
  customers: 2,
  incremental: 1,
  messages_added: 302,
  messages_duplicates: 214,
  voice_files: 11,
  voice_missing: 2,
  failed: [{ contact_id: "wxid_abc123", message: "当前数据里没有这个联系人（没聊过，或这台电脑登录的不是这个账号）" }],
  seconds: 9,
  leftover_dir: null,
});

/**
 * 虚构的一段聊天记录，给浏览器里的预览抽屉用，一个真字都不是。
 * 最后一条落在 c.last_msg_at 上，前面的往回推，头两条落在前一天，好看出来是按天分组的。
 */
export const demoPreview = (c: Contact): ChatPreview => {
  const end = c.last_msg_at ? new Date(c.last_msg_at).getTime() : Date.now();
  const minute = 60_000;
  const line = (
    local_id: number, minutesAgo: number, sender: "me" | "them", msg_type: string, content: string,
    voice?: [number, string],
  ): ChatLine => ({
    local_id,
    sent_at: new Date(end - minutesAgo * minute).toISOString(),
    sender,
    sender_name: sender === "me" ? "我" : c.nickname,
    msg_type,
    content,
    media_type: voice ? "voice" : msg_type === "image" ? "image_mark" : "none",
    voice: voice ? { duration_sec: voice[0], transcript: voice[1] } : null,
  });
  const lastIsMine = c.last_msg_sender === "me";
  return {
    contact_id: c.contact_id,
    nickname: c.nickname,
    remark: c.remark,
    is_group: c.type === "group",
    lines: [
      line(1, 1560, "them", "text", "白色那台还有吗"),
      line(2, 1558, "me", "text", "在的，这周都在店里，有空随时来"),
      line(3, 180, "them", "image", "[图片]"),
      line(4, 178, "me", "text", "这台里程六万多公里，原版漆"),
      line(5, 170, "them", "voice", "[语音 6.0秒]", [6.0, "好的那我下午过来看看"]),
      line(6, 4, lastIsMine ? "them" : "me", "text", "行，到了提前说一声"),
      line(7, 0, lastIsMine ? "me" : "them", "text", c.last_msg_preview),
    ],
    leftover_dir: null,
  };
};

/** 虚构的设置页内容：两套模型配置、四类任务的路由、一点用量。key 只有编出来的后 3 位 */
export const demoSettings = () => ({
  providers: [
    {
      id: 1, name: "智谱", baseUrl: "https://open.bigmodel.cn/api/paas/v4", keyLast4: "6C1",
      priceIn: null, priceOut: null, extraJson: '{"thinking": {"type": "disabled"}}',
    },
    {
      id: 2, name: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", keyLast4: "k9Q",
      priceIn: 2, priceOut: 8, extraJson: "{}",
    },
  ] as Provider[],
  routing: [
    { task: "extract", providerId: 1, modelName: "GLM-4.7-Flash", temperature: 0.1, maxTokens: 4096, timeoutSec: 180, retries: 4 },
    { task: "copy", providerId: 2, modelName: "deepseek-chat", temperature: 0.7, maxTokens: 2048, timeoutSec: 120, retries: 2 },
    { task: "embed", providerId: null, modelName: "", temperature: 0, maxTokens: 0, timeoutSec: 60, retries: 2 },
    { task: "asr", providerId: 1, modelName: "glm-asr-2512", temperature: 0, maxTokens: 0, timeoutSec: 120, retries: 3, engine: "api" },
  ] as Routing[],
  usage: [
    { task: "extract", modelName: "GLM-4.7-Flash", calls: 27, promptTokens: 412_860, completionTokens: 58_104, estCost: 0 },
    { task: "extract", modelName: "glm-4.5-air", calls: 3, promptTokens: 61_320, completionTokens: 7_940, estCost: 0.62 },
  ] as UsageRow[],
});

/** 虚构的客户库。分析过的三个人各有一份画像，其中赵哥是分析之后又有了新消息 */
export const demoLibrary = (now = Date.now()): LibraryRow[] => {
  const day = 86_400_000;
  const analyzed: Record<string, Omit<LibraryRow, "id" | "name" | "nickname" | "isGroup" | "msgCount" | "lastMsgAt" | "inactiveDays">> = {
    "wxid_demo03": {
      intentLevel: "A", budgetMin: 8, budgetMax: 10, brandPref: "凯美瑞、雅阁", profileExtractedAt: new Date(now - 2 * day).toISOString(),
      profileSummary: "张师傅自己开店，平时要拉点货，家里还有两个孩子，想换一台十万以内落地的 SUV，最在意空间和油耗。已经约好下午到店看车。",
      tagCount: 8, stale: false, voicePending: 2,
    },
    "wxid_demo06": {
      intentLevel: "B", budgetMin: 15, budgetMax: 18, brandPref: "帕萨特", profileExtractedAt: new Date(now - 20 * day).toISOString(),
      profileSummary: "赵哥预算十五六万落地，在看帕萨特，比较了好几家。上个月说等发了工资再定，之后没再回消息。",
      tagCount: 5, stale: true, voicePending: 0,
    },
    "wxid_demo02": {
      intentLevel: "B", budgetMin: 6, budgetMax: 8, brandPref: "飞度", profileExtractedAt: new Date(now - 6 * day).toISOString(),
      profileSummary: "王姐想给家里添一台代步车，六到八万，看重省油和好停车。",
      tagCount: 7, stale: false, voicePending: 0,
    },
  };
  return demoScan(now)
    .contacts.filter((c) => c.type === "single")
    .slice(0, 12)
    .map((c, i) => {
      const base: LibraryRow = {
        id: i + 1,
        name: c.remark || c.nickname,
        nickname: c.nickname,
        isGroup: false,
        msgCount: c.msg_count,
        lastMsgAt: c.last_msg_at,
        inactiveDays: c.inactive_days,
        intentLevel: null,
        budgetMin: null,
        budgetMax: null,
        brandPref: null,
        profileExtractedAt: null,
        profileSummary: null,
        tagCount: 0,
        stale: false,
        voicePending: 0,
      };
      const extra = analyzed[c.contact_id];
      return extra ? { ...base, ...extra } : base;
    });
};

/** 虚构的一个客户详情（张师傅）：标签带证据，证据指向下面聊天记录里的某一条 */
export const demoDetail = (now = Date.now()): CustomerDetail => {
  const contact = demoScan(now).contacts.find((c) => c.contact_id === "wxid_demo03") ?? demoScan(now).contacts[2];
  const base = demoPreview(contact);
  const end = new Date(contact.last_msg_at ?? now).getTime();
  const at = (minutesAgo: number) => new Date(end - minutesAgo * 60_000).toISOString();
  const said = (local_id: number, minutesAgo: number, sender: "me" | "them", content: string): ChatLine => ({
    local_id,
    sent_at: at(minutesAgo),
    sender,
    sender_name: sender === "me" ? "我" : contact.nickname,
    msg_type: "text",
    content,
    media_type: "none",
    voice: null,
  });
  const messages = [
    said(8, 3000, "them", "预算十万以内，最好八九万落地"),
    said(9, 2998, "them", "平时拉点货，空间得大，轿车不考虑"),
    said(10, 2995, "me", "明白，我帮你留意"),
    ...base.lines,
  ];
  const tag = (
    id: number, category: string, key: string, value: string, confidence: number,
    evidenceMessageId: number | null, evidenceText: string | null, source: "model" | "rule" = "model",
  ): Tag => ({
    id, category, key, value, confidence, evidenceMessageId, evidenceText,
    evidenceTime: evidenceMessageId === null ? null : (messages.find((m) => m.local_id === evidenceMessageId)?.sent_at ?? null),
    correctedByUser: false, source,
  });
  const row = demoLibrary(now).find((r) => r.name === (contact.remark || contact.nickname)) ?? demoLibrary(now)[0];
  return {
    row,
    tags: [
      tag(1, "意向层", "intent_level", "A", 0.9, 5, "好的那我下午过来看看"),
      tag(2, "意向层", "buy_time", "一个月内", 0.85, 5, "好的那我下午过来看看"),
      tag(3, "需求层", "budget", "8-10万", 0.9, 8, "预算十万以内，最好八九万落地"),
      tag(4, "需求层", "body_pref", "SUV", 0.9, 9, "空间得大，轿车不考虑"),
      tag(5, "需求层", "usage", "家用、拉货", 0.85, 9, "平时拉点货"),
      tag(6, "心理层", "sensitive_point", "空间", 0.85, 9, "空间得大"),
      tag(7, "行为层", "viewed_cars", "白色那台", 0.8, 1, "白色那台还有吗"),
      tag(8, "行为层", "inactive_days", `${contact.inactive_days} 天`, 1, null, null, "rule"),
    ],
    messages,
    note: null,
    model: "GLM-4.7-Flash",
  };
};

/* ---------- 车源与匹配。都是编的车、编的人，给浏览器里 `#demo/vehicles`、`#demo/match` 看样子用 ---------- */

const car = (id: number, title: string, price: number | null, extra: Partial<Vehicle>): Vehicle => ({
  id, title, brand: "", model: "", year: null, mileage: null, price, bodyType: "", transmission: "", displacement: null,
  color: "", licenseCity: "", highlights: "", description: "", status: "active",
  createdAt: "2026-11-20T10:00:00+08:00", updatedAt: "2026-11-20T10:00:00+08:00", ...extra,
});

/** 虚构的在售车源 */
export const demoVehicles = (): Vehicle[] => [
  car(1, "2020款 丰田 凯美瑞 2.0 白 9万", 9, {
    brand: "丰田", model: "凯美瑞", year: 2020, mileage: 41000, bodyType: "轿车", transmission: "自动", displacement: 2, color: "白",
    highlights: "一手车、原版漆、可分期", description: "个人一手车，全程 4S 保养，原版漆。支持分期，首付两成。",
  }),
  car(2, "2021款 哈弗 H6 SUV 1.5T 白 7.8万", 7.8, {
    brand: "哈弗", model: "H6", year: 2021, mileage: 56000, bodyType: "SUV", transmission: "自动", displacement: 1.5, color: "白",
    highlights: "空间大、七座可选", description: "2021 款 1.5T 自动豪华型，白外黑内，后排能放平，拉货家用都行。",
  }),
  car(3, "2018款 本田 飞度 1.5 蓝 5.2万", 5.2, {
    brand: "本田", model: "飞度", year: 2018, mileage: 73000, bodyType: "轿车", transmission: "自动", displacement: 1.5, color: "蓝",
    highlights: "省油、好停车", description: "",
  }),
  car(4, "2022款 大众 帕萨特 2.0T 黑", null, {
    brand: "大众", model: "帕萨特", year: 2022, mileage: 28000, bodyType: "轿车", transmission: "自动", displacement: 2, color: "黑",
    highlights: "准新车、迈腾同平台", description: "2022 款 330TSI 豪华版，价格面议。",
  }),
  car(5, "2019款 丰田 卡罗拉 1.2T 白 6万公里 7.5万", 7.5, {
    brand: "丰田", model: "卡罗拉", year: 2019, mileage: 60000, transmission: "自动", displacement: 1.2, color: "白",
    highlights: "", description: "",
  }),
  car(6, "2021款 五菱 宏光 面包车 4万", 4, {
    brand: "五菱", model: "宏光", year: 2021, mileage: 39000, bodyType: "面包车", transmission: "手动", displacement: 1.5, color: "银",
    highlights: "能装、拉货神器", description: "",
  }),
  car(7, "2017款 别克 GL8 商务 2.5 黑 11万", 11, {
    brand: "别克", model: "GL8", year: 2017, mileage: 98000, bodyType: "MPV", transmission: "自动", displacement: 2.5, color: "黑",
    highlights: "", description: "", status: "sold",
  }),
];

/** 虚构的表格预览：车商发来的一张没有固定格式的车单 */
export const demoSheet = (): SheetPreview => ({
  fileName: "本周车单.xlsx",
  sheets: ["Sheet1", "已售"],
  sheet: "Sheet1",
  headers: ["序号", "车源", "上牌时间", "表显里程", "报价（万）", "颜色", "备注"],
  rows: [
    ["1", "2020款 凯美瑞 2.0G 豪华版", "2020-05", "4.1万", "9", "白", "一手车 可分期"],
    ["2", "哈弗H6 1.5T 自动豪华型", "2021-03", "56000", "7.8", "白", ""],
    ["3", "飞度 2018款 1.5CVT", "2018-08", "7.3万", "5.2", "蓝", "省油好停车"],
    ["4", "帕萨特 330TSI", "2022-01", "2.8万", "", "黑", "价格面议"],
    ["5", "卡罗拉 1.2T", "2019-11", "6万", "7.5", "白", ""],
  ],
  totalRows: 6,
  guess: { title: 1, year: 2, mileage: 3, price: 4, color: 5, highlights: 6 },
  remembered: null,
});

/** 导入向导里试读出来的样子（和 demoSheet 对得上） */
export const demoParsedRows = (): VehicleInput[] => [
  { title: "2020款 凯美瑞 2.0G 豪华版", brand: "丰田", model: "凯美瑞", year: 2020, mileage: 41000, price: 9, bodyType: "", transmission: "", displacement: null, color: "白", licenseCity: "", highlights: "一手车 可分期", description: "", status: "active" },
  { title: "哈弗H6 1.5T 自动豪华型", brand: "哈弗", model: "H6", year: 2021, mileage: 56000, price: 7.8, bodyType: "", transmission: "自动", displacement: 1.5, color: "白", licenseCity: "", highlights: "", description: "", status: "active" },
  { title: "飞度 2018款 1.5CVT", brand: "本田", model: "飞度", year: 2018, mileage: 73000, price: 5.2, bodyType: "", transmission: "", displacement: 1.5, color: "蓝", licenseCity: "", highlights: "省油好停车", description: "", status: "active" },
  { title: "帕萨特 330TSI", brand: "大众", model: "帕萨特", year: 2022, mileage: 28000, price: null, bodyType: "", transmission: "", displacement: null, color: "黑", licenseCity: "", highlights: "价格面议", description: "", status: "active" },
  { title: "卡罗拉 1.2T", brand: "丰田", model: "卡罗拉", year: 2019, mileage: 60000, price: 7.5, bodyType: "", transmission: "", displacement: 1.2, color: "白", licenseCity: "", highlights: "", description: "", status: "active" },
];

const demoReason = (points: number, text: string, quote: string | null = null) => ({
  points, text, quote, evidenceMessageId: quote ? 8 : null,
});

/** 虚构的「人找车」：给张师傅（预算 8–10 万、要 SUV、拉货、在意空间）排在售的车 */
export const demoVehicleMatches = (semantic: boolean): VehicleMatches => {
  const cars = demoVehicles().filter((v) => v.status === "active");
  const withMatch = (id: number, score: number, reasons: ReturnType<typeof demoReason>[], similarity: number | null): VehicleMatches["items"][number] => ({
    ...cars.find((v) => v.id === id)!, score, reasons, similarity,
  });
  return {
    semantic,
    items: [
      withMatch(2, 47, [
        demoReason(20, "客户要拉货，这台是七座的", "平时拉点货，空间得大"),
        demoReason(10, "7.8万，在客户的预算里", "预算十万以内，最好八九万落地"),
        demoReason(8, "客户在意「空间」，这台车的介绍里提到了", "空间得大"),
        demoReason(5, "客户想要白色，这台正是白的", "白色的那台还有吗"),
        ...(semantic ? [demoReason(9, "意思上也对得上：这台车的介绍和客户聊到的需求很像")] : []),
      ], semantic ? 0.84 : null),
      withMatch(5, 20, [
        demoReason(10, "7.5万，在客户的预算里", "预算十万以内，最好八九万落地"),
        demoReason(10, "里程6万公里，没超过客户说的「里程十万公里以内」", "里程十万公里以内"),
      ], semantic ? 0.61 : null),
      withMatch(1, 10, [demoReason(10, "9万，在客户的预算里", "预算十万以内，最好八九万落地")], semantic ? 0.55 : null),
      withMatch(3, 0, [demoReason(0, "5.2万，比预算下限还低2.8万", "预算十万以内")], semantic ? 0.48 : null),
      withMatch(4, 0, [demoReason(0, "价格还没填，没法和客户的预算比")], semantic ? 0.52 : null),
    ],
    excluded: [{ id: 6, title: cars.find((v) => v.id === 6)!.title, reason: "要4万，比客户的预算（8到10万）低不少" }],
  };
};

/** 虚构的「车找人」：给那台哈弗 H6 排客户 */
export const demoCustomerMatches = (now: number, semantic: boolean): CustomerMatches => {
  const rows = demoLibrary(now);
  const withMatch = (name: string, score: number, reasons: ReturnType<typeof demoReason>[], similarity: number | null): CustomerMatches["items"][number] => ({
    ...rows.find((r) => r.name === name)!, score, reasons, similarity,
  });
  return {
    semantic,
    unfit: 0,
    notBuying: 1,
    unanalyzed: 8,
    items: [
      withMatch("张师傅-凯美瑞", 55, [
        demoReason(20, "客户要拉货，这台是七座的", "平时拉点货"),
        demoReason(15, "意向 A，一个月内要买", "好的那我下午过来看看"),
        demoReason(15, "12天前还聊过，趁热打铁"),
        demoReason(5, "客户想要白色，这台正是白的", "白色那台还有吗"),
      ], semantic ? 0.86 : null),
      withMatch("孙丽", 30, [
        demoReason(8, "客户在意「空间」，这台车的介绍里提到了", "孩子上学远，想换个空间大的"),
        demoReason(15, "4天前还聊过，趁热打铁"),
        demoReason(7, "意思上也对得上：这台车的介绍和客户聊到的需求很像"),
      ], semantic ? 0.79 : null),
      withMatch("王姐", 12, [demoReason(12, "客户日常代步，SUV 也合适", "这周有空，过来看看车")], semantic ? 0.44 : null),
    ],
  };
};

/** 虚构的向量状态：配了智谱的 embedding-3，客户都算了，车还差一台 */
export const demoEmbedStatus = (): EmbedStatus => ({
  configured: true, provider: "智谱", model: "embedding-3", customersDone: 3, customersTotal: 3, vehiclesDone: 6, vehiclesTotal: 7,
});

/** 虚构的话术选项（和 Rust 那边 `scripts.rs` 的一致）。浏览器预览用 */
export const demoScriptOptions = (): ScriptOptions => ({
  scenes: [
    { id: "wake", label: "断联激活", hint: "有一阵没聊了，重新接上", needsVehicle: false, extra: null },
    { id: "arrival", label: "新车到店", hint: "新到一台正合他要的车，告诉他", needsVehicle: true, extra: null },
    {
      id: "bargain", label: "砍价应对", hint: "他嫌贵、在压价，接住", needsVehicle: true,
      extra: { key: "bargain", label: "他怎么说的", placeholder: "比如：他说别家同款便宜八千。不填就按聊天记录里他的顾虑写", required: false },
    },
    {
      id: "holiday", label: "节日关怀", hint: "过节问候，顺带提一句车", needsVehicle: false,
      extra: { key: "holiday", label: "什么节", placeholder: "比如：中秋、国庆、春节", required: true },
    },
    {
      id: "price_drop", label: "降价通知", hint: "他看过的车降价了", needsVehicle: true,
      extra: { key: "price", label: "现在的价格（万）", placeholder: "比如 7.2", required: true },
    },
    {
      id: "compare", label: "竞品对比", hint: "他在别处看了一台，帮着比一比", needsVehicle: false,
      extra: { key: "rival", label: "他在看的那台", placeholder: "比如：别家的 2020 款帕萨特，9 万", required: true },
    },
  ],
  tones: [
    { id: "buddy", label: "老熟人", hint: "像老朋友随口一说，可以带点口头语" },
    { id: "pro", label: "专业顾问", hint: "靠谱、有条理，说得出车况和数字" },
    { id: "brief", label: "简洁", hint: "一两句说完，不啰嗦" },
  ],
  angles: [
    { id: "price", label: "价格型", hint: "从钱划不划算切入" },
    { id: "emotion", label: "情感型", hint: "从他为什么要换车、家里的事切入" },
    { id: "scarcity", label: "稀缺型", hint: "从这台车现在有人抢切入，只说真有的情况" },
  ],
  outcomes: ["", "sent", "replied", "visited"],
});

const demoScript = (id: number, batch: string, customerId: number, customerName: string, scene: string, tone: string, angle: string, content: string, extra: Partial<Script> = {}): Script => ({
  id, batch, customerId, customerName, vehicleId: 2, scene, tone, angle, content, original: null, warnings: [],
  model: "GLM-4.7-Flash", favorite: false, outcome: "",
  createdAt: "2026-11-30T09:30:00+08:00", updatedAt: "2026-11-30T09:30:00+08:00", ...extra,
});

/** 虚构的话术记录：给张师傅写过两组 */
export const demoScripts = (): Script[] => [
  demoScript(6, "20261130-093000-1", 3, "张师傅-凯美瑞", "arrival", "buddy", "scarcity", "白色那台哈弗 H6 到店了，就这一台，后排能放平。您说要拉点货，正合适。这周都在店里，有空过来看看？", { favorite: true }),
  demoScript(5, "20261130-093000-1", 3, "张师傅-凯美瑞", "arrival", "buddy", "emotion", "张师傅，家里两个孩子，上次您说想要台空间大的。刚到一台七座的白色 H6，7.8 万，后排能放平能装货。有空带家里人来看看？"),
  demoScript(4, "20261130-093000-1", 3, "张师傅-凯美瑞", "arrival", "buddy", "price", "张师傅，您说预算八九万落地。刚到一台哈弗 H6，7.8 万，比您看的那台还便宜些。想了解随时问我。", { outcome: "sent" }),
  demoScript(3, "20261128-141500-7", 3, "张师傅-凯美瑞", "wake", "pro", "scarcity", "张师傅，上次问的白色车这批只剩两台了，都在店里。您什么时候方便，我提前留出来？", { warnings: ["「只剩」这种说法要确实才说"], favorite: true }),
  demoScript(2, "20261128-141500-7", 3, "张师傅-凯美瑞", "wake", "pro", "emotion", "张师傅，好久没聊了。上回您说平时要拉点货，最近到了几台空间大的，想起来了跟您说一声。不着急，有空看看。"),
  demoScript(1, "20261128-141500-7", 2, "王姐", "wake", "brief", "price", "王姐，上次您说六到八万想找台省油的代步车，最近飞度降价了，5.2 万。有空看看？"),
];

/* ---------- 工作台。都是编的 ---------- */

/** 虚构的工作台顶上那一行数 */
export const demoOverview = (): Overview => ({
  customers: 12, analyzed: 3, intentA: 1, intentB: 2, cooling: 1, sleeping: 1, stale: 1, vehicles: 6, sentToday: 1, repliedToday: 0,
});

/** 虚构的今日行动清单：张师傅正该跟，赵哥凉了又有新消息，王姐几天前聊过 */
export const demoActions = (now: number): ActionList => {
  const rows = demoLibrary(now);
  const cars = demoVehicles().filter((v) => v.status === "active");
  const withAction = (name: string, priority: number, why: string, carId: number, score: number, reason: string, contactedToday = false): WorkAction => ({
    ...rows.find((r) => r.name === name)!,
    priority, why, contactedToday,
    vehicle: (() => {
      const car = cars.find((v) => v.id === carId);
      return car ? { id: car.id, title: car.title, price: car.price, score, reason } : null;
    })(),
  });
  return {
    total: 3,
    items: [
      withAction("张师傅-凯美瑞", 100, "A 级意向，12 天没聊，正该跟", 2, 25, "客户点名过「哈弗H6」，就是这台"),
      withAction("赵哥-帕萨特", 68, "B 级意向，75 天没聊，有点凉了；分析之后又聊了，先重新分析", 4, 25, "客户点名过「帕萨特」，就是这台"),
      withAction("王姐", 36, "B 级意向，4 天没聊，几天没聊了", 3, 25, "客户点名过「飞度」，就是这台", true),
    ],
  };
};

/** 虚构的月度统计 */
export const demoMonthly = (): MonthStat[] => [
  { month: "2026-11", sent: 14, replied: 5, visited: 2, reactivated: 1 },
  { month: "2026-10", sent: 9, replied: 2, visited: 0, reactivated: 1 },
  { month: "2026-09", sent: 0, replied: 0, visited: 0, reactivated: 0 },
  { month: "2026-08", sent: 3, replied: 0, visited: 0, reactivated: 0 },
  { month: "2026-07", sent: 0, replied: 0, visited: 0, reactivated: 0 },
  { month: "2026-06", sent: 0, replied: 0, visited: 0, reactivated: 0 },
];
