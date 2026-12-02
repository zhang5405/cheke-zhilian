import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, Checkbox, Drawer, Empty, Input, InputNumber, Modal, Segmented, Select, Spin, Table, Tag, Tooltip } from "antd";
import type { ColumnsType } from "antd/es/table";
import dayjs from "dayjs";
import ChatTimeline from "../../components/ChatTimeline";
import ColdMeter from "../../components/ColdMeter";
import { stagger } from "../../components/PageShell";
import {
  engineStatus, importSelected, importedCustomers, inDesktop, onEngineProgress, onImportProgress, previewContact,
  scanWechat, toEngineError,
} from "../../lib/api";
import { demoImported, demoImportSummary, demoPreview, demoScan } from "../../lib/demo";
import {
  dateRange, displayName, estimateTokens, fmtInt, fmtTokens, importState, importStateLabel, type ImportState,
} from "../../lib/format";
import type {
  ChatPreview, Contact, EngineError, EngineProgress, EngineStatus, ImportProgress, ImportSummary,
  ImportedCustomer, ScanResult,
} from "../../lib/types";

/** 预设快捷筛选，条件来自规划 2.1 节。第二个参数是这个人的导入状态 */
const PRESETS: { value: string; label: string; hint: string; test: (c: Contact, state: ImportState) => boolean }[] = [
  {
    value: "dormant", label: "沉睡客户", hint: "单聊 · 断联超过 30 天 · 消息不少于 10 条",
    test: (c) => c.type === "single" && (c.inactive_days ?? 0) > 30 && c.msg_count >= 10,
  },
  {
    value: "recent", label: "近期高意向", hint: "近 90 天聊过 · 消息不少于 50 条",
    test: (c) => (c.inactive_days ?? Infinity) < 90 && c.msg_count >= 50,
  },
  {
    value: "new", label: "新客户", hint: "近半年聊过 · 还没导入过",
    test: (c, state) => (c.inactive_days ?? Infinity) < 182 && state === "none",
  },
  { value: "all", label: "全部", hint: "所有有聊天记录的联系人", test: () => true },
];

/** 按导入状态筛。值和 `ImportState` 一致，外加一个「全部」 */
const STATE_FILTERS: { value: ImportState | "all"; label: string }[] = [
  { value: "all", label: "全部" },
  { value: "none", label: "未导入" },
  { value: "stale", label: "有新消息" },
  { value: "done", label: "已是最新" },
];

/** 导入状态排序：有新消息的排前面，好先补；没导入的其次 */
const STATE_RANK: Record<ImportState, number> = { stale: 0, none: 1, done: 2 };

type SortOrder = "descend" | "ascend";

/**
 * 排序方式。`column` 是表格里对应那一列的 key。
 * 「最新添加」按第一次聊天的时间排：引擎给的清单里没有加好友的时间，这是最接近的。
 */
const SORTS: { value: string; label: string; hint: string; column: string; order: SortOrder }[] = [
  { value: "cold", label: "断联最久", column: "inactive_days", order: "descend", hint: "越久没聊的越靠前" },
  { value: "recent", label: "最近联系", column: "last", order: "descend", hint: "最后一条消息越近的越靠前" },
  {
    value: "newest", label: "最新添加", column: "first", order: "descend",
    hint: "第一次聊天的时间越近越靠前，新加的客户在最前面",
  },
  { value: "many", label: "消息最多", column: "msgs", order: "descend", hint: "聊得越多的越靠前" },
  { value: "state", label: "导入状态", column: "state", order: "ascend", hint: "有新消息的、没导入的、已是最新的" },
];

/** 预览抽屉里现在是什么 */
type PreviewState =
  | { contact: Contact; status: "loading" }
  | { contact: Contact; status: "ready"; data: ChatPreview }
  | { contact: Contact; status: "error"; message: string };

/** 引擎的阶段 → 给销售看的说法 */
const STAGE_LABELS: Record<string, string> = {
  starting: "准备中", key: "读取密钥", decrypt: "解密聊天数据库", snapshot: "组装快照",
  indexing: "整理联系人", done: "完成", error: "失败",
};
/** 扫描要走的四步。密钥还能用时会跳过第一步 */
const STEPS = ["key", "decrypt", "snapshot", "indexing"];

const toMap = (rows: ImportedCustomer[]) => new Map(rows.map((r) => [r.contact_id, r]));
const toTime = (iso: string | null) => (iso ? dayjs(iso).valueOf() : 0);

export default function WechatImport() {
  const desktop = inDesktop();
  // 在浏览器里用 `#demo/customers` 预览界面；后面再跟一段（progress / result / error / preview）
  // 可以直接看到导入进行中、导入结果、导入出错、预览抽屉的样子
  const demo = !desktop && location.hash.startsWith("#demo");
  const scenario = demo ? (location.hash.split("/")[2] ?? "") : "";
  const [demoNow] = useState(() => Date.now());

  const [status, setStatus] = useState<EngineStatus | null>(null);
  const [scan, setScan] = useState<ScanResult | null>(() => (demo ? demoScan(demoNow) : null));
  const [progress, setProgress] = useState<EngineProgress | null>(null);
  const [failure, setFailure] = useState<EngineError | null>(null);
  const [imported, setImported] = useState<Map<string, ImportedCustomer>>(
    () => (demo ? toMap(demoImported(demoNow)) : new Map()),
  );
  // 加密库打不开时的原因。这种情况下扫描照常，但导不了
  const [dbBlocked, setDbBlocked] = useState<string | null>(null);
  const [importing, setImporting] = useState<ImportProgress | null>(() =>
    scenario === "progress" ? { phase: "writing", percent: 62, done: 62, total: 100 } : null,
  );
  const [importResult, setImportResult] = useState<ImportSummary | null>(() =>
    scenario === "result" ? demoImportSummary() : null,
  );
  const [importError, setImportError] = useState<EngineError | null>(() =>
    scenario === "error"
      ? {
          code: "KILLED",
          message:
            "导入引擎被别的程序强行结束了，多数是安全软件拦截。请把本程序和 微信记录导出.exe 加进安全软件的信任列表，再重新导入。\n\n出错之前已经导入 3 个联系人、412 条消息，这些都存好了；重新导入会接着来。",
        }
      : null,
  );
  const [preview, setPreview] = useState<PreviewState | null>(() => {
    if (scenario !== "preview") return null;
    const contact = demoScan(demoNow).contacts.find((c) => c.contact_id === "wxid_demo03");
    return contact ? { contact, status: "ready", data: demoPreview(contact) } : null;
  });
  // 预览要跑引擎，同一时间只能跑一个。连点两下时第二下不发出去
  const previewBusy = useRef(false);
  // 预览时先选上三个人，好看到底部的选择栏
  const [selected, setSelected] = useState<string[]>(() =>
    demo ? ["wxid_demo01", "wxid_demo02", "wxid_demo03"] : [],
  );
  const [preset, setPreset] = useState(PRESETS[0].value);
  const [stateFilter, setStateFilter] = useState<ImportState | "all">("all");
  const [sort, setSort] = useState<(typeof SORTS)[number]>(SORTS[0]);
  const [keyword, setKeyword] = useState("");
  const [minDays, setMinDays] = useState<number | null>(null);
  const [maxDays, setMaxDays] = useState<number | null>(null);
  const [minMsg, setMinMsg] = useState<number | null>(null);
  const [includeGroups, setIncludeGroups] = useState(false);
  const [showNonFriends, setShowNonFriends] = useState(false);

  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    let stopEngine: (() => void) | undefined;
    let stopImport: (() => void) | undefined;
    onEngineProgress((p) => alive.current && setProgress(p))
      .then((fn) => (alive.current ? (stopEngine = fn) : fn()))
      .catch(() => {});
    // 只有导入进行中时才记进度，免得迟到的旧事件把界面又点着
    onImportProgress((p) => alive.current && setImporting((prev) => (prev ? p : prev)))
      .then((fn) => (alive.current ? (stopImport = fn) : fn()))
      .catch(() => {});
    engineStatus()
      .then((s) => alive.current && setStatus(s))
      .catch(() => alive.current && setStatus(null));
    return () => {
      alive.current = false;
      stopEngine?.();
      stopImport?.();
    };
  }, []);

  /** 读一遍「已经导入过谁」。导入不成也要读：中途出错时前面的人已经入库了 */
  function refreshImported() {
    importedCustomers()
      .then((rows) => {
        if (!alive.current) return;
        setImported(toMap(rows));
        setDbBlocked(null);
      })
      .catch((e) => alive.current && setDbBlocked(toEngineError(e).message));
  }
  useEffect(() => {
    if (desktop) refreshImported();
    // 这个函数不依赖任何会变的东西，挂载时读一次就够
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop]);

  async function startScan() {
    setFailure(null);
    setSelected([]);
    setPreview(null);
    setProgress({ stage: "starting", percent: 0, current: "", eta_sec: null });
    try {
      setScan(await scanWechat());
    } catch (e) {
      setFailure(toEngineError(e));
    } finally {
      setProgress(null);
    }
  }

  async function startImport() {
    if (!scan || selected.length === 0) return;
    const ids = selected.slice();
    setImportError(null);
    setImportResult(null);
    setPreview(null);
    setImporting({ phase: "exporting", percent: 0, done: 0, total: ids.length });
    try {
      const summary = await importSelected(ids, scan.scan_id);
      setImportResult(summary);
      // 选过的人已经进库，清掉选择，免得再导一遍
      setSelected([]);
    } catch (e) {
      setImportError(toEngineError(e));
    } finally {
      setImporting(null);
      refreshImported();
    }
  }

  function confirmImport() {
    // 之前导入过的这次只补新消息，先说清楚
    const again = contacts.filter((c) => selected.includes(c.contact_id) && importState(c, imported) !== "none").length;
    Modal.confirm({
      title: `导入选中的 ${fmtInt(selected.length)} 个客户？`,
      content: (
        <div className="confirm-body">
          <p>
            约 {fmtInt(pickedMsgs)} 条消息，其中语音 {fmtInt(pickedVoice)} 条。
          </p>
          {again > 0 && <p>{again} 个客户之前导入过，这次只补导入之后的新消息。</p>}
          <p>聊天记录存进本机的加密库，只有这台电脑打得开。导出的明文文件写完就删。</p>
        </div>
      ),
      okText: "开始导入",
      cancelText: "再想想",
      // 不返回 Promise：让确认框马上关掉，进度在页面上看
      onOk: () => {
        void startImport();
      },
    });
  }

  /** 看这个人最近的聊天记录。导入之前先看一眼，读完明文就删 */
  async function openPreview(contact: Contact) {
    if (previewBusy.current || importing) return;
    previewBusy.current = true;
    setPreview({ contact, status: "loading" });
    try {
      const data = demo ? demoPreview(contact) : await previewContact(contact.contact_id);
      if (alive.current) setPreview({ contact, status: "ready", data });
    } catch (e) {
      if (alive.current) setPreview({ contact, status: "error", message: toEngineError(e).message });
    } finally {
      previewBusy.current = false;
    }
  }

  function toggleSelected(contactId: string) {
    setSelected((prev) => (prev.includes(contactId) ? prev.filter((id) => id !== contactId) : [...prev, contactId]));
  }

  const contacts = scan?.contacts ?? [];
  const stateOf = (c: Contact) => importState(c, imported);

  const filtered = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    const test = PRESETS.find((p) => p.value === preset)?.test ?? (() => true);
    return contacts.filter(
      (c) =>
        test(c, stateOf(c)) &&
        (stateFilter === "all" || stateOf(c) === stateFilter) &&
        (includeGroups || c.type === "single") &&
        (showNonFriends || c.is_friend) &&
        (!kw ||
          c.nickname.toLowerCase().includes(kw) ||
          c.remark.toLowerCase().includes(kw) ||
          c.last_msg_preview.toLowerCase().includes(kw)) &&
        (minDays === null || (c.inactive_days ?? 0) >= minDays) &&
        (maxDays === null || (c.inactive_days ?? 0) <= maxDays) &&
        (minMsg === null || c.msg_count >= minMsg),
    );
    // stateOf 只依赖 imported，它已经在依赖里了
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [contacts, preset, stateFilter, keyword, includeGroups, showNonFriends, minDays, maxDays, minMsg, imported]);

  const picked = useMemo(() => {
    const keys = new Set(selected);
    return contacts.filter((c) => keys.has(c.contact_id));
  }, [contacts, selected]);
  const pickedMsgs = picked.reduce((s, c) => s + c.msg_count, 0);
  const pickedVoice = picked.reduce((s, c) => s + c.voice_count, 0);

  const singles = contacts.filter((c) => c.type === "single").length;
  const friends = contacts.filter((c) => c.is_friend).length;
  const importedCount = contacts.filter((c) => stateOf(c) !== "none").length;
  const staleCount = contacts.filter((c) => stateOf(c) === "stale").length;

  // 排序是受控的：只有当前这一列带 sortOrder，别的列点了会走 onChange 改回来
  const orderOf = (column: string): SortOrder | null => (sort.column === column ? sort.order : null);
  const columns: ColumnsType<Contact> = [
    {
      title: "昵称 / 备注", key: "name", width: 150,
      render: (_, c) => (
        <div className="who">
          <div className="who-name">{displayName(c)}</div>
          {c.remark && c.remark !== c.nickname && <div className="who-sub">{c.nickname}</div>}
        </div>
      ),
    },
    {
      title: "消息", key: "msgs", width: 96, align: "right",
      sorter: (a, b) => a.msg_count - b.msg_count,
      sortOrder: orderOf("msgs"),
      render: (_, c) => (
        <div className="msgs">
          <span className="mono">{fmtInt(c.msg_count)}</span>
          <span className="marks">
            {c.voice_count > 0 && <span>语音 {c.voice_count}</span>}
            {c.image_count > 0 && <span>图片 {c.image_count}</span>}
          </span>
        </div>
      ),
    },
    {
      title: "聊天时间", key: "first", width: 134,
      sorter: (a, b) => toTime(a.first_msg_at) - toTime(b.first_msg_at),
      sortOrder: orderOf("first"),
      render: (_, c) => (
        <span className="mono range">{dateRange(c.first_msg_at, c.last_msg_at)}</span>
      ),
    },
    {
      title: "断联", dataIndex: "inactive_days", key: "inactive_days", width: 116,
      sorter: (a, b) => (a.inactive_days ?? -1) - (b.inactive_days ?? -1),
      sortOrder: orderOf("inactive_days"),
      render: (d: number | null) => <ColdMeter days={d} />,
    },
    {
      title: "最近一条", key: "last",
      sorter: (a, b) => toTime(a.last_msg_at) - toTime(b.last_msg_at),
      sortOrder: orderOf("last"),
      render: (_, c) => (
        <div className="preview">
          {c.last_msg_sender && (
            <span className={`sender ${c.last_msg_sender}`}>{c.last_msg_sender === "me" ? "我" : "对方"}</span>
          )}
          <button
            type="button"
            className="preview-link"
            title="点开看最近的聊天记录"
            disabled={!!importing}
            onClick={(e) => {
              e.stopPropagation();
              void openPreview(c);
            }}
          >
            {c.last_msg_preview || "—"}
          </button>
        </div>
      ),
    },
    {
      title: "类型", dataIndex: "type", width: 60,
      render: (t: Contact["type"]) => <Tag className={`tag ${t}`}>{t === "group" ? "群聊" : "单聊"}</Tag>,
    },
    {
      title: "导入状态", key: "state", width: 104,
      sorter: (a, b) => STATE_RANK[stateOf(a)] - STATE_RANK[stateOf(b)],
      sortOrder: orderOf("state"),
      render: (_, c) => {
        const state = stateOf(c);
        return (
          <Tag className={`tag imp ${state}`}>
            {importStateLabel(state, imported.get(c.contact_id)?.imported_at)}
          </Tag>
        );
      },
    },
  ];

  const canStart = desktop && !!status?.found && !progress && !importing;
  // 浏览器预览时按钮亮着，只是点了不会真的导入
  const canImport = picked.length > 0 && !importing && !progress && !dbBlocked && (demo || desktop);
  const current = PRESETS.find((p) => p.value === preset) ?? PRESETS[0];
  const filtering = Boolean(
    stateFilter !== "all" || keyword || minDays !== null || maxDays !== null || minMsg !== null ||
    includeGroups || showNonFriends,
  );
  const nameOf = (id: string) => {
    const c = contacts.find((x) => x.contact_id === id);
    return c ? displayName(c) : id;
  };
  const previewPicked = preview ? selected.includes(preview.contact.contact_id) : false;

  return (
    <>
      {!desktop && (
        <Alert
          className="rise" style={stagger(1)} type="info" showIcon
          message="这是在浏览器里打开的界面预览。扫描和导入只能在桌面程序里用。"
        />
      )}

      {desktop && dbBlocked && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message="本机的加密库打不开，现在导不了客户"
          description={<div className="err">{dbBlocked}</div>}
        />
      )}

      {desktop && !scan && !progress && (
        <section className="card intro rise" style={stagger(1)}>
          <div className="intro-copy">
            <h3>从微信把客户拉进来</h3>
            <p>扫描只建索引、不读出聊天内容，全程在本机完成。扫完你挑要导入的人，才进入下一步。</p>
            <ul className="checks">
              <li>需要微信 4.x 处于登录状态，并且开着</li>
              <li data-ok={status?.found ?? false}>
                {status?.found ? "导入引擎已就位" : `找不到导入引擎：${status?.path ?? "正在找…"}`}
              </li>
              <li>联系人清单是明文，读完就删，不留在硬盘上</li>
            </ul>
          </div>
          <div className="intro-action">
            <Button type="primary" size="large" onClick={startScan} disabled={!canStart}>
              开始扫描微信记录
            </Button>
            <p>第一次扫描要读一次密钥，可能要几十秒；之后几秒就好。</p>
          </div>
        </section>
      )}

      {progress && <ScanProgress p={progress} />}
      {importing && <ImportProgressCard p={importing} />}

      {failure && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message="扫描没成功"
          description={<div className="err">{failure.message}</div>}
          action={
            <Button size="small" onClick={startScan} disabled={!canStart}>
              重试
            </Button>
          }
        />
      )}

      {importError && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message="导入没有全部完成"
          description={<div className="err">{importError.message}</div>}
          action={
            <Button size="small" onClick={() => setImportError(null)}>
              关闭
            </Button>
          }
        />
      )}

      {scan && (
        <>
          <section className="stats rise" style={stagger(2)}>
            <Stat label="有聊天记录的联系人" value={contacts.length} note={`好友 ${fmtInt(friends)} 人`} />
            <Stat label="单聊" value={singles} note={`群聊 ${fmtInt(contacts.length - singles)} 个`} />
            <Stat label="沉睡客户" value={contacts.filter((c) => PRESETS[0].test(c, stateOf(c))).length} note="断联超过 30 天" />
            <Stat
              label="已导入"
              value={importedCount}
              note={staleCount > 0 ? `其中 ${fmtInt(staleCount)} 人有新消息` : "都在加密库里"}
            />
            <div className="stat scan-meta">
              <span className="stat-label">扫描于</span>
              <span className="mono">{dayjs(scan.scanned_at).format("MM-DD HH:mm")}</span>
              <span className="stat-note">{demo ? "示例数据" : `账号：${scan.account.nickname || scan.account.wxid}`}</span>
            </div>
          </section>

          {scan.warnings.length > 0 && (
            <Alert
              className="rise" style={stagger(3)} type="warning" showIcon
              message="扫描完成了，但有几处要留意" description={<ul className="warn-list">{scan.warnings.map((w) => <li key={w}>{w}</li>)}</ul>}
            />
          )}

          <section className="card rise" style={stagger(scan.warnings.length ? 4 : 3)}>
            <div className="toolbar">
              <Segmented
                value={preset}
                onChange={(v) => setPreset(String(v))}
                options={PRESETS.map((p) => ({
                  value: p.value,
                  label: (
                    <>
                      {p.label} <span className="mono cnt">{fmtInt(contacts.filter((c) => p.test(c, stateOf(c))).length)}</span>
                    </>
                  ),
                }))}
              />
              <span className="preset-hint">{current.hint}</span>
              <Button
                size="small"
                disabled={!!importing}
                onClick={() => setSelected((prev) => Array.from(new Set([...prev, ...filtered.map((c) => c.contact_id)])))}
              >
                全选筛选结果
              </Button>
              {desktop && scan && (
                <Button size="small" onClick={startScan} disabled={!canStart}>
                  重新扫描
                </Button>
              )}
            </div>
            <div className="filters">
              <Input
                allowClear placeholder="搜昵称、备注或最近一条消息" value={keyword}
                onChange={(e) => setKeyword(e.target.value)} style={{ width: 250 }}
              />
              <Tooltip title={sort.hint}>
                <label className="filter">
                  排序
                  <Select
                    size="small" value={sort.value} style={{ width: 104 }} popupMatchSelectWidth={false}
                    onChange={(v) => setSort(SORTS.find((s) => s.value === v) ?? SORTS[0])}
                    options={SORTS.map((s) => ({ value: s.value, label: s.label }))}
                  />
                </label>
              </Tooltip>
              <label className="filter">
                断联
                <InputNumber min={0} precision={0} value={minDays} onChange={(v) => setMinDays(v)} placeholder="最少" />
                ~
                <InputNumber min={0} precision={0} value={maxDays} onChange={(v) => setMaxDays(v)} placeholder="最多" />
                天
              </label>
              <label className="filter">
                消息不少于
                <InputNumber min={0} precision={0} value={minMsg} onChange={(v) => setMinMsg(v)} placeholder="条数" />
              </label>
              <label className="filter">
                导入状态
                <Select
                  size="small" value={stateFilter} onChange={(v) => setStateFilter(v)} style={{ width: 108 }}
                  options={STATE_FILTERS}
                />
              </label>
              <Checkbox checked={includeGroups} onChange={(e) => setIncludeGroups(e.target.checked)}>
                包含群聊
              </Checkbox>
              <Checkbox checked={showNonFriends} onChange={(e) => setShowNonFriends(e.target.checked)}>
                显示非好友
              </Checkbox>
              {filtering && (
                <Button
                  type="link" size="small"
                  onClick={() => {
                    setKeyword(""); setMinDays(null); setMaxDays(null); setMinMsg(null);
                    setIncludeGroups(false); setShowNonFriends(false); setStateFilter("all");
                  }}
                >
                  清除筛选
                </Button>
              )}
            </div>
            <Table<Contact>
              className="ledger"
              rowKey="contact_id"
              size="small"
              tableLayout="fixed"
              scroll={{ x: 820 }}
              columns={columns}
              dataSource={filtered}
              onChange={(_pagination, _filters, sorter) => {
                // 点了表头的排序箭头：跟着改，下拉框和表头说的是同一件事
                if (!Array.isArray(sorter) && sorter.order && sorter.columnKey) {
                    const known = SORTS.find((s) => s.column === sorter.columnKey && s.order === sorter.order);
                    // 不在下拉框那几种里的组合（比如反过来排）也照排，只是下拉框显示成空的
                    setSort(known ?? { value: "", label: "", hint: "", column: String(sorter.columnKey), order: sorter.order });
                }
              }}
              onRow={(record) => ({
                className: "clickable",
                onClick: (e) => {
                  // 勾选框那一格不算，那里是勾人，不是看记录
                  if ((e.target as HTMLElement).closest(".ant-table-row-selection-column")) return;
                  void openPreview(record);
                },
              })}
              rowSelection={{
                selectedRowKeys: selected,
                preserveSelectedRowKeys: true,
                onChange: (keys) => setSelected(keys.map(String)),
              }}
              pagination={{ pageSize: 50, showSizeChanger: false, showTotal: (t) => `筛选出 ${fmtInt(t)} 人` }}
              locale={{ emptyText: <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="没有符合条件的人" /> }}
            />
          </section>

          <div className={`select-bar${picked.length ? " on" : ""}`} aria-live="polite">
            <span>
              已选 <b className="mono">{fmtInt(picked.length)}</b> 人
            </span>
            <span>
              约 <b className="mono">{fmtInt(pickedMsgs)}</b> 条消息
            </span>
            <span>
              语音 <b className="mono">{fmtInt(pickedVoice)}</b> 条
            </span>
            <Tooltip title={`按每条约 40 个 token 粗估，只是个量级`}>
              <span className="tip">
                粗估 <b className="mono">{fmtTokens(estimateTokens(pickedMsgs))}</b> token
              </span>
            </Tooltip>
            {picked.length > 0 && !importing && (
              <Button type="text" size="small" onClick={() => setSelected([])}>
                清空选择
              </Button>
            )}
            <Tooltip title={dbBlocked ? undefined : "把选中客户的聊天记录存进本机加密库"}>
              <Button type="primary" disabled={!canImport} onClick={confirmImport}>
                导入选中客户
              </Button>
            </Tooltip>
          </div>
        </>
      )}

      <Modal
        open={importResult !== null}
        title="导入完成"
        width={640}
        footer={
          <Button type="primary" onClick={() => setImportResult(null)}>
            知道了
          </Button>
        }
      >
        {importResult && (
          <div className="import-result">
            <dl className="result-facts">
              <div>
                <dt>导入的客户</dt>
                <dd className="mono">{fmtInt(importResult.customers)}</dd>
              </div>
              <div>
                <dt>新增消息</dt>
                <dd className="mono">{fmtInt(importResult.messages_added)}</dd>
              </div>
              <div>
                <dt>带音频的语音</dt>
                <dd className="mono">{fmtInt(importResult.voice_files)}</dd>
              </div>
              <div>
                <dt>用时</dt>
                <dd className="mono">{importResult.seconds} 秒</dd>
              </div>
            </dl>
            <p className="result-note">
              {[
                importResult.incremental > 0 &&
                  `其中 ${fmtInt(importResult.incremental)} 个客户之前导入过，这次只补了新增的消息。`,
                importResult.messages_duplicates > 0 &&
                  `${fmtInt(importResult.messages_duplicates)} 条消息已经在库里，没有重复写入。`,
                importResult.voice_missing > 0 &&
                  `${fmtInt(importResult.voice_missing)} 条语音在本机已经没有音频，只能看到「[语音]」标记。`,
              ]
                .filter(Boolean)
                .join(" ") || "聊天记录已经存进本机的加密库。"}
            </p>
            {importResult.failed.length > 0 && (
              <Alert
                type="warning" showIcon
                message={`${importResult.failed.length} 个客户没导出来，其余的已经存好`}
                description={
                  <ul className="fail-list">
                    {importResult.failed.map((f) => (
                      <li key={f.contact_id}>
                        <b>{nameOf(f.contact_id)}</b>：{f.message}
                      </li>
                    ))}
                  </ul>
                }
              />
            )}
            {importResult.leftover_dir && (
              <Alert
                type="error" showIcon
                message="导出目录没能删掉，里面是明文的聊天记录"
                description={<span className="err">{importResult.leftover_dir}</span>}
              />
            )}
          </div>
        )}
      </Modal>

      <Drawer
        open={preview !== null}
        onClose={() => setPreview(null)}
        width={600}
        className="pv-drawer"
        title={
          preview && (
            <span className="pv-title">
              {displayName(preview.contact)}
              {preview.contact.remark && preview.contact.remark !== preview.contact.nickname && (
                <span className="pv-sub">{preview.contact.nickname}</span>
              )}
            </span>
          )
        }
        extra={
          preview && (
            <Tag className={`tag imp ${stateOf(preview.contact)}`}>
              {importStateLabel(stateOf(preview.contact), imported.get(preview.contact.contact_id)?.imported_at)}
            </Tag>
          )
        }
        footer={
          preview && (
            <div className="pv-foot">
              <Button onClick={() => toggleSelected(preview.contact.contact_id)}>
                {previewPicked ? "取消勾选" : "勾选这个客户"}
              </Button>
              <span className="pv-note">预览只读最近 20 条，读完明文就删。导入之后能看到全部。</span>
            </div>
          )
        }
      >
        {preview && (
          <div className="pv-body">
            <div className="pv-meta">
              <span>{preview.contact.type === "group" ? "群聊" : "单聊"}</span>
              <span>一共 {fmtInt(preview.contact.msg_count)} 条</span>
              <span>语音 {fmtInt(preview.contact.voice_count)} 条</span>
              <span>{dateRange(preview.contact.first_msg_at, preview.contact.last_msg_at)}</span>
            </div>
            {preview.status === "loading" && (
              <div className="pv-loading">
                <Spin size="small" />
                <span>正在读取最近的聊天记录，第一次要等几秒…</span>
              </div>
            )}
            {preview.status === "error" && (
              <Alert type="error" showIcon message="聊天记录读不出来" description={<div className="err">{preview.message}</div>} />
            )}
            {preview.status === "ready" && preview.data.lines.length === 0 && (
              <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="这个联系人还没有聊天记录" />
            )}
            {preview.status === "ready" && preview.data.lines.length > 0 && (
              <>
                <div className="pv-count">
                  最近 {fmtInt(preview.data.lines.length)} 条，旧的在上
                </div>
                <ChatTimeline lines={preview.data.lines} group={preview.data.is_group} />
              </>
            )}
            {preview.status === "ready" && preview.data.leftover_dir && (
              <Alert
                type="error" showIcon
                message="导出目录没能删掉，里面是明文的聊天记录"
                description={<span className="err">{preview.data.leftover_dir}</span>}
              />
            )}
          </div>
        )}
      </Drawer>
    </>
  );
}

function Stat({ label, value, note }: { label: string; value: number; note: string }) {
  return (
    <div className="stat">
      <span className="stat-label">{label}</span>
      <span className="mono stat-num">{fmtInt(value)}</span>
      <span className="stat-note">{note}</span>
    </div>
  );
}

function ScanProgress({ p }: { p: EngineProgress }) {
  const idx = STEPS.indexOf(p.stage);
  return (
    <section className="card scan rise" style={stagger(1)} aria-live="polite">
      <div className="scan-steps">
        {STEPS.map((s, i) => {
          const state = idx === -1 ? "done" : idx > i ? "done" : idx === i ? "active" : "todo";
          return (
            <div key={s} className={`scan-step ${state}`}>
              <span className="mono scan-idx">{i + 1}</span>
              {STAGE_LABELS[s]}
            </div>
          );
        })}
      </div>
      <div className="scan-num">
        <span className="mono">{Math.round(p.percent)}</span>
        <small>%</small>
      </div>
      <div className="scan-bar">
        <i style={{ width: `${p.percent}%` }} />
      </div>
      <div className="scan-meta">
        {p.eta_sec !== null ? `预计还要 ${p.eta_sec} 秒` : "正在扫描，第一次要读密钥会慢一些"}
        {p.current ? ` · ${p.current}` : ""}
      </div>
    </section>
  );
}

/** 导入的两步：引擎导出 → 写进加密库 */
function ImportProgressCard({ p }: { p: ImportProgress }) {
  const exporting = p.phase === "exporting";
  return (
    <section className="card scan rise" style={stagger(1)} aria-live="polite">
      <div className="scan-steps two">
        <div className={`scan-step ${exporting ? "active" : "done"}`}>
          <span className="mono scan-idx">1</span>
          从微信导出
        </div>
        <div className={`scan-step ${exporting ? "todo" : "active"}`}>
          <span className="mono scan-idx">2</span>
          写进加密库
        </div>
      </div>
      <div className="scan-num">
        <span className="mono">{Math.round(p.percent)}</span>
        <small>%</small>
      </div>
      <div className="scan-bar">
        <i style={{ width: `${p.percent}%` }} />
      </div>
      <div className="scan-meta">
        {exporting ? "引擎正在导出聊天记录，人多的第一次会慢一些" : "正在把聊天记录写进加密库，写完一个删一个明文文件"}
        {p.total > 0 ? ` · 已处理 ${fmtInt(p.done)} / ${fmtInt(p.total)} 人` : ""}
      </div>
    </section>
  );
}
