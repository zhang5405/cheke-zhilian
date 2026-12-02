import { useEffect, useState } from "react";
import { Alert, Button, Empty, Segmented, Table, Tag, Tooltip } from "antd";
import type { ColumnsType } from "antd/es/table";
import ColdMeter from "../components/ColdMeter";
import PageShell, { stagger } from "../components/PageShell";
import type { Go, Route } from "../Shell";
import { inDesktop, toEngineError, workbenchActions, workbenchMonthly, workbenchOverview } from "../lib/api";
import { demoActions, demoMonthly, demoOverview } from "../lib/demo";
import { fmtInt } from "../lib/format";
import { budgetText, INTENTS } from "../lib/labels";
import type { ActionList, EngineError, MonthStat, Overview, WorkAction } from "../lib/types";

type View = "today" | "cooling" | "stale" | "all";

/** 快凉的：意向 A、B，八到三十天没聊 */
const cooling = (a: WorkAction) =>
  (a.intentLevel === "A" || a.intentLevel === "B") && a.inactiveDays !== null && a.inactiveDays >= 8 && a.inactiveDays <= 30;

/**
 * 工作台：每天打开先看今天该联系谁。
 * 清单按「意向 × 断联」排，一天最多 20 人，每人带着最该推的车，一键去写话术；下面是月度统计。
 */
export default function Workbench({ route, go }: { route: Route; go: Go }) {
  const desktop = inDesktop();
  const demo = !desktop && location.hash.startsWith("#demo");
  const [overview, setOverview] = useState<Overview | null>(() => (demo ? demoOverview() : null));
  const [today, setToday] = useState<ActionList | null>(() => (demo ? demoActions(Date.now()) : null));
  // 要看「快凉的」「全部」时才把所有人都排出来
  const [all, setAll] = useState<ActionList | null>(null);
  const [months, setMonths] = useState<MonthStat[]>(() => (demo ? demoMonthly() : []));
  const [view, setView] = useState<View>("today");
  const [error, setError] = useState<EngineError | null>(null);

  // 这一块是一直挂着的。每次切到它都重读一遍，刚标过的效果、刚分析的客户才看得见
  const here = route.page === "workbench";
  useEffect(() => {
    if (!desktop || !here) return;
    let alive = true;
    const fail = (e: unknown) => alive && setError(toEngineError(e));
    workbenchOverview().then((o) => alive && setOverview(o)).catch(fail);
    workbenchActions(20).then((l) => alive && setToday(l)).catch(fail);
    workbenchMonthly(6).then((m) => alive && setMonths(m)).catch(fail);
    return () => {
      alive = false;
    };
  }, [desktop, here]);

  useEffect(() => {
    if (!desktop || view === "today" || all) return;
    let alive = true;
    workbenchActions(500)
      .then((l) => alive && setAll(l))
      .catch((e) => alive && setError(toEngineError(e)));
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [desktop, view]);

  const list = view === "today" ? today : all;
  const shown = (list?.items ?? []).filter((a) => (view === "cooling" ? cooling(a) : view === "stale" ? a.stale : true));
  const contactedToday = (today?.items ?? []).filter((a) => a.contactedToday).length;
  const staleCount = all?.items.filter((a) => a.stale).length ?? overview?.stale ?? 0;

  const steps = [
    { label: "导入客户", done: (overview?.customers ?? 0) > 0, note: `${fmtInt(overview?.customers ?? 0)} 人`, action: () => go("customers") },
    { label: "分析标签", done: (overview?.analyzed ?? 0) > 0, note: `${fmtInt(overview?.analyzed ?? 0)} 人分析过`, action: () => go("customers") },
    { label: "录车源", done: (overview?.vehicles ?? 0) > 0, note: `${fmtInt(overview?.vehicles ?? 0)} 台在售`, action: () => go("vehicles") },
    { label: "每天照着清单跟人", done: (overview?.sentToday ?? 0) > 0, note: "今天还没发过话术", action: undefined },
  ];
  const next = steps.find((s) => !s.done);

  /** 清单上直接去写话术：凉了几天的走「断联激活」，带着那台车；刚聊过又有对得上的车，走「新车到店」 */
  function write(a: WorkAction) {
    const idle = a.inactiveDays ?? 0;
    const scene = a.vehicle && idle < 3 ? "arrival" : "wake";
    go("scripts", { customer: String(a.id), vehicle: a.vehicle ? String(a.vehicle.id) : "", scene, auto: "1" });
  }

  const monthColumns: ColumnsType<MonthStat> = [
    {
      title: "月份", dataIndex: "month", key: "month", width: 120,
      render: (m: string) => `${m.slice(0, 4)} 年 ${Number(m.slice(5))} 月`,
    },
    { title: "发出去的话术", dataIndex: "sent", key: "sent", align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    { title: "回了的", dataIndex: "replied", key: "replied", align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    {
      title: "回复率", key: "rate", align: "right", width: 90,
      render: (_, m) => <span className="mono">{m.sent ? `${Math.round((100 * m.replied) / m.sent)}%` : "—"}</span>,
    },
    { title: "到店", dataIndex: "visited", key: "visited", align: "right", render: (n: number) => <span className="mono">{fmtInt(n)}</span> },
    {
      title: "唤醒沉睡客户", dataIndex: "reactivated", key: "reactivated", align: "right", width: 130,
      render: (n: number) => <Tooltip title="发的时候已经三十天以上没聊，后来回了的"><span className="mono">{fmtInt(n)}</span></Tooltip>,
    },
  ];
  const total = months.reduce(
    (acc, m) => ({ sent: acc.sent + m.sent, replied: acc.replied + m.replied, visited: acc.visited + m.visited, reactivated: acc.reactivated + m.reactivated }),
    { sent: 0, replied: 0, visited: 0, reactivated: 0 },
  );

  const intent = (a: WorkAction) =>
    a.intentLevel && INTENTS[a.intentLevel] ? (
      <Tooltip title={INTENTS[a.intentLevel].hint}>
        <Tag className={`tag intent ${a.intentLevel}`}>{a.intentLevel} {INTENTS[a.intentLevel].label}</Tag>
      </Tooltip>
    ) : null;

  return (
    <PageShell title="工作台" lede="每天打开，先看今天该联系谁。清单按意向和断联时间排，每人带着最该推的车，一键去写话术。">
      {!desktop && (
        <div className="scan-meta rise" style={{ ...stagger(1), marginBottom: 12 }}>
          这是浏览器里的界面预览，下面都是虚构数据。
        </div>
      )}
      {error && <Alert className="rise" style={stagger(1)} type="error" showIcon closable message={error.message} onClose={() => setError(null)} />}

      {next && (
        <section className="card hero rise" style={stagger(2)}>
          <div>
            <span className="kicker">下一步</span>
            <h3>{next.action ? `下一步：${next.label}` : "照着下面的清单跟人"}</h3>
            <ul className="checks">
              {steps.map((s) => (
                <li key={s.label} data-ok={s.done}>
                  {s.label}
                  {s.note ? ` · ${s.note}` : ""}
                </li>
              ))}
            </ul>
          </div>
          {next.action && (
            <Button type="primary" size="large" onClick={next.action}>
              去{next.label}
            </Button>
          )}
        </section>
      )}

      {overview && (
        <section className="stats five rise" style={stagger(3)}>
          <Stat label="分析过的客户" value={overview.analyzed} note={`导入了 ${fmtInt(overview.customers)} 人`} />
          <Stat label="意向 A · B" value={overview.intentA + overview.intentB} note={`A ${fmtInt(overview.intentA)} · B ${fmtInt(overview.intentB)}`} />
          <Stat label="快凉的" value={overview.cooling} note="A、B 级，八到三十天没聊" />
          <Stat label="沉睡的" value={overview.sleeping} note="三十天以上没聊" />
          <div className="stat today-stat">
            <span className="stat-label">今天</span>
            <span className="today-line">
              已发 <b className="mono">{fmtInt(overview.sentToday)}</b> · 已回 <b className="mono">{fmtInt(overview.repliedToday)}</b>
              {today && <span className="stat-note">清单里联系过 {contactedToday} / {fmtInt(today.items.length)}</span>}
            </span>
          </div>
        </section>
      )}

      <section className="card rise" style={stagger(4)}>
        <div className="card-head">
          <div>
            <h3>今天先联系这些人</h3>
            <p>该联系的程度 = 意向分 × 断联系数：A 级 100、B 级 60、C 级 25；八到三十天没聊的正该跟，刚聊过的不急，凉久了的打对折。一天最多 20 人。</p>
          </div>
          <Segmented
            value={view}
            onChange={(v) => setView(v as View)}
            options={[
              { value: "today", label: <>今天 20 人 <span className="mono cnt">{fmtInt(today?.items.length ?? 0)}</span></> },
              { value: "cooling", label: <>快凉的 <span className="mono cnt">{fmtInt(overview?.cooling ?? 0)}</span></> },
              { value: "stale", label: <>有新消息 <span className="mono cnt">{fmtInt(staleCount)}</span></> },
              { value: "all", label: <>全部 <span className="mono cnt">{fmtInt(all?.total ?? today?.total ?? 0)}</span></> },
            ]}
          />
        </div>

        {overview && overview.customers === 0 && (
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="客户库还是空的。先到「客户」里把微信客户扫进来。" />
        )}
        {overview && overview.customers > 0 && overview.analyzed === 0 && (
          <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="客户导进来了，还没分析标签。分析过才知道谁意向高、谁快凉了。" />
        )}
        {shown.length > 0 ? (
          <ol className="action-list">
            {shown.map((a, i) => (
              <li className={`action-row${a.contactedToday ? " done" : ""}`} key={a.id}>
                <span className="mono rank">{i + 1}</span>
                <div className="action-who">
                  <button type="button" className="row-open" title="看画像、标签和聊天记录" onClick={() => go("customers", { customer: String(a.id) })}>
                    {a.name}
                  </button>
                  {intent(a)}
                  <ColdMeter days={a.inactiveDays} />
                  <span className="muted small">
                    {budgetText(a.budgetMin, a.budgetMax)}
                    {a.brandPref ? ` · ${a.brandPref}` : ""}
                  </span>
                </div>
                <div className="action-why">
                  <div>{a.why}</div>
                  {a.vehicle ? (
                    <button
                      type="button" className="action-car"
                      title="去匹配中心看全部对得上的车"
                      onClick={() => go("match", { customer: String(a.id) })}
                    >
                      <span className="car-line">
                        推这台<span className="mono score">（{a.vehicle.score} 分）</span>：{a.vehicle.title}
                      </span>
                      <span className="muted small">{a.vehicle.reason}</span>
                    </button>
                  ) : overview?.vehicles ? (
                    <span className="muted small">在售的车里没有对得上他的</span>
                  ) : (
                    <span className="muted small">录了车源，这里会带上最该推的那台</span>
                  )}
                </div>
                <div className="action-buttons">
                  <Button type="primary" disabled={!desktop && !demo} onClick={() => write(a)}>
                    写话术
                  </Button>
                </div>
              </li>
            ))}
          </ol>
        ) : (
          overview && overview.analyzed > 0 && (
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={
                view === "today" ? "今天没有该联系的：分析过的客户要么刚聊过，要么说了不买。" : "没有这样的人"
              }
            />
          )
        )}
      </section>

      <section className="card rise" style={stagger(5)}>
        <div className="card-head">
          <div>
            <h3>月度统计</h3>
            <p>
              数字来自话术上的效果标记。发出去以后到「话术」里把那条标成「已发」，回了标「已回」，到店标「已到店」。
              回复率 =（已回 + 已到店）÷ 发出去的。
            </p>
          </div>
        </div>
        <Table<MonthStat>
          size="small" rowKey="month" pagination={false} columns={monthColumns} dataSource={months}
          locale={{ emptyText: "还没有数据。发出去几条话术、标一下效果，这里就有了。" }}
          summary={() =>
            total.sent > 0 && (
              <Table.Summary fixed>
                <Table.Summary.Row className="usage-total">
                  <Table.Summary.Cell index={0}>这 {months.length} 个月合计</Table.Summary.Cell>
                  <Table.Summary.Cell index={1}><span className="mono">{fmtInt(total.sent)}</span></Table.Summary.Cell>
                  <Table.Summary.Cell index={2}><span className="mono">{fmtInt(total.replied)}</span></Table.Summary.Cell>
                  <Table.Summary.Cell index={3}>
                    <span className="mono">{Math.round((100 * total.replied) / total.sent)}%</span>
                  </Table.Summary.Cell>
                  <Table.Summary.Cell index={4}><span className="mono">{fmtInt(total.visited)}</span></Table.Summary.Cell>
                  <Table.Summary.Cell index={5}><span className="mono">{fmtInt(total.reactivated)}</span></Table.Summary.Cell>
                </Table.Summary.Row>
              </Table.Summary>
            )
          }
        />
      </section>
    </PageShell>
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
