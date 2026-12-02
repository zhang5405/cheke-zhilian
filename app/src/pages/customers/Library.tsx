import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, Empty, Input, InputNumber, Modal, Segmented, Table, Tag, Tooltip } from "antd";
import type { ColumnsType } from "antd/es/table";
import dayjs from "dayjs";
import ColdMeter from "../../components/ColdMeter";
import { stagger } from "../../components/PageShell";
import {
  cancelExtract, cancelTranscribe, extractEstimate, getRouting, inDesktop, libraryCustomers, listProviders, onAsrProgress,
  onExtractProgress, pendingVoice, startExtract, startTranscribe, toEngineError,
} from "../../lib/api";
import { demoLibrary } from "../../lib/demo";
import { estimateTokens, fmtInt, fmtTokens } from "../../lib/format";
import { budgetText, estimateText, INTENTS, profileState } from "../../lib/labels";
import type {
  AsrProgress, AsrSummary, EngineError, ExtractEstimate, ExtractProgress, ExtractSummary, LibraryRow, Provider,
} from "../../lib/types";

/** 分析进行中的样子。`retry` 是模型限流时的提示 */
type Job = ExtractProgress & { retry?: string };
import type { Go } from "../../Shell";
import DetailDrawer from "./DetailDrawer";

type IntentFilter = "all" | "A" | "B" | "C" | "D" | "none";

/** 转写进行中的样子 */
type AsrJob = AsrProgress & { retry?: string };

/** 分析用的模型配好了没有，配的是哪一个 */
type ModelInfo = { provider: string; model: string } | null | "unknown";

/** 限流重试时留的一句话。后端的话里已经说了等多久（多等几分钟那种），就不再重复一遍 */
function retryText(message: string, waitSec: number): string {
  if (message.includes("多等")) return `${message} 不用管，到点自己接着来。`;
  return `${message} ${waitSec} 秒后自动重试，不用管。`;
}

export default function Library({
  active, onGo, focus,
}: {
  active: boolean;
  onGo: Go;
  /** 别的页让打开这个人的详情（匹配中心点了名字回来）。n 每次加一，同一个人再点一次也能打开 */
  focus: { id: number; n: number } | null;
}) {
  const desktop = inDesktop();
  // 浏览器里 `#demo/customers/library` 看客户库的样子，`#demo/customers/detail` 顺带打开一个详情
  const demo = !desktop && location.hash.startsWith("#demo");
  const scenario = demo ? (location.hash.split("/")[2] ?? "") : "";

  const [rows, setRows] = useState<LibraryRow[]>(() => (demo ? demoLibrary() : []));
  const [loaded, setLoaded] = useState(demo);
  const [blocked, setBlocked] = useState<string | null>(null);
  const [model, setModel] = useState<ModelInfo>(() => (demo ? { provider: "智谱", model: "GLM-4.7-Flash" } : "unknown"));
  // 每个客户大概分析多久（按以前的记录）
  const [estimate, setEstimate] = useState<ExtractEstimate | null>(() =>
    demo ? { perCustomerMs: 45_000, basedOn: 27, exact: true } : null,
  );
  const [selected, setSelected] = useState<number[]>([]);
  const [intent, setIntent] = useState<IntentFilter>("all");
  const [maxBudget, setMaxBudget] = useState<number | null>(null);
  const [minInactive, setMinInactive] = useState<number | null>(null);
  const [keyword, setKeyword] = useState("");
  // 预览详情时打开的是张师傅那一条
  const [detailId, setDetailId] = useState<number | null>(() =>
    scenario === "detail" ? (rows.find((r) => r.name === "张师傅-凯美瑞")?.id ?? rows[0]?.id ?? null) : null,
  );
  // 分析进行中：进度、结果、出错
  const [job, setJob] = useState<Job | null>(null);
  const [jobResult, setJobResult] = useState<ExtractSummary | null>(null);
  const [jobError, setJobError] = useState<EngineError | null>(null);
  // 语音转写：进度、结果、出错。导入完后台会自动转，所以进度也可能是别处开的头
  const [asrJob, setAsrJob] = useState<AsrJob | null>(null);
  const [asrResult, setAsrResult] = useState<AsrSummary | null>(null);
  const [asrError, setAsrError] = useState<EngineError | null>(null);
  const alive = useRef(true);
  useEffect(() => {
    if (focus) setDetailId(focus.id);
    // 只看 n：同一个人连着两次也要打开
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus?.n]);

  // 模型慢的时候让人知道还在干活：当前这个人已经等了几秒
  const [clock, setClock] = useState(() => Date.now());
  const currentSince = useRef(Date.now());
  const currentId = job?.id ?? null;
  useEffect(() => {
    currentSince.current = Date.now();
  }, [currentId, job?.phase]);
  useEffect(() => {
    if (!job) return;
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [job]);

  function refresh() {
    libraryCustomers()
      .then((list) => {
        if (!alive.current) return;
        setRows(list);
        setBlocked(null);
        setLoaded(true);
      })
      .catch((e) => alive.current && setBlocked(toEngineError(e).message));
    // 估时按分析过的记录算，分析完一批就变了，跟着一起重读
    extractEstimate()
      .then((e) => alive.current && setEstimate(e))
      .catch(() => {});
  }

  /** 看一眼分析用的模型配好了没有，好告诉用户点下去会发生什么 */
  function refreshModel() {
    Promise.all([getRouting(), listProviders()])
      .then(([routing, providers]) => {
        if (!alive.current) return;
        const extract = routing.find((r) => r.task === "extract");
        const provider: Provider | undefined = providers.find((p) => p.id === extract?.providerId);
        setModel(extract && provider && extract.modelName ? { provider: provider.name, model: extract.modelName } : null);
      })
      .catch(() => alive.current && setModel("unknown"));
  }

  useEffect(() => {
    alive.current = true;
    let stop: (() => void) | undefined;
    // 只有分析进行中时才记进度。限流重试时留一句话，让人知道不是卡死了
    onExtractProgress((p) =>
      alive.current &&
      setJob((prev) => {
        if (!prev) return prev;
        if (p.phase === "retry") return { ...prev, retry: retryText(p.message ?? "", p.waitSec ?? 0) };
        const { retry: _cleared, ...rest } = { ...prev, ...p };
        return rest;
      }))
      .then((fn) => (alive.current ? (stop = fn) : fn()))
      .catch(() => {});
    let stopAsr: (() => void) | undefined;
    onAsrProgress((p) =>
      alive.current &&
      setAsrJob((prev) => {
        if (p.phase === "finished") {
          // 只有自己等的那个调用会清掉进度卡片；别处开的头，收到了「结束」就自己收
          return prev ? { ...prev, phase: "finished", done: p.done } : prev;
        }
        const { message: _m, waitSec: _w, ...rest } = { ...prev, ...p };
        const retry = p.phase === "retry" ? retryText(p.message ?? "", p.waitSec ?? 0) : prev?.retry;
        return { ...rest, retry: p.phase === "working" ? undefined : retry } as AsrJob;
      }),
    )
      .then((fn) => (alive.current ? (stopAsr = fn) : fn()))
      .catch(() => {});
    return () => {
      alive.current = false;
      stop?.();
      stopAsr?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop]);

  // 这一块是一直挂着的，切走再切回来不会重新挂载。所以每次切到它都重新读一遍客户和模型配置，
  // 不然刚导入完客户数还是旧的
  useEffect(() => {
    if (!active || !desktop) return;
    refresh();
    refreshModel();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, desktop]);

  async function runJob(ids: number[]) {
    setJobError(null);
    setJobResult(null);
    setDetailId(null);
    setJob({ phase: "working", done: 0, total: ids.length });
    try {
      if (demo) {
        // 浏览器里装装样子：一个人一秒
        for (let done = 0; done < ids.length; done += 1) {
          const target = rows.find((r) => r.id === ids[done]);
          await new Promise((resolve) => setTimeout(resolve, 900));
          if (!alive.current) return;
          setJob({ phase: "working", done, total: ids.length, id: target?.id, name: target?.name });
          setRows((prev) =>
            prev.map((r) => (r.id === target?.id ? { ...r, profileExtractedAt: new Date().toISOString(), intentLevel: "B", tagCount: 6 } : r)),
          );
        }
        setJobResult({
          done: ids.length, failed: [], promptTokens: ids.length * 9200, completionTokens: ids.length * 540,
          reasoningTokens: 0, seconds: ids.length, modelMs: ids.length * 4600, cancelled: false,
          stoppedEarly: null, model: "GLM-4.7-Flash", provider: "智谱",
        });
      } else {
        setJobResult(await startExtract(ids));
      }
    } catch (e) {
      if (alive.current) setJobError(toEngineError(e));
    } finally {
      if (alive.current) {
        setJob(null);
        setSelected([]);
        refresh();
      }
    }
  }

  /** 先说清楚要发给谁、大概多少，用户点头了才开始 */
  function confirmAnalyze(ids: number[]) {
    if (ids.length === 0 || job) return;
    const messages = rows.filter((r) => ids.includes(r.id)).reduce((s, r) => s + r.msgCount, 0);
    const tokens = estimateTokens(messages);
    const voices = rows.filter((r) => ids.includes(r.id)).reduce((sum, r) => sum + r.voicePending, 0);
    const estimateNote = estimateText(ids.length, estimate);
    const minutes = estimate ? (estimate.perCustomerMs / 1000 / 60) * ids.length : 0;
    Modal.confirm({
      title: `分析 ${fmtInt(ids.length)} 个客户的标签？`,
      content: (
        <div className="confirm-body">
          <p>
            会把这 {fmtInt(ids.length)} 个客户的聊天记录（约 {fmtInt(messages)} 条）发给模型分析，粗估 {fmtTokens(tokens)} token。
          </p>
          {estimateNote && (
            <p>
              {estimateNote}
              {minutes >= 60 && " 数量不少：可以放着让它跑，也可以先勾一部分。"}
            </p>
          )}
          <p>最近聊过的客户先分析。中途模型限流会自己多等一阵再试；分析完一个存一个，停了也不丢。</p>
          <p>
            {model && model !== "unknown"
              ? `用的是「${model.provider} · ${model.model}」。`
              : "分析用的模型还没有配好，点了会提示去设置。"}
            中途可以停，分析完的会保留。
            {voices > 0 && ` 这 ${fmtInt(ids.length)} 个客户还有 ${fmtInt(voices)} 条语音没转写，模型看不到语音里说的话；先转写再分析会更准。`}
          </p>
        </div>
      ),
      okText: "开始分析",
      cancelText: "再想想",
      onOk: () => {
        void runJob(ids);
      },
    });
  }

  const unanalyzed = rows.filter((r) => !r.profileExtractedAt).map((r) => r.id);
  const voicePending = rows.reduce((sum, r) => sum + r.voicePending, 0);

  /** 转写语音。给了客户就只转他们的；不给就转全部等着转的 */
  async function runTranscribe(customerIds?: number[]) {
    setAsrError(null);
    setAsrResult(null);
    setDetailId(null);
    try {
      const list = await pendingVoice();
      const picked = customerIds ? list.filter((p) => customerIds.includes(p.customerId)) : list;
      if (picked.length === 0) {
        setAsrError({ code: "NOTHING_PENDING", message: "没有等着转写的语音。刚导进来的语音会在后台自动转。" });
        return;
      }
      setAsrJob({ phase: "working", done: 0, total: picked.length, name: picked[0].customerName });
      setAsrResult(await startTranscribe(picked.map((p) => p.messageId)));
    } catch (e) {
      if (alive.current) setAsrError(toEngineError(e));
    } finally {
      if (alive.current) {
        setAsrJob(null);
        refresh();
      }
    }
  }

  const filtered = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    return rows.filter((r) => {
      if (intent === "none" ? r.intentLevel !== null : intent !== "all" && r.intentLevel !== intent) return false;
      // 「预算不超过 X 万」：有上限的看上限，只有下限的看下限，没说过预算的不算
      if (maxBudget !== null) {
        const ceiling = r.budgetMax ?? r.budgetMin;
        if (ceiling === null || ceiling > maxBudget) return false;
      }
      if (minInactive !== null && (r.inactiveDays ?? -1) < minInactive) return false;
      if (kw) {
        const haystack = [r.name, r.nickname, r.profileSummary ?? "", r.brandPref ?? ""].join("\n").toLowerCase();
        if (!haystack.includes(kw)) return false;
      }
      return true;
    });
  }, [rows, intent, maxBudget, minInactive, keyword]);

  const pickedMsgs = rows.filter((r) => selected.includes(r.id)).reduce((s, r) => s + r.msgCount, 0);
  const waited = Math.max(0, Math.round((clock - currentSince.current) / 1000));
  const filtering = intent !== "all" || maxBudget !== null || minInactive !== null || keyword !== "";
  const needSettings = jobError?.code === "MODEL_NOT_CONFIGURED";

  const columns: ColumnsType<LibraryRow> = [
    {
      title: "客户", key: "name", width: 150,
      render: (_, r) => (
        <div className="who">
          <button
            type="button"
            className="row-open"
            title="看画像、标签和聊天记录"
            onClick={(e) => {
              e.stopPropagation();
              setDetailId(r.id);
            }}
          >
            {r.name}
          </button>
          {r.nickname && r.nickname !== r.name && <div className="who-sub">{r.nickname}</div>}
          {r.voicePending > 0 && <div className="who-sub voice-pending">{r.voicePending} 条语音没转写</div>}
        </div>
      ),
    },
    {
      title: "意向", key: "intent", width: 92,
      sorter: (a, b) => (a.intentLevel ?? "E").localeCompare(b.intentLevel ?? "E"),
      render: (_, r) =>
        r.intentLevel && INTENTS[r.intentLevel] ? (
          <Tooltip title={INTENTS[r.intentLevel].hint}>
            <Tag className={`tag intent ${r.intentLevel}`}>
              {r.intentLevel} {INTENTS[r.intentLevel].label}
            </Tag>
          </Tooltip>
        ) : (
          <span className="muted">—</span>
        ),
    },
    {
      title: "预算", key: "budget", width: 96,
      sorter: (a, b) => (a.budgetMax ?? -1) - (b.budgetMax ?? -1),
      render: (_, r) => <span className="mono range">{budgetText(r.budgetMin, r.budgetMax)}</span>,
    },
    {
      title: "断联", key: "inactive", width: 116,
      sorter: (a, b) => (a.inactiveDays ?? -1) - (b.inactiveDays ?? -1),
      defaultSortOrder: "descend",
      render: (_, r) => <ColdMeter days={r.inactiveDays} />,
    },
    { title: "消息", dataIndex: "msgCount", key: "msgs", width: 76, align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    {
      title: "画像", key: "profile",
      render: (_, r) =>
        r.profileSummary ? (
          <Tooltip title={r.profileSummary} placement="topLeft">
            <div className="profile-clip">{r.profileSummary}</div>
          </Tooltip>
        ) : (
          <span className="muted">还没分析</span>
        ),
    },
    {
      title: "分析", key: "state", width: 100,
      sorter: (a, b) => stateRank(a) - stateRank(b),
      render: (_, r) => {
        const state = profileState(r);
        return (
          <Tag className={`tag imp ${state.kind === "done" ? "done" : state.kind === "stale" ? "stale" : "none"}`}>
            {state.kind === "done" ? `已分析 ${dayjs(r.profileExtractedAt).format("MM-DD")}` : state.label}
          </Tag>
        );
      },
    },
  ];

  const stateRank = (r: LibraryRow) => ({ stale: 0, none: 1, done: 2 })[profileState(r).kind];

  return (
    <>
      {!desktop && (
        <Alert className="rise" style={stagger(1)} type="info" showIcon message="这是在浏览器里打开的界面预览，客户库里是虚构数据。" />
      )}

      {desktop && blocked && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message="客户库读不出来"
          description={<div className="err">{blocked}</div>}
        />
      )}

      {jobError && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message={jobError.message.includes("停止") ? "分析没有全部完成" : "分析没有开始"}
          description={<div className="err">{jobError.message}</div>}
          action={
            needSettings ? (
              <Button size="small" type="primary" onClick={() => onGo("settings")}>
                去设置
              </Button>
            ) : (
              <Button size="small" onClick={() => setJobError(null)}>
                关闭
              </Button>
            )
          }
        />
      )}

      {asrError && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message="语音没有转成"
          description={<div className="err">{asrError.message}</div>}
          action={
            asrError.code === "ASR_NOT_CONFIGURED" ? (
              <Button size="small" type="primary" onClick={() => onGo("settings")}>
                去设置
              </Button>
            ) : (
              <Button size="small" onClick={() => setAsrError(null)}>
                关闭
              </Button>
            )
          }
        />
      )}

      {asrJob && asrJob.phase !== "finished" && (
        <section className="card scan rise" style={stagger(1)} aria-live="polite">
          <div className="extract-head">
            <div>
              <div className="extract-title">正在转写语音</div>
              <div className="scan-meta">
                {asrJob.name ? `正在听「${asrJob.name}」的语音` : "正在准备…"}
                {` · 已完成 ${fmtInt(asrJob.done)} / ${fmtInt(asrJob.total)} 条`}
              </div>
              {asrJob.retry && <div className="scan-meta">{asrJob.retry}</div>}
            </div>
            <Button onClick={() => cancelTranscribe()} disabled={!desktop}>
              做完这条就停
            </Button>
          </div>
          <div className="scan-bar extract-bar">
            <i style={{ width: `${asrJob.total ? (100 * asrJob.done) / asrJob.total : 0}%` }} />
          </div>
          <div className="scan-meta">每条语音会发给转写模型，一般一两秒。转好的字会显示在聊天记录的语音下面。</div>
        </section>
      )}

      {job && (
        <section className="card scan rise" style={stagger(1)} aria-live="polite">
          <div className="extract-head">
            <div>
              <div className="extract-title">正在分析标签</div>
              <div className="scan-meta">
                {job.name ? `正在看「${job.name}」的聊天记录` : "正在准备…"}
                {` · 已完成 ${fmtInt(job.done)} / ${fmtInt(job.total)} 人`}
              </div>
              {job.phase !== "finished" && (
                <div className="scan-meta">
                  {job.retry ?? (waited < 20
                    ? `已经等了 ${waited} 秒`
                    : `已经等了 ${waited} 秒。模型那边现在比较忙，还在等它；不想等可以点右边停掉。`)}
                </div>
              )}
            </div>
            <Button onClick={() => cancelExtract()} disabled={!desktop}>
              做完这个就停
            </Button>
          </div>
          <div className="scan-bar extract-bar">
            <i style={{ width: `${job.total ? (100 * job.done) / job.total : 0}%` }} />
          </div>
          <div className="scan-meta">每个人的聊天记录会发给模型，一般一个人几秒到十几秒。</div>
        </section>
      )}

      {loaded && (
        <>
          <section className="stats rise" style={stagger(2)}>
            <Stat
              label="客户库里的客户"
              value={rows.length}
              note={!rows.length ? "还没有客户" : unanalyzed.length ? `${fmtInt(unanalyzed.length)} 个还没分析` : "都分析过了"}
            />
            <Stat label="意向 A · 近期要买" value={rows.filter((r) => r.intentLevel === "A").length} note="最该先跟的" />
            <Stat label="需求清楚" value={rows.filter((r) => r.intentLevel === "B").length} note="意向 B" />
            <Stat
              label={voicePending ? "语音没转写" : "画像可能过时"}
              value={voicePending ? voicePending : rows.filter((r) => r.stale).length}
              note={voicePending ? "语音里说的话，标签还看不到" : "分析之后有了新消息"}
            />
            <div className="stat scan-meta">
              <span className="stat-label">分析用的模型</span>
              <span className="model-line">
                {model && model !== "unknown" ? (
                  <>
                    <span className="mono">{model.provider}</span>
                    <span className="stat-note">{model.model}</span>
                  </>
                ) : model === null ? (
                  <>
                    <span>还没配置</span>
                    <Button size="small" type="link" onClick={() => onGo("settings")}>
                      去设置
                    </Button>
                  </>
                ) : (
                  <span className="stat-note">正在读…</span>
                )}
              </span>
            </div>
          </section>

          <section className="card rise" style={stagger(3)}>
            <div className="toolbar">
              <Segmented
                value={intent}
                onChange={(v) => setIntent(v as IntentFilter)}
                options={[
                  { value: "all", label: <>全部 <span className="mono cnt">{fmtInt(rows.length)}</span></> },
                  ...(["A", "B", "C", "D"] as const).map((level) => ({
                    value: level,
                    label: (
                      <>
                        {level} <span className="mono cnt">{fmtInt(rows.filter((r) => r.intentLevel === level).length)}</span>
                      </>
                    ),
                  })),
                  { value: "none", label: <>未分析 <span className="mono cnt">{fmtInt(unanalyzed.length)}</span></> },
                ]}
              />
              <Button type="primary" disabled={!selected.length || !!job} onClick={() => confirmAnalyze(selected)}>
                分析选中的{selected.length ? ` ${fmtInt(selected.length)} 人` : ""}
              </Button>
              <Button disabled={!unanalyzed.length || !!job} onClick={() => confirmAnalyze(unanalyzed)}>
                分析全部未分析
              </Button>
              {voicePending > 0 && (
                <Button
                  disabled={!!asrJob} aria-label={selected.length ? "转写选中的语音" : "转写语音"}
                  onClick={() => (selected.length ? runTranscribe(selected) : runTranscribe())}
                >
                  转写语音{selected.length ? `选中的 ${fmtInt(selected.filter((id) => rows.find((r) => r.id === id)?.voicePending).length)} 人` : `（${fmtInt(voicePending)} 条）`}
                </Button>
              )}
            </div>
            <div className="filters">
              <Input
                allowClear placeholder="搜姓名、画像或关注的车型" value={keyword}
                onChange={(e) => setKeyword(e.target.value)} style={{ width: 250 }}
              />
              <label className="filter">
                预算不超过
                <InputNumber min={0} precision={0} value={maxBudget} onChange={(v) => setMaxBudget(v)} placeholder="万" />
              </label>
              <label className="filter">
                断联至少
                <InputNumber min={0} precision={0} value={minInactive} onChange={(v) => setMinInactive(v)} placeholder="天" />
              </label>
              {filtering && (
                <Button
                  type="link" size="small"
                  onClick={() => {
                    setKeyword(""); setMaxBudget(null); setMinInactive(null); setIntent("all");
                  }}
                >
                  清除筛选
                </Button>
              )}
              <span className="toolbar-note">
                {selected.length > 0 ? `已选 ${fmtInt(selected.length)} 人，约 ${fmtInt(pickedMsgs)} 条消息` : "点一行看画像、标签和聊天记录"}
              </span>
            </div>
            <Table<LibraryRow>
              className="ledger"
              rowKey="id"
              size="small"
              tableLayout="fixed"
              scroll={{ x: 820 }}
              columns={columns}
              dataSource={filtered}
              onRow={(record) => ({
                className: "clickable",
                onClick: (e) => {
                  if ((e.target as HTMLElement).closest(".ant-table-row-selection-column")) return;
                  setDetailId(record.id);
                },
              })}
              rowSelection={{
                selectedRowKeys: selected,
                preserveSelectedRowKeys: true,
                onChange: (keys) => setSelected(keys.map(Number)),
              }}
              pagination={{ pageSize: 50, showSizeChanger: false, showTotal: (t) => `共 ${fmtInt(t)} 人` }}
              locale={{
                emptyText: (
                  <Empty
                    image={Empty.PRESENTED_IMAGE_SIMPLE}
                    description={rows.length ? "没有符合条件的人" : "客户库还是空的。先到「微信导入」里挑人导入。"}
                  />
                ),
              }}
            />
          </section>
        </>
      )}

      <Modal
        open={jobResult !== null}
        title="分析完成"
        width={640}
        footer={
          <>
            {(jobResult?.stoppedEarly || jobResult?.cancelled) && unanalyzed.length > 0 && (
              <Button type="primary" disabled={!!job} onClick={() => { setJobResult(null); confirmAnalyze(unanalyzed); }}>
                继续分析剩下的{unanalyzed.length ? ` ${fmtInt(unanalyzed.length)} 人` : ""}
              </Button>
            )}
            <Button type={jobResult?.stoppedEarly || jobResult?.cancelled ? "default" : "primary"} onClick={() => setJobResult(null)}>
              知道了
            </Button>
          </>
        }
      >
        {jobResult && (
          <div className="import-result">
            <dl className="result-facts">
              <div>
                <dt>分析了的客户</dt>
                <dd className="mono">{fmtInt(jobResult.done)}</dd>
              </div>
              <div>
                <dt>没分析成</dt>
                <dd className="mono">{fmtInt(jobResult.failed.length)}</dd>
              </div>
              <div>
                <dt>输入 token</dt>
                <dd className="mono">{fmtTokens(jobResult.promptTokens)}</dd>
              </div>
              <div>
                <dt>用时</dt>
                <dd className="mono">{jobResult.seconds} 秒</dd>
              </div>
            </dl>
            {jobResult.cancelled && <p className="result-note">你点了停，后面的人没有分析。已经分析完的都存好了。</p>}
            {jobResult.stoppedEarly && (
              <Alert
                type="error" showIcon className="result-alert"
                message="后面的人没有再分析"
                description={<div className="err">{jobResult.stoppedEarly}</div>}
              />
            )}
            {jobResult.failed.length > 0 && (
              <Alert
                type="warning" showIcon className="result-alert"
                message="这些客户没分析成"
                description={
                  <ul className="fail-list">
                    {jobResult.failed.map((f) => (
                      <li key={f.id}>
                        <b>{f.name || `客户 ${f.id}`}</b>：{f.message}
                      </li>
                    ))}
                  </ul>
                }
              />
            )}
            <p className="result-note">
              用的是 {jobResult.provider} · {jobResult.model}，输出 {fmtTokens(jobResult.completionTokens)} token。
              点一行客户能看到画像和标签。
            </p>
          </div>
        )}
      </Modal>

      <Modal
        open={asrResult !== null}
        title="转写完成"
        width={620}
        footer={
          <Button type="primary" onClick={() => { setAsrResult(null); if (desktop) refresh(); }}>
            知道了
          </Button>
        }
      >
        {asrResult && (
          <div className="import-result">
            <dl className="result-facts">
              <div>
                <dt>转好的语音</dt>
                <dd className="mono">{fmtInt(asrResult.done)}</dd>
              </div>
              <div>
                <dt>没转成</dt>
                <dd className="mono">{fmtInt(asrResult.failed.length)}</dd>
              </div>
              <div>
                <dt>用时</dt>
                <dd className="mono">{asrResult.seconds} 秒</dd>
              </div>
            </dl>
            {asrResult.cancelled && <p className="result-note">你点了停，后面的语音没有转。已经转好的都存下了。</p>}
            {asrResult.stoppedEarly && (
              <Alert type="error" showIcon className="result-alert" message="后面的语音没有再转" description={asrResult.stoppedEarly} />
            )}
            {asrResult.failed.length > 0 && (
              <Alert
                type="warning" showIcon className="result-alert"
                message="这些语音没转成"
                description={
                  <ul className="fail-list">
                    {asrResult.failed.map((f) => (
                      <li key={f.messageId}>
                        <b>{f.customerName}</b>：{f.message}
                      </li>
                    ))}
                  </ul>
                }
              />
            )}
            {asrResult.analyzedCustomers.length > 0 && (
              <Alert
                type="info" showIcon className="result-alert"
                message={`有 ${fmtInt(asrResult.analyzedCustomers.length)} 个客户之前分析过标签`}
                description="那时候语音里说的话模型没看到。重新分析一次，标签会更准。"
                action={
                  <Button
                    size="small" type="primary" disabled={!!job}
                    onClick={() => { setAsrResult(null); confirmAnalyze(asrResult.analyzedCustomers); }}
                  >
                    重新分析
                  </Button>
                }
              />
            )}
            <p className="result-note">用的是 {asrResult.provider} · {asrResult.model}。点一行客户，语音下面能看到转出来的字。</p>
          </div>
        )}
      </Modal>

      <DetailDrawer
        id={detailId}
        analyzing={!!job}
        onClose={() => {
          setDetailId(null);
          // 详情里可能点了「分析这个客户」，关掉时把列表刷新一下
          if (!job && desktop) refresh();
        }}
        onAnalyze={(id) => confirmAnalyze([id])}
        onMatch={(id) => onGo("match", { customer: String(id) })}
        onScript={(id) => onGo("scripts", { customer: String(id) })}
      />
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
