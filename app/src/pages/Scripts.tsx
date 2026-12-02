import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, Empty, Input, Radio, Select, Tag, Tooltip, message } from "antd";
import ColdMeter from "../components/ColdMeter";
import PageShell, { stagger } from "../components/PageShell";
import type { Go, Route } from "../Shell";
import {
  copyText, deleteScript, generateScripts, inDesktop, listScripts, listVehicles, libraryCustomers, onScriptProgress,
  scriptOptions, toEngineError, updateScript,
} from "../lib/api";
import { demoLibrary, demoScriptOptions, demoScripts, demoVehicles } from "../lib/demo";
import { fmtInt, fmtTokens } from "../lib/format";
import { budgetText, INTENTS } from "../lib/labels";
import type {
  EngineError, Generation, LibraryRow, Script, ScriptOptions, ScriptProgress, ScriptRequest, Vehicle,
} from "../lib/types";
import { DraftCard, HistoryGroup, VersionCard, type VersionActions } from "./scripts/ScriptBits";

/** 一版现在写到哪了 */
interface Draft {
  angle: string;
  text: string;
  started: boolean;
  why: string | null;
  warnings: string[];
  saved: Script | null;
}

type HistoryFilter = "all" | "favorites" | "customer";

/** 浏览器里 `#demo/scripts/done` 直接看写完的样子（别用 result，客户页的预览也在看这个字） */
export default function Scripts({ route, go }: { route: Route; go: Go }) {
  const desktop = inDesktop();
  const demo = !desktop && location.hash.startsWith("#demo");
  const scenario = demo ? (location.hash.split("/")[2] ?? "") : "";
  const [notify, context] = message.useMessage();

  const [options, setOptions] = useState<ScriptOptions>(() => demoScriptOptions());
  const [customers, setCustomers] = useState<LibraryRow[]>(() => (demo ? demoLibrary() : []));
  const [vehicles, setVehicles] = useState<Vehicle[]>(() => (demo ? demoVehicles().filter((v) => v.status === "active") : []));
  const [customerId, setCustomerId] = useState<number | null>(() =>
    demo ? (demoLibrary().find((r) => r.name === "张师傅-凯美瑞")?.id ?? null) : null,
  );
  const [scene, setScene] = useState("wake");
  const [tone, setTone] = useState("buddy");
  const [vehicleId, setVehicleId] = useState<number | null>(() => (demo && scenario === "done" ? 2 : null));
  const [extra, setExtra] = useState("");
  const [note, setNote] = useState("");

  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [job, setJob] = useState<{ startedAt: number; retry: string | null } | null>(null);
  const [result, setResult] = useState<Generation | null>(null);
  const [error, setError] = useState<EngineError | null>(null);
  const [clock, setClock] = useState(0);
  // 别的页带着客户、车过来，并且让直接写（匹配中心的「生成话术」）。列表读到了再开
  const [pending, setPending] = useState<{ customer: number; vehicle: number | null; scene: string; auto: boolean } | null>(null);

  const [history, setHistory] = useState<Script[]>(() => (demo ? demoScripts() : []));
  const [historyFilter, setHistoryFilter] = useState<HistoryFilter>("all");
  const [editingId, setEditingId] = useState<number | null>(null);
  const [editText, setEditText] = useState("");
  const alive = useRef(true);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  // 读客户、车源、选项；切到这一页就重读
  const here = route.page === "scripts";
  useEffect(() => {
    if (!desktop) return;
    let alive = true;
    const load = () => {
      libraryCustomers().then((rows) => alive && setCustomers(rows)).catch(() => {});
      listVehicles("active").then((rows) => alive && setVehicles(rows)).catch(() => {});
      listScripts(null, false).then((rows) => alive && setHistory(rows)).catch(() => {});
    };
    scriptOptions().then((o) => alive && setOptions(o)).catch(() => {});
    if (here) load();
    return () => {
      alive = false;
    };
  }, [desktop, here]);

  // 从别的页过来的：带上客户、车、场景
  useEffect(() => {
    if (route.page !== "scripts" || !route.q.customer) return;
    setCustomerId(Number(route.q.customer));
    setScene(route.q.scene ?? "wake");
    setPending({
      customer: Number(route.q.customer),
      vehicle: route.q.vehicle ? Number(route.q.vehicle) : null,
      scene: route.q.scene ?? "wake",
      auto: route.q.auto === "1",
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [route.page, route.q.customer, route.q.vehicle, route.q.scene, route.q.auto]);

  useEffect(() => {
    if (!pending) return;
    if (!customers.length || (pending.vehicle !== null && !vehicles.length)) return;
    if (pending.vehicle !== null) setVehicleId(pending.vehicle);
    if (pending.auto) void run(pending.scene, pending.vehicle === null ? "no-car" : pending.vehicle, undefined);
    setPending(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pending, customers, vehicles]);

  const analyzed = customers.filter((c) => c.profileExtractedAt);
  // 没选过的话，默认选最该跟的客户
  useEffect(() => {
    if (demo || customerId !== null || !analyzed.length) return;
    const pick = analyzed.find((c) => c.intentLevel === "A") ?? analyzed.find((c) => c.intentLevel === "B") ?? analyzed[0];
    setCustomerId(pick.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [customerId, analyzed.length]);

  const current = options.scenes.find((s) => s.id === scene) ?? options.scenes[0];
  // 这个场景得有台车，没选就选头一台
  useEffect(() => {
    if (current.needsVehicle && vehicleId === null && vehicles.length) setVehicleId(vehicles[0].id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current.id, vehicleId, vehicles.length]);
  useEffect(() => {
    if (job) {
      const timer = window.setInterval(() => setClock(Date.now()), 1000);
      return () => window.clearInterval(timer);
    }
  }, [job]);

  const customer = customers.find((c) => c.id === customerId) ?? null;

  useEffect(() => {
    if (demo && scenario === "done") {
      const first = demoScripts().filter((s) => s.batch === "20261130-093000-1");
      setScene("arrival");
      setDrafts(first.map((s) => ({ angle: s.angle, text: s.content, started: true, why: null, warnings: [], saved: s })));
      setResult({
        batch: first[0].batch, scripts: first, model: "GLM-4.7-Flash", provider: "智谱", latencyMs: 6400,
        promptTokens: 920, completionTokens: 210,
      });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [demo, scenario]);

  // 模型边写边送过来的字
  useEffect(() => {
    if (!desktop) return;
    let stop: (() => void) | undefined;
    onScriptProgress((p) => {
      if (!alive.current) return;
      apply(p);
    })
      .then((fn) => (alive.current ? (stop = fn) : fn()))
      .catch(() => {});
    return () => stop?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop]);

  function apply(p: ScriptProgress) {
    const patch = (angle: string | undefined, change: Partial<Draft>) =>
      setDrafts((prev) => prev.map((d) => (d.angle === angle ? { ...d, ...change } : d)));
    switch (p.phase) {
      case "start":
        setDrafts((p.angles ?? []).map((a) => ({ angle: a, text: "", started: false, why: null, warnings: [], saved: null })));
        setJob({ startedAt: Date.now(), retry: null });
        setResult(null);
        setError(null);
        break;
      case "retry":
        setJob((prev) => (prev ? { ...prev, retry: `${p.message} ${p.waitSec} 秒后自动重试，不用管。` } : prev));
        break;
      case "angle":
        patch(p.angle, { started: true, why: null });
        setJob((prev) => (prev ? { ...prev, retry: null } : prev));
        break;
      case "delta":
        setDrafts((prev) => prev.map((d) => (d.angle === p.angle ? { ...d, text: d.text + (p.delta ?? "") } : d)));
        break;
      case "rewrite":
        patch(p.angle, { why: p.why ?? "上一版有毛病" });
        break;
      case "replace":
        patch(p.angle, { text: p.text ?? "", warnings: p.warnings ?? [] });
        break;
      case "checked":
        patch(p.angle, { warnings: p.warnings ?? [] });
        break;
      case "finished":
        if (p.generation) finish(p.generation, p.truncated ?? false);
        break;
    }
  }

  /** 写完了：把存下来的几版放到页面上，历史记录重读一遍 */
  function finish(generation: Generation, truncated: boolean) {
    setDrafts((prev) =>
      generation.scripts.map((s) => {
        const old = prev.find((d) => d.angle === s.angle);
        return { angle: s.angle, text: s.content, started: true, why: old?.why ?? null, warnings: s.warnings, saved: s };
      }),
    );
    setResult(generation);
    setJob(null);
    if (truncated) notify.warning("模型写到输出上限被截断了。到「设置」里把话术生成的「最大输出 token」调大一些。");
    if (desktop) listScripts(null, false).then((rows) => alive.current && setHistory(rows)).catch(() => {});
  }

  /** 浏览器预览里装装样子：字一个一个冒出来 */
  async function simulate(angles: string[]) {
    const pool = demoScripts();
    setJob({ startedAt: Date.now(), retry: null });
    for (const angle of angles) {
      apply({ phase: "angle", angle });
      const text = pool.find((s) => s.angle === angle)?.content ?? "张师傅，上回您说的那台到了，有空来看看？";
      for (let i = 2; i <= text.length; i += 3) {
        await new Promise((resolve) => setTimeout(resolve, 45));
        if (!alive.current) return;
        apply({ phase: "delta", angle, delta: text.slice(Math.max(0, i - 3), i) });
      }
    }
    const scripts = angles.map((angle, i) => {
      const base = pool.find((s) => s.angle === angle) ?? pool[0];
      return { ...base, id: 100 + i, batch: "demo", angle };
    });
    finish({ batch: "demo", scripts, model: "GLM-4.7-Flash", provider: "智谱", latencyMs: 6400, promptTokens: 920, completionTokens: 210 }, false);
  }

  /** 组请求。不合适的话回一句能直接给人看的原因 */
  function buildRequest(angles: string[] | undefined): ScriptRequest | string {
    if (!customer) return "先选一个客户";
    if (!customer.profileExtractedAt) return "这个客户还没分析标签，写话术没有东西可引。先到客户库里分析一下。";
    if (current.needsVehicle && vehicleId === null) return `「${current.label}」要先选一台车。车源里还没有在售的车的话，先去录一台。`;
    if (current.extra?.required && !extra.trim()) return `「${current.label}」要先填「${current.extra.label}」`;
    return {
      customerId: customer.id, scene: current.id, tone, vehicleId: current.needsVehicle || vehicleId !== null ? vehicleId : null,
      extra: extra.trim() || null, note: note.trim() || null, angles: angles ?? null,
    };
  }

  async function run(withScene?: string, withVehicle?: number | "no-car", angles?: string[]) {
    const request = buildRequest(angles);
    if (typeof request === "string") {
      notify.error(request);
      return;
    }
    if (withScene) request.scene = withScene;
    if (withVehicle === "no-car") request.vehicleId = null;
    setError(null);
    setResult(null);
    setEditingId(null);
    const list = angles ?? options.angles.map((a) => a.id);
    setDrafts(list.map((a) => ({ angle: a, text: "", started: false, why: null, warnings: [], saved: null })));
    setJob({ startedAt: Date.now(), retry: null });
    try {
      if (demo) {
        await simulate(list);
      } else {
        finish(await generateScripts(request), false);
      }
    } catch (e) {
      if (alive.current) {
        setError(toEngineError(e));
        setDrafts([]);
      }
    } finally {
      if (alive.current) setJob(null);
    }
  }

  /** 页面上和历史记录里的每一条都跟着变 */
  function replaceScript(updated: Script) {
    setHistory((prev) => prev.map((s) => (s.id === updated.id ? updated : s)));
    setDrafts((prev) => prev.map((d) => (d.saved?.id === updated.id ? { ...d, text: updated.content, saved: updated } : d)));
    setResult((prev) => (prev ? { ...prev, scripts: prev.scripts.map((s) => (s.id === updated.id ? updated : s)) } : prev));
  }

  const actions: VersionActions = {
    onCopy: (script) => {
      copyText(script.content)
        .then(() => notify.success("复制了。切到微信，粘贴就能发。"))
        .catch(() => notify.error("没复制上。手动选中文字复制一下。"));
    },
    onFavorite: async (script) => {
      if (demo) return replaceScript({ ...script, favorite: !script.favorite });
      try {
        replaceScript(await updateScript(script.id, { favorite: !script.favorite }));
      } catch (e) {
        notify.error(toEngineError(e).message);
      }
    },
    onOutcome: async (script, outcome) => {
      if (demo) return replaceScript({ ...script, outcome });
      try {
        replaceScript(await updateScript(script.id, { outcome }));
      } catch (e) {
        notify.error(toEngineError(e).message);
      }
    },
    onEdit: async (script, text) => {
      if (text === null) {
        setEditingId(script.id);
        setEditText(script.content);
        return;
      }
      setEditingId(null);
      if (text.trim() === script.content) return;
      if (demo) return replaceScript({ ...script, content: text.trim() });
      try {
        replaceScript(await updateScript(script.id, { content: text }));
        notify.success("改好了");
      } catch (e) {
        notify.error(toEngineError(e).message);
      }
    },
    onDelete: async (script) => {
      if (demo) {
        setHistory((prev) => prev.filter((s) => s.id !== script.id));
        setDrafts((prev) => prev.filter((d) => d.saved?.id !== script.id));
        return;
      }
      try {
        await deleteScript(script.id);
        setHistory((prev) => prev.filter((s) => s.id !== script.id));
        setDrafts((prev) => prev.filter((d) => d.saved?.id !== script.id));
      } catch (e) {
        notify.error(toEngineError(e).message);
      }
    },
    onRegenerate: (script) => void run(undefined, undefined, [script.angle]),
    onPickCustomer: (id) => {
      setCustomerId(id);
      setHistoryFilter("customer");
    },
    editingId,
    editText,
    onEditChange: setEditText,
  };

  const waited = Math.max(0, Math.round((clock - (job?.startedAt ?? clock)) / 1000));
  const sceneHint = current.hint;
  const needSettings = error?.code === "MODEL_NOT_CONFIGURED";

  const groups = useMemo(() => {
    const list = history.filter((s) =>
      historyFilter === "favorites" ? s.favorite : historyFilter === "customer" ? s.customerId === customerId : true,
    );
    const byBatch = new Map<string, Script[]>();
    for (const s of list) byBatch.set(s.batch, [...(byBatch.get(s.batch) ?? []), s]);
    return [...byBatch.entries()].map(([batch, scripts]) => ({ batch, scripts }));
  }, [history, historyFilter, customerId]);

  const customerOptions = useMemo(() => {
    const sorted = [...customers].sort((a, b) => Number(!!b.profileExtractedAt) - Number(!!a.profileExtractedAt));
    return sorted.map((c) => ({
      value: c.id,
      disabled: !c.profileExtractedAt,
      label: `${c.name}${c.intentLevel && INTENTS[c.intentLevel] ? ` · ${c.intentLevel} ${INTENTS[c.intentLevel].label}` : ""}${c.profileExtractedAt ? "" : "（还没分析）"}`,
      search: [c.name, c.nickname, c.brandPref ?? ""].join(" "),
    }));
  }, [customers]);

  return (
    <PageShell
      title="话术"
      lede="选好场景和语气，一次写三版。每一条都引着客户自己的事，结尾不逼人。写出来能改、能收藏、能记下效果。"
    >
      {context}
      {!desktop && (
        <Alert className="rise" style={stagger(1)} type="info" showIcon message="这是在浏览器里打开的界面预览，客户和话术都是编的。" />
      )}
      {error && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon closable
          message={error.message.includes("还没分析") ? "这个客户还没法写" : "话术没有写成"}
          description={<div className="err">{error.message}</div>}
          onClose={() => setError(null)}
          action={
            needSettings ? (
              <Button size="small" type="primary" onClick={() => go("settings")}>
                去设置
              </Button>
            ) : undefined
          }
        />
      )}

      <section className="card rise script-workbench" style={stagger(2)}>
        <div className="script-form">
          <label className="field">
            <span>给谁写</span>
            <Select
              showSearch aria-label="给谁写" style={{ width: "100%" }} value={customerId ?? undefined}
              options={customerOptions} disabled={demo && analyzed.length <= 1}
              filterOption={(input, option) => (customerOptions.find((o) => o.value === option?.value)?.search ?? "").toLowerCase().includes(input.toLowerCase())}
              onChange={(v) => setCustomerId(v)}
              notFoundContent={customers.length ? "没有这样的人" : "客户库还是空的。先导入客户、分析标签，才能写话术。"}
            />
          </label>
          {customer && !customer.profileExtractedAt && (
            <Alert
              type="info" showIcon className="card-alert" message="这个客户还没分析标签，写话术没有东西可引。"
              action={<Button size="small" type="primary" onClick={() => go("customers", { customer: String(customer.id) })}>去客户库</Button>}
            />
          )}
          {customer?.profileExtractedAt && (
            <div className="subject-line script-subject">
              <b>{customer.name}</b>
              {customer.intentLevel && INTENTS[customer.intentLevel] && (
                <Tooltip title={INTENTS[customer.intentLevel].hint}>
                  <Tag className={`tag intent ${customer.intentLevel}`}>{customer.intentLevel} {INTENTS[customer.intentLevel].label}</Tag>
                </Tooltip>
              )}
              <span>预算 <span className="mono range">{budgetText(customer.budgetMin, customer.budgetMax)}</span></span>
              {customer.brandPref && <span>{customer.brandPref}</span>}
              <ColdMeter days={customer.inactiveDays} />
            </div>
          )}

          <div className="field">
            <span>场景</span>
            <Radio.Group
              optionType="button" buttonStyle="solid" className="pick-group" value={scene}
              options={options.scenes.map((s) => ({ value: s.id, label: s.label }))}
              onChange={(e) => {
                setScene(e.target.value);
                setExtra("");
              }}
            />
            <span className="form-note">{sceneHint}。</span>
          </div>

          <div className="field">
            <span>语气</span>
            <Radio.Group
              optionType="button" buttonStyle="solid" className="pick-group" value={tone}
              options={options.tones.map((t) => ({ value: t.id, label: t.label }))}
              onChange={(e) => setTone(e.target.value)}
            />
            <span className="form-note">{options.tones.find((t) => t.id === tone)?.hint}。</span>
          </div>

          {vehicles.length > 0 && (
            <label className="field">
              <span>{current.needsVehicle ? "推哪台车" : "顺带提哪台车（可以不选）"}</span>
              <Select
                showSearch aria-label="推哪台车" style={{ width: "100%" }} value={vehicleId ?? undefined}
                allowClear={!current.needsVehicle}
                options={vehicles.map((v) => ({ value: v.id, label: `${v.title}${v.price !== null ? ` · ${v.price} 万` : ""}`, search: v.title }))}
                filterOption={(input, option) => (vehicles.find((v) => v.id === option?.value)?.title ?? "").toLowerCase().includes(input.toLowerCase())}
                onChange={(v) => setVehicleId(v ?? null)}
              />
            </label>
          )}

          {current.extra && (
            <label className="field">
              <span>{current.extra.label}{current.extra.required ? "" : "（可以不填）"}</span>
              <Input
                aria-label={current.extra.label} value={extra} placeholder={current.extra.placeholder}
                onChange={(e) => setExtra(e.target.value)}
              />
            </label>
          )}

          <label className="field">
            <span>额外要求（可以不填）</span>
            <Input
              aria-label="额外要求" value={note} placeholder="比如：别提价格；提一句上次他孩子的事"
              onChange={(e) => setNote(e.target.value)}
            />
          </label>

          <Button type="primary" block disabled={!!job || !desktop && !demo} onClick={() => run()}>
            写话术
          </Button>
          <p className="form-note">
            {desktop
              ? "会把这位客户的标签、画像和最近几句聊天发给模型（用的是「设置」里「话术生成」配的模型；那一行没单独配的话，就用「画像标签抽取」那套）。"
              : "真的要写，在桌面程序里。"}
          </p>
        </div>

        <div className="script-results" aria-live="polite">
          {drafts.length === 0 && !job && (
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={
                analyzed.length === 0
                  ? "客户库里还没有分析过的客户。先到「客户」里分析，才能写话术。"
                  : "左边选好场景和语气，点「写话术」。"
              }
            >
              {analyzed.length === 0 && (
                <Button type="primary" onClick={() => go("customers")}>
                  去客户库
                </Button>
              )}
            </Empty>
          )}

          {job && (
            <div className="scan-meta script-status">
              {job.retry ?? (waited < 15 ? "正在写…" : `已经等了 ${waited} 秒。模型那边现在比较忙，还在写；字出来会一个一个冒出来。`)}
            </div>
          )}

          <div className="version-grid">
            {drafts.map((d) =>
              d.saved && !job ? (
                <VersionCard key={d.saved.id} script={d.saved} options={options} actions={actions} note={d.why} />
              ) : (
                <DraftCard
                  key={d.angle} angle={options.angles.find((a) => a.id === d.angle)?.label ?? d.angle}
                  hint={options.angles.find((a) => a.id === d.angle)?.hint ?? ""} text={d.text} started={d.started}
                  why={d.why} warnings={d.warnings} streaming={!!job}
                />
              ),
            )}
          </div>

          {result && !job && (
            <div className="scan-meta script-result-note">
              用的是 {result.provider} · {result.model}，{Math.round(result.latencyMs / 1000)} 秒，输出 {fmtTokens(result.completionTokens)} token。
              看着不对的直接改，改完点「改好了」。
            </div>
          )}
        </div>
      </section>

      <section className="card rise" style={stagger(3)}>
        <div className="card-head">
          <div>
            <h3>话术记录</h3>
            <p>写过的都在这里。收藏的以后能当范本；发出去以后标一下效果。</p>
          </div>
          <Radio.Group
            optionType="button" size="small" className="pick-group" value={historyFilter}
            options={[
              { value: "all", label: "全部" },
              { value: "favorites", label: "收藏" },
              { value: "customer", label: "这个客户" },
            ]}
            onChange={(e) => setHistoryFilter(e.target.value as HistoryFilter)}
          />
        </div>
        {groups.length === 0 ? (
          <p className="muted">
            {history.length === 0 ? "还没写过。" : historyFilter === "favorites" ? "还没有收藏的。" : "这个客户还没写过。"}
          </p>
        ) : (
          <div className="history-list">
            {groups.map(({ batch, scripts }) => (
              <HistoryGroup key={batch} scripts={scripts} options={options} actions={actions} />
            ))}
          </div>
        )}
        {history.length >= 300 && <p className="muted">只列最近的 {fmtInt(history.length)} 条。</p>}
      </section>
    </PageShell>
  );
}
