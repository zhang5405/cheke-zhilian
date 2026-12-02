import { useEffect, useState } from "react";
import { Alert, AutoComplete, Button, Collapse, Input, InputNumber, Popconfirm, Segmented, Table, Tag, Tooltip, message } from "antd";
import type { ColumnsType } from "antd/es/table";
import Placeholder from "../components/Placeholder";
import PageShell, { stagger } from "../components/PageShell";
import {
  cancelLocalAsrDownload, deleteProvider, deleteVehicleTemplate, embeddingStatus, engineStatus, getRouting, getUsage,
  inDesktop, listModels, listProviders, localAsrDownload, localAsrStatus, localAsrTest, onEmbedProgress,
  onExtractProgress, onModelProgress, rebuildEmbeddings, saveProvider, setRouting, testRouting, toEngineError,
  vehicleTemplates,
} from "../lib/api";
import { demoEmbedStatus, demoSettings } from "../lib/demo";
import { fmtInt, fmtTokens } from "../lib/format";
import { ASR_HINT, COPY_HINT, EMBED_HINT, LOCAL_ASR_HINT, LOCAL_MODEL_LABEL, PROVIDER_PRESETS, TASKS, taskLabel, VEHICLE_FIELDS } from "../lib/labels";
import type {
  EmbedProgress, EmbedStatus, EmbedSummary, EngineStatus, LocalModelStatus, ModelList, Provider, ProviderInput, Routing,
  Template, TestReport, UsageRow,
} from "../lib/types";

/** 提示条（「保存了」这类）。得从 message.useMessage 拿，静态的 message 用不上主题 */
type Notify = ReturnType<typeof message.useMessage>[0];

const EMPTY_FORM: ProviderInput = { id: null, name: "", baseUrl: "", apiKey: "", priceIn: null, priceOut: null, extraJson: "{}" };

export default function Settings() {
  const [notify, context] = message.useMessage();
  const desktop = inDesktop();
  // 模型配置的列表两块都要用，放在这里统一管：加了一套之后，任务路由那边马上能选到
  const [providers, setProviders] = useState<Provider[]>(() => (desktop ? [] : demoSettings().providers));
  useEffect(() => {
    if (desktop) listProviders().then(setProviders).catch(() => {});
  }, [desktop]);
  return (
    <PageShell title="设置" lede="模型怎么配、数据怎么管，都在这里。">
      {context}
      <ModelProviders notify={notify} providers={providers} setProviders={setProviders} />
      <TaskRouting notify={notify} providers={providers} />
      <VectorCard notify={notify} />
      <UsageCard />
      <EngineCard />
      <TemplateCard notify={notify} />
      <Placeholder
        style={stagger(7)}
        title="之后会加的"
        items={[
          { t: "数据管理", d: "加密备份和还原、标签导出 Excel、清理" },
          { t: "账号", d: "登录信息、订阅状态、到期时间、在线设备" },
        ]}
      />
    </PageShell>
  );
}

// ---------------------------------------------------------------- 模型配置

function ModelProviders({
  notify,
  providers,
  setProviders,
}: {
  notify: Notify;
  providers: Provider[];
  setProviders: (rows: Provider[]) => void;
}) {
  const desktop = inDesktop();
  const [form, setForm] = useState<ProviderInput | null>(null);
  const [preset, setPreset] = useState(PROVIDER_PRESETS[0].id);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"models" | "save" | null>(null);
  const [models, setModels] = useState<ModelList | null>(null);

  async function load() {
    try {
      setProviders(await listProviders());
      setError(null);
    } catch (e) {
      setError(toEngineError(e).message);
    }
  }
  useEffect(() => {
    if (desktop) void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop]);

  function openNew() {
    const first = PROVIDER_PRESETS[0];
    setPreset(first.id);
    setForm({ ...EMPTY_FORM, name: first.name, baseUrl: first.baseUrl, extraJson: first.extraJson });
    setModels(null);
    setError(null);
  }

  function openEdit(provider: Provider) {
    setPreset(PROVIDER_PRESETS.find((p) => p.baseUrl === provider.baseUrl)?.id ?? "");
    setForm({
      id: provider.id,
      name: provider.name,
      baseUrl: provider.baseUrl,
      apiKey: "",
      priceIn: provider.priceIn,
      priceOut: provider.priceOut,
      extraJson: provider.extraJson,
    });
    setModels(null);
    setError(null);
  }

  /** 换了服务商：地址和额外参数跟着换。名字还是预置里的名字时也一起换 */
  function applyPreset(id: string) {
    setPreset(id);
    const picked = PROVIDER_PRESETS.find((p) => p.id === id);
    if (!picked) return;
    setForm((current) =>
      current && {
        ...current,
        name: !current.name || PROVIDER_PRESETS.some((p) => p.name === current.name) ? picked.name : current.name,
        baseUrl: picked.baseUrl,
        extraJson: picked.extraJson,
      },
    );
  }

  function set<K extends keyof ProviderInput>(key: K, value: ProviderInput[K]) {
    setForm((current) => (current ? { ...current, [key]: value } : current));
  }

  async function fetchModels() {
    if (!form) return;
    setBusy("models");
    setError(null);
    try {
      setModels(await listModels({ ...form, apiKey: form.apiKey?.trim() || null }));
    } catch (e) {
      setError(`拿不到模型列表：${toEngineError(e).message}`);
      setModels(null);
    } finally {
      setBusy(null);
    }
  }

  async function save() {
    if (!form) return;
    setBusy("save");
    setError(null);
    try {
      await saveProvider({ ...form, apiKey: form.apiKey?.trim() || null });
      setForm(null);
      await load();
      notify.success(form.id ? "改好了" : "加上了这套模型配置");
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(null);
    }
  }

  async function remove(id: number) {
    try {
      await deleteProvider(id);
      await load();
      notify.success("删掉了。用它当模型的任务改成了「没设置」");
    } catch (e) {
      setError(toEngineError(e).message);
    }
  }

  const note = PROVIDER_PRESETS.find((p) => p.id === preset)?.note;

  return (
    <section className="card rise" style={stagger(1)}>
      <div className="card-head">
        <div>
          <h3>模型配置</h3>
          <p>分析客户用的是哪一家的模型。key 加密后存在这台电脑上，界面上只显示后 4 位。</p>
        </div>
        <Button type="primary" disabled={!desktop} onClick={openNew}>
          添加一套
        </Button>
      </div>
      {!desktop && <p className="muted">这是浏览器里的预览，下面是虚构的配置。真的要改，在桌面程序里。</p>}
      {error && <Alert type="error" showIcon className="card-alert" message={error} />}
      {providers.length === 0 && !form && (
        <p className="muted">还没有配置。点「添加一套」，选一家服务商，把 API key 填进去就行。</p>
      )}
      {providers.length > 0 && (
        <div className="provider-list">
          {providers.map((p) => (
            <div className="provider-row" key={p.id}>
              <div className="provider-name">{p.name}</div>
              <div className="mono provider-url" title={p.baseUrl}>
                {p.baseUrl}
              </div>
              <div className="mono provider-key">{p.keyLast4 ? `•••• ${p.keyLast4}` : "没设 key"}</div>
              <div className="provider-price">
                {p.priceIn !== null || p.priceOut !== null
                  ? `${p.priceIn ?? 0} / ${p.priceOut ?? 0} 元每百万 token`
                  : "没填单价"}
              </div>
              <div className="provider-actions">
                <Button size="small" type="link" disabled={!desktop} onClick={() => openEdit(p)}>
                  编辑
                </Button>
                <Popconfirm
                  title={`删除「${p.name}」？`}
                  description="用它当模型的任务会变成「没设置」"
                  disabled={!desktop}
                  onConfirm={() => remove(p.id)}
                >
                  <Button size="small" type="link" danger disabled={!desktop}>
                    删除
                  </Button>
                </Popconfirm>
              </div>
            </div>
          ))}
        </div>
      )}

      {form && (
        <div className="provider-form">
          <div className="form-row">
            <span className="form-label">服务商</span>
            <Segmented
              size="small"
              value={preset}
              onChange={(v) => applyPreset(String(v))}
              options={PROVIDER_PRESETS.map((p) => ({ value: p.id, label: p.name }))}
            />
          </div>
          {note && <p className="form-note">{note}</p>}
          <div className="form-grid">
            <label>
              名称
              <Input value={form.name} onChange={(e) => set("name", e.target.value)} placeholder="随便起个名字" style={{ maxWidth: 260 }} />
            </label>
            <label className="span2">
              接口地址
              <Input value={form.baseUrl} onChange={(e) => set("baseUrl", e.target.value)} placeholder="https://…" className="mono-input" />
            </label>
            <label className="span2">
              API key
              <Input.Password
                value={form.apiKey ?? ""}
                onChange={(e) => set("apiKey", e.target.value)}
                placeholder={form.id ? "不填就不改原来的" : "到服务商的开放平台创建一个"}
                autoComplete="new-password"
                aria-label="API key"
                style={{ maxWidth: 420 }}
              />
            </label>
          </div>
          <Collapse
            ghost
            size="small"
            items={[
              {
                key: "advanced",
                label: "高级：单价和额外参数（可以不填）",
                children: (
                  <div className="form-grid">
                    <label>
                      输入单价（元 / 百万 token）
                      <InputNumber min={0} value={form.priceIn} onChange={(v) => set("priceIn", v)} placeholder="不填" style={{ width: 160 }} />
                    </label>
                    <label>
                      输出单价（元 / 百万 token）
                      <InputNumber min={0} value={form.priceOut} onChange={(v) => set("priceOut", v)} placeholder="不填" style={{ width: 160 }} />
                    </label>
                    <label className="span2">
                      每次请求额外带上的参数（JSON）
                      <Input.TextArea
                        value={form.extraJson ?? "{}"}
                        onChange={(e) => set("extraJson", e.target.value)}
                        autoSize={{ minRows: 2, maxRows: 5 }}
                        className="mono-input"
                      />
                    </label>
                  </div>
                ),
              },
            ]}
          />
          <div className="form-actions">
            <Button loading={busy === "models"} disabled={busy !== null} onClick={fetchModels}>
              获取模型列表
            </Button>
            <Button type="primary" loading={busy === "save"} disabled={busy !== null} onClick={save}>
              保存
            </Button>
            <Button disabled={busy !== null} onClick={() => setForm(null)}>
              取消
            </Button>
          </div>
          {models && (
            <div className="model-list">
              <span className="muted">
                这套配置能用 {fmtInt(models.models.length)} 个模型，用了 {models.latencyMs} 毫秒：
              </span>
              {models.models.map((m) => (
                <Tag key={m} className="mono tag none">
                  {m}
                </Tag>
              ))}
            </div>
          )}
        </div>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- 任务路由

function TaskRouting({ notify, providers }: { notify: Notify; providers: Provider[] }) {
  const desktop = inDesktop();
  // 浏览器里 `#demo/settings/local` 看「在本机跑」的样子，`#demo/settings/copy-fallback` 看「话术生成」跟着抽取走的样子
  const [routing, setRows] = useState<Routing[]>(() => {
    const rows = desktop ? [] : demoSettings().routing;
    if (location.hash.endsWith("/local")) return rows.map((r) => (r.task === "asr" ? { ...r, engine: "local" } : r));
    if (location.hash.endsWith("/copy-fallback")) return rows.map((r) => (r.task === "copy" ? { ...r, providerId: null, modelName: "" } : r));
    return rows;
  });
  const [saved, setSaved] = useState(() => JSON.stringify(desktop ? [] : demoSettings().routing));
  const [options, setOptions] = useState<Record<string, string[]>>({});
  const [reports, setReports] = useState<Record<string, TestReport | string>>({});
  const [testing, setTesting] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function load() {
    try {
      const r = await getRouting();
      setRows(r);
      setSaved(JSON.stringify(r));
      setError(null);
    } catch (e) {
      setError(toEngineError(e).message);
    }
  }
  useEffect(() => {
    if (desktop) void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop]);

  const dirty = JSON.stringify(routing) !== saved;

  function update(task: string, patch: Partial<Routing>) {
    setRows((prev) => prev.map((r) => (r.task === task ? { ...r, ...patch } : r)));
  }

  async function pullModels(row: Routing) {
    const provider = providers.find((p) => p.id === row.providerId);
    if (!provider) {
      setReports((prev) => ({ ...prev, [row.task]: "先选一套模型配置" }));
      return;
    }
    setTesting(row.task);
    try {
      const list = await listModels({ id: provider.id, name: provider.name, baseUrl: provider.baseUrl, apiKey: "" });
      setOptions((prev) => ({ ...prev, [String(provider.id)]: list.models }));
      setReports((prev) => ({ ...prev, [row.task]: `${provider.name} 能用 ${fmtInt(list.models.length)} 个模型，用了 ${list.latencyMs} 毫秒。点模型名那个框就能选。` }));
    } catch (e) {
      setReports((prev) => ({ ...prev, [row.task]: `拿不到模型列表：${toEngineError(e).message}` }));
    } finally {
      setTesting(null);
    }
  }

  async function test(row: Routing) {
    setTesting(row.task);
    try {
      const report = await testRouting(row);
      setReports((prev) => ({ ...prev, [row.task]: report }));
    } catch (e) {
      setReports((prev) => ({ ...prev, [row.task]: toEngineError(e).message }));
    } finally {
      setTesting(null);
    }
  }

  async function save() {
    setBusy(true);
    setError(null);
    try {
      for (const row of routing) await setRouting(row);
      notify.success("保存了");
      await load();
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="card rise" style={stagger(2)}>
      <div className="card-head">
        <div>
          <h3>任务路由</h3>
          <p>每一类任务用哪套配置的哪个模型、怎么调。四类都已经用上了：分析标签、写话术、算向量、转写语音。</p>
        </div>
        <span className="muted">{dirty ? "有改动还没保存" : "都已保存"}</span>
        <Button type="primary" disabled={!dirty || busy || !desktop} loading={busy} onClick={save}>
          保存
        </Button>
      </div>
      {error && <Alert type="error" showIcon className="card-alert" message={error} />}
      <div className="routing-list">
        {TASKS.map((task) => {
          const row = routing.find((r) => r.task === task.id);
          if (!row) return null;
          const report = reports[task.id];
          // 语音转写有两条路：走接口，或者在本机跑模型。选了本机就不用填接口那套
          const local = task.id === "asr" && row.engine === "local";
          // 「话术生成」这一行没单独配时，写话术用的是「画像标签抽取」那套（见 Rust 里 generate_scripts 的退路）。
          // 界面要把这件事说出来，不然看着像「没配模型却写得出话术」
          const extractRow = routing.find((r) => r.task === "extract");
          const copyFollows = task.id === "copy" && !row.providerId && !row.modelName;
          const extractProvider = extractRow?.providerId ? providers.find((p) => p.id === extractRow.providerId)?.name : undefined;
          return (
            <div className={`routing-row${task.ready ? "" : " not-ready"}`} key={task.id}>
              <div className="routing-task">
                <b>{task.label}</b>
                {!task.ready && <Tag className="tag none">还没接上</Tag>}
                {copyFollows && <Tag className="tag group">没单独配，跟着「画像标签抽取」</Tag>}
              </div>
              {task.id === "asr" && (
                <div className="asr-engine">
                  <Segmented
                    size="small" aria-label="语音转写走哪条路" disabled={!desktop}
                    value={local ? "local" : "api"}
                    onChange={(v) => update("asr", { engine: String(v) })}
                    options={[
                      { value: "api", label: "走接口" },
                      { value: "local", label: "在本机跑" },
                    ]}
                  />
                  <span className="muted">{local ? "语音不出这台电脑，不花钱。要下载一次模型。" : "语音发给转写模型，按量计费，不用下载东西。"}</span>
                  <span className="muted small">{dirty ? "选完点上面的「保存」" : ""}</span>
                </div>
              )}
              {local && <LocalModelCard notify={notify} />}
              {!local && (
              <>
              <div className="routing-fields">
                <div className="field">
                  <span>用哪套配置</span>
                  {providers.length === 0 ? (
                    <span className="muted">还没有配置，先在上面「添加一套」</span>
                  ) : (
                    <Segmented
                      size="small"
                      disabled={!task.ready || !desktop}
                      // 没选时给一个谁也对不上的数。给 undefined 的话控件会自己把第一项画成选中，
                      // 点它也不触发，界面上看着选了、库里其实是空的
                      value={row.providerId ?? -1}
                      onChange={(v) => update(task.id, { providerId: Number(v), modelName: "" })}
                      options={providers.map((p) => ({ value: p.id, label: p.name }))}
                    />
                  )}
                </div>
                <label className="field">
                  <span>模型名</span>
                  <AutoComplete
                    disabled={!task.ready || !desktop}
                    style={{ width: 230 }}
                    placeholder={task.id === "copy" ? "不填就用「画像标签抽取」那套的" : "填模型名，或者拉取"}
                    value={row.modelName}
                    onChange={(v) => update(task.id, { modelName: String(v) })}
                    options={(options[String(row.providerId)] ?? []).map((m) => ({ value: m }))}
                    filterOption={(input, option) => String(option?.value ?? "").toLowerCase().includes(input.toLowerCase())}
                  />
                </label>
                <Tooltip title={task.ready ? "去服务商那里问一下这套配置能用哪些模型" : "这一类还没接上，先不用配"}>
                  <Button size="small" disabled={!task.ready || !desktop} loading={testing === task.id} onClick={() => pullModels(row)}>
                    拉取模型
                  </Button>
                </Tooltip>
                <Tooltip title={task.ready ? "真发一句话过去，看通不通、要多久" : "这一类还没接上"}>
                  <Button size="small" disabled={!task.ready || !desktop} loading={testing === task.id} onClick={() => test(row)}>
                    测试连接
                  </Button>
                </Tooltip>
              </div>
              <Collapse
                ghost
                size="small"
                className="routing-adv"
                items={[
                  {
                    key: "advanced",
                    label: "高级",
                    children: (
                      <div className="adv-grid">
                        <label>
                          温度
                          <Tooltip title="越低越老实。抽取标签要老实，0 到 0.3 就行">
                            <InputNumber min={0} max={2} step={0.1} value={row.temperature} onChange={(v) => update(task.id, { temperature: v ?? 0.1 })} />
                          </Tooltip>
                        </label>
                        <label>
                          最大输出 token
                          <Tooltip title="模型一次最多能写多少。分析聊天记录，4096 够用">
                            <InputNumber min={256} max={131072} step={256} value={row.maxTokens} onChange={(v) => update(task.id, { maxTokens: v ?? 4096 })} />
                          </Tooltip>
                        </label>
                        <label>
                          超时（秒）
                          <InputNumber min={5} max={3600} value={row.timeoutSec} onChange={(v) => update(task.id, { timeoutSec: v ?? 180 })} />
                        </label>
                        <label>
                          失败重试次数
                          <Tooltip title="限流、网络抖动时自动重试这么多次">
                            <InputNumber min={0} max={10} value={row.retries} onChange={(v) => update(task.id, { retries: v ?? 4 })} />
                          </Tooltip>
                        </label>
                      </div>
                    ),
                  },
                ]}
              />
              </>
              )}
              {task.id === "embed" && <div className="embed-hint">{EMBED_HINT}</div>}
              {task.id === "copy" && (
                <div className="embed-hint">
                  {copyFollows
                    ? extractProvider && extractRow?.modelName
                      ? `这一行没单独配。现在写话术用的是「画像标签抽取」那套：${extractProvider} · ${extractRow.modelName}。想让话术换个模型，在这一行选一套配置、填上模型名，再点「保存」。`
                      : "这一行没单独配，「画像标签抽取」也还没配：现在写话术会提示先去配模型。"
                    : COPY_HINT}
                </div>
              )}
              {task.id === "asr" && !local && <div className="embed-hint">{ASR_HINT}</div>}
              {!local && report && (
                <div className={`routing-report${typeof report === "string" ? "" : " ok"}`}>
                  {typeof report === "string" ? report : `通了：${report.model || row.modelName}，${report.latencyMs} 毫秒，回的是「${report.reply}」`}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}

// ---------------------------------------------------------------- 本机转写的模型

/** 「在本机跑」时才显示：模型下没下载、下载进度、试一下 */
function LocalModelCard({ notify }: { notify: Notify }) {
  const desktop = inDesktop();
  const [status, setStatus] = useState<LocalModelStatus | null>(() =>
    desktop ? null : { dir: "", installed: true, bytesDone: 239_549_735, bytesTotal: 239_549_735, engine: "sherpa-onnx" },
  );
  // 下载中：哪个文件、下了多少
  const [downloading, setDownloading] = useState<{ file: string; done: number; total: number; verifying: boolean } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [report, setReport] = useState<string | null>(null);

  const load = () =>
    localAsrStatus()
      .then(setStatus)
      .catch((e) => setError(toEngineError(e).message));

  useEffect(() => {
    if (!desktop) return;
    let alive = true;
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
    let stop: (() => void) | undefined;
    onModelProgress((p) => {
      if (!alive) return;
        if (p.phase === "finished") {
          setDownloading(null);
          void load();
        } else {
          setDownloading({ file: p.file ?? "", done: p.done ?? 0, total: p.total ?? 0, verifying: p.phase === "verifying" });
        }
      })
      .then((fn) => (alive ? (stop = fn) : fn()))
      .catch(() => {});
    return () => {
      alive = false;
      stop?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop]);

  async function download() {
    setError(null);
    setDownloading({ file: "model.int8.onnx", done: status?.bytesDone ?? 0, total: 239_233_841, verifying: false });
    try {
      setStatus(await localAsrDownload());
      notify.success("模型下载好了。现在转写不用联网。");
    } catch (e) {
      setError(toEngineError(e).message);
      void load();
    } finally {
      setDownloading(null);
    }
  }

  async function test() {
    setTesting(true);
    setError(null);
    try {
      setReport(await localAsrTest());
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setTesting(false);
    }
  }

  const mb = (bytes: number) => (bytes / 1_048_576).toFixed(0);
  const ready = !!status?.installed;

  return (
    <div className="local-model">
      <div className="local-model-head">
        <b>{LOCAL_MODEL_LABEL}</b>
        <span className="mono muted">239 MB</span>
        {ready && <Tag className="tag imp done">已就绪</Tag>}
      </div>
      <p className="form-note">{LOCAL_ASR_HINT}</p>
      {!desktop && <p className="form-note">这是浏览器里的预览。真的要下载，在桌面程序里。</p>}
      {ready ? (
        <div className="local-model-actions">
          <span className="muted small" title={status?.dir}>模型放在 {status?.dir}</span>
          <Button size="small" loading={testing} disabled={!desktop} onClick={test}>
            {report ? "再试一次" : "试一下能不能跑"}
          </Button>
        </div>
      ) : downloading ? (
        <div className="local-model-progress" aria-live="polite">
          <div className="scan-bar">
            <i style={{ width: `${downloading.total ? Math.min(100, (100 * downloading.done) / downloading.total) : 0}%` }} />
          </div>
          <div className="scan-meta">
            {downloading.verifying
              ? "下完了，正在核对文件…"
              : `正在下载 ${downloading.file}：${mb(downloading.done)} / ${mb(downloading.total)} MB。断了也没事，下次接着下。`}
          </div>
          <Button size="small" onClick={() => cancelLocalAsrDownload()}>
            先停
          </Button>
        </div>
      ) : (
        <div className="local-model-actions">
          <span className="muted small">
            {status && status.bytesDone > 0 ? `已经下了 ${mb(status.bytesDone)} MB，还没下完` : "还没下载"}
          </span>
          <Button size="small" type="primary" disabled={!desktop} onClick={download}>
            下载模型
          </Button>
        </div>
      )}
      {report && <div className="routing-report ok">{report}</div>}
      {error && <Alert type="error" showIcon className="card-alert" message={error} />}
    </div>
  );
}

// ---------------------------------------------------------------- 向量

function VectorCard({ notify }: { notify: Notify }) {
  const desktop = inDesktop();
  const [status, setStatus] = useState<EmbedStatus | null>(() => (desktop ? null : demoEmbedStatus()));
  // 自己点了「更新向量」才记进度；车源页加车时后台悄悄补的不算
  const [job, setJob] = useState<(EmbedProgress & { retry?: string }) | null>(null);
  const [summary, setSummary] = useState<EmbedSummary | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = () =>
    embeddingStatus()
      .then(setStatus)
      .catch(() => {});

  useEffect(() => {
    if (!desktop) return;
    let alive = true;
    const refresh = () =>
      embeddingStatus()
        .then((s) => alive && setStatus(s))
        .catch(() => {});
    void refresh();
    // 后台补向量结束了也重新读一遍数字
    let stop: (() => void) | undefined;
    onEmbedProgress((p) => {
      if (!alive) return;
      if (p.phase === "finished") void refresh();
      setJob((prev) => {
        if (!prev) return prev;
        if (p.phase === "retry") return { ...prev, retry: `${p.message} ${p.waitSec} 秒后自动重试，不用管。` };
        const { retry: _cleared, ...rest } = { ...prev, ...p };
        return rest;
      });
    })
      .then((fn) => (alive ? (stop = fn) : fn()))
      .catch(() => {});
    return () => {
      alive = false;
      stop?.();
    };
  }, [desktop]);

  async function run() {
    setJob({ phase: "working", done: 0, total: 0 });
    setError(null);
    setSummary(null);
    try {
      setSummary(await rebuildEmbeddings());
      notify.success("向量更新好了");
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setJob(null);
      if (desktop) void load();
    }
  }

  const fraction = (done: number, total: number) => (total ? `${fmtInt(done)} / ${fmtInt(total)}` : "—");

  return (
    <section className="card rise" style={stagger(3)}>
      <div className="card-head">
        <div>
          <h3>向量</h3>
          <p>
            配了向量模型，匹配时多一层「意思上像不像」：客户说「家里人多，想换个大点的」，能对上「七座大空间 SUV」。
            没配也能用，匹配只按标签打分。
          </p>
        </div>
        <Button type="primary" disabled={!desktop || !status?.configured || !!job} loading={!!job} onClick={run}>
          更新向量
        </Button>
      </div>
      {!desktop && <p className="muted">这是浏览器里的预览，下面是虚构的状态。</p>}
      {error && <Alert type="error" showIcon className="card-alert" message={error} />}
      <dl className="engine-facts vector-facts">
        <dt>向量模型</dt>
        <dd>
          {!status
            ? "正在读…"
            : status.configured
              ? (
                <>
                  <span className="mono">{status.provider}</span> · <span className="mono">{status.model}</span>
                </>
              )
              : "还没配。在上面「任务路由」的「向量检索」那一行配一个"}
        </dd>
        <dt>分析过的客户</dt>
        <dd className="mono">{status ? fraction(status.customersDone, status.customersTotal) : "…"}</dd>
        <dt>在售的车源</dt>
        <dd className="mono">{status ? fraction(status.vehiclesDone, status.vehiclesTotal) : "…"}</dd>
      </dl>
      {job && (
        <div className="embed-job" aria-live="polite">
          <div className="scan-bar">
            <i style={{ width: `${job.total ? (100 * job.done) / job.total : 0}%` }} />
          </div>
          <div className="scan-meta">
            {job.retry ?? (job.total ? `已经算了 ${fmtInt(job.done)} / ${fmtInt(job.total)} 条` : "正在准备…")}
          </div>
        </div>
      )}
      {summary && (
        <p className="muted">
          这次算了 {fmtInt(summary.customersDone)} 个客户、{fmtInt(summary.vehiclesDone)} 台车，用了 {summary.seconds} 秒
          {summary.dim ? `，{summary.dim} 维` : ""}。
        </p>
      )}
      <p className="muted">加车、改车、分析完客户之后都会自动补上新的向量，一般不用手动点。这里是把缺的、过时的全部补齐。</p>
    </section>
  );
}

// ---------------------------------------------------------------- 表格记法

function TemplateCard({ notify }: { notify: Notify }) {
  const desktop = inDesktop();
  const [rows, setRows] = useState<Template[]>(() =>
    desktop
      ? []
      : [
          {
            id: 1, name: "本周车单", updatedAt: "2026-11-20T10:00:00+08:00",
            filePattern: "序号|车源|上牌时间|表显里程|报价（万）|颜色|备注",
            mapping: { title: 1, year: 2, mileage: 3, price: 4, color: 5, highlights: 6 },
          },
        ],
  );

  useEffect(() => {
    if (desktop) vehicleTemplates().then(setRows).catch(() => {});
  }, [desktop]);

  async function remove(id: number) {
    try {
      await deleteVehicleTemplate(id);
      setRows((prev) => prev.filter((t) => t.id !== id));
      notify.success("删掉了。下次导这样的表会重新让你指");
    } catch (e) {
      notify.error(toEngineError(e).message);
    }
  }

  const mappingText = (t: Template) =>
    Object.entries(t.mapping)
      .sort((a, b) => a[1] - b[1])
      .map(([field, column]) => `${VEHICLE_FIELDS.find((f) => f[0] === field)?.[1] ?? field} ← 第 ${column + 1} 列`)
      .join("，");

  return (
    <section className="card rise" style={stagger(6)}>
      <div className="card-head">
        <div>
          <h3>表格记法</h3>
          <p>导入车源时指过一次的「哪一列对哪一项」。下次表头一样的表自动套上；指得不合适就删掉，下次重新指。</p>
        </div>
      </div>
      {rows.length === 0 && <p className="muted">还没有存下来的记法。到「车源」里导一次表格就有了。</p>}
      {rows.length > 0 && (
        <div className="provider-list">
          {rows.map((t) => (
            <div className="template-row" key={t.id}>
              <div className="provider-name">{t.name}</div>
              <div className="provider-mapping" title={t.filePattern}>
                {mappingText(t)}
              </div>
              <div className="provider-actions">
                <Popconfirm title="删掉这条记法？" disabled={!desktop} onConfirm={() => remove(t.id)}>
                  <Button size="small" type="link" danger disabled={!desktop}>
                    删除
                  </Button>
                </Popconfirm>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- 用量

function UsageCard() {
  const desktop = inDesktop();
  const [rows, setRows] = useState<UsageRow[]>(() => (desktop ? [] : demoSettings().usage));

  useEffect(() => {
    if (!desktop) return;
    let alive = true;
    const load = () => getUsage().then((rows) => alive && setRows(rows)).catch(() => {});
    void load();
    // 分析一结束就重新读一遍，不然这里还是上一次的数
    let stop: (() => void) | undefined;
    onExtractProgress((p) => p.phase === "finished" && void load())
      .then((fn) => (alive ? (stop = fn) : fn()))
      .catch(() => {});
    return () => {
      alive = false;
      stop?.();
    };
  }, [desktop]);

  const total = rows.reduce(
    (acc, r) => ({
      calls: acc.calls + r.calls,
      prompt: acc.prompt + r.promptTokens,
      completion: acc.completion + r.completionTokens,
      cost: acc.cost + r.estCost,
    }),
    { calls: 0, prompt: 0, completion: 0, cost: 0 },
  );

  const columns: ColumnsType<UsageRow> = [
    { title: "任务", dataIndex: "task", width: 130, render: (t: string) => taskLabel(t) },
    { title: "模型", dataIndex: "modelName", render: (m: string) => <span className="mono">{m}</span> },
    { title: "次数", dataIndex: "calls", width: 90, align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    { title: "输入 token", dataIndex: "promptTokens", width: 120, align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    { title: "输出 token", dataIndex: "completionTokens", width: 120, align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    {
      title: "估算费用（元）", dataIndex: "estCost", width: 140, align: "right",
      render: (n: number) => <span className="mono">{n === 0 ? "—" : n.toFixed(3)}</span>,
    },
  ];

  return (
    <section className="card rise" style={stagger(4)}>
      <div className="card-head">
        <div>
          <h3>用量</h3>
          <p>按模型记的 token 数。费用按「模型配置」里填的单价估，没填单价的不算钱。</p>
        </div>
      </div>
      <Table<UsageRow>
        size="small"
        rowKey={(r) => `${r.task}|${r.modelName}`}
        pagination={false}
        columns={columns}
        dataSource={rows}
        locale={{ emptyText: "还没有调用过模型。到「客户」的「客户库」里分析一次，这里就有数了。" }}
        summary={() =>
          rows.length > 0 && (
            <Table.Summary fixed>
              <Table.Summary.Row className="usage-total">
                <Table.Summary.Cell index={0}>合计</Table.Summary.Cell>
                <Table.Summary.Cell index={1} />
                <Table.Summary.Cell index={2}>
                  <span className="mono">{fmtInt(total.calls)}</span>
                </Table.Summary.Cell>
                <Table.Summary.Cell index={3}>
                  <span className="mono">{fmtTokens(total.prompt)}</span>
                </Table.Summary.Cell>
                <Table.Summary.Cell index={4}>
                  <span className="mono">{fmtTokens(total.completion)}</span>
                </Table.Summary.Cell>
                <Table.Summary.Cell index={5}>
                  <span className="mono">{total.cost === 0 ? "—" : total.cost.toFixed(3)}</span>
                </Table.Summary.Cell>
              </Table.Summary.Row>
            </Table.Summary>
          )
        }
      />
    </section>
  );
}

// ---------------------------------------------------------------- 导入引擎

function EngineCard() {
  const [status, setStatus] = useState<EngineStatus | null>(null);
  useEffect(() => {
    let alive = true;
    engineStatus()
      .then((s) => alive && setStatus(s))
      .catch(() => alive && setStatus(null));
    return () => {
      alive = false;
    };
  }, []);

  return (
    <section className="card engine rise" style={stagger(5)}>
      <h3>导入引擎</h3>
      <p>读微信记录、建索引的那一步靠它。它是本机上的「微信记录导出.exe」。</p>
      <dl className="engine-facts">
        <dt>状态</dt>
        <dd>
          {!inDesktop() ? "只能在桌面程序里查看" : status === null ? "正在检查…" : status.found ? "已找到，可以用" : "没找到"}
        </dd>
        <dt>位置</dt>
        <dd className="mono engine-path">{status?.path ?? "—"}</dd>
      </dl>
    </section>
  );
}
