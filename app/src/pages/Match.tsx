import { useEffect, useMemo, useState } from "react";
import { Alert, Button, Collapse, Segmented, Select, Spin, Tag, Tooltip } from "antd";
import ColdMeter from "../components/ColdMeter";
import PageShell, { stagger } from "../components/PageShell";
import type { Go, Route } from "../Shell";
import { inDesktop, libraryCustomers, listVehicles, matchCustomer, matchVehicle, toEngineError } from "../lib/api";
import { demoCustomerMatches, demoLibrary, demoVehicleMatches, demoVehicles } from "../lib/demo";
import { fmtInt } from "../lib/format";
import { budgetText, INTENTS, mileageText, priceText, vehicleFacts } from "../lib/labels";
import type { CustomerMatches, LibraryRow, Reason, Vehicle, VehicleMatches } from "../lib/types";

type Mode = "customer" | "vehicle";

/** 不点「再看几个」时先列几个 */
const FIRST = 6;

/**
 * 匹配中心。人找车：选一个客户，排在售的车；车找人：选一台车，排分析过的客户。
 * 每一行都带分数和理由，理由引的是客户原话。
 */
export default function Match({ route, go }: { route: Route; go: Go }) {
  const desktop = inDesktop();
  const demo = !desktop && location.hash.startsWith("#demo");
  const scenario = demo ? (location.hash.split("/")[2] ?? "") : "";

  const [mode, setMode] = useState<Mode>(scenario === "vehicle" ? "vehicle" : "customer");
  const [customers, setCustomers] = useState<LibraryRow[]>(() => (demo ? demoLibrary() : []));
  const [vehicles, setVehicles] = useState<Vehicle[]>(() => (demo ? demoVehicles().filter((v) => v.status === "active") : []));
  const [customerId, setCustomerId] = useState<number | null>(() =>
    demo ? (demoLibrary().find((r) => r.name === "张师傅-凯美瑞")?.id ?? null) : null,
  );
  const [vehicleId, setVehicleId] = useState<number | null>(() => (demo ? 2 : null));
  const [forCustomer, setForCustomer] = useState<VehicleMatches | null>(null);
  const [forVehicle, setForVehicle] = useState<CustomerMatches | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [more, setMore] = useState(false);

  // 这一块是一直挂着的。每次切到它、或者别的页带着一个客户/一台车过来，都重新读一遍客户和车源，
  // 不然刚录的车这里还看不到
  const here = route.page === "match";
  useEffect(() => {
    if (!desktop) return;
    let alive = true;
    libraryCustomers()
      .then((rows) => alive && setCustomers(rows))
      .catch((e) => alive && setError(toEngineError(e).message));
    listVehicles("active")
      .then((rows) => alive && setVehicles(rows))
      .catch((e) => alive && setError(toEngineError(e).message));
    return () => {
      alive = false;
    };
  }, [desktop, here, route.q.vehicle, route.q.customer]);

  // 从别的页带着一个客户或一台车过来（车源页的「找客户」、客户详情里的「找车」）
  useEffect(() => {
    if (route.page !== "match") return;
    if (route.q.vehicle) {
      const id = Number(route.q.vehicle);
      setMode("vehicle");
      setVehicleId(id);
      setMore(false);
    } else if (route.q.customer) {
      setMode("customer");
      setCustomerId(Number(route.q.customer));
      setMore(false);
    }
  }, [route.page, route.q.vehicle, route.q.customer]);

  const customer = customers.find((c) => c.id === customerId) ?? null;
  const vehicle = vehicles.find((v) => v.id === vehicleId) ?? null;
  const analyzed = customers.filter((c) => c.profileExtractedAt);

  // 没选过的话，默认选最该跟的客户（A 优先，说了不买的最后才轮到）/ 头一台在售的车，省得页面一打开是空的
  useEffect(() => {
    if (demo) return;
    if (mode === "customer" && !customerId && analyzed.length) {
      const pick =
        analyzed.find((c) => c.intentLevel === "A") ??
        analyzed.find((c) => c.intentLevel === "B") ??
        analyzed.find((c) => c.intentLevel !== "D") ??
        analyzed[0];
      setCustomerId(pick.id);
    }
    if (mode === "vehicle" && !vehicleId && vehicles.length) setVehicleId(vehicles[0].id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, customers, vehicles]);

  useEffect(() => {
    setMore(false);
    let alive = true;
    if (mode === "customer") {
      setForVehicle(null);
      if (!customerId || !customer?.profileExtractedAt) {
        setForCustomer(null);
        return;
      }
      setLoading(true);
      setError(null);
      (demo ? Promise.resolve(demoVehicleMatches(true)) : matchCustomer(customerId))
        .then((r) => alive && setForCustomer(r))
        .catch((e) => alive && setError(toEngineError(e).message))
        .finally(() => alive && setLoading(false));
    } else {
      setForCustomer(null);
      if (!vehicleId || !vehicle) {
        setForVehicle(null);
        return;
      }
      setLoading(true);
      setError(null);
      (demo ? Promise.resolve(demoCustomerMatches(Date.now(), true)) : matchVehicle(vehicleId))
        .then((r) => alive && setForVehicle(r))
        .catch((e) => alive && setError(toEngineError(e).message))
        .finally(() => alive && setLoading(false));
    }
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, customerId, vehicleId, customers, vehicles]);

  const result = mode === "customer" ? forCustomer : forVehicle;
  const vehicleResult = mode === "vehicle" ? forVehicle : null;
  const items = useMemo(() => {
    if (!result) return [];
    const list = result.items;
    return more ? list : list.slice(0, FIRST);
  }, [result, more]);

  const customerOptions = useMemo(() => {
    const sorted = [...customers].sort((a, b) => Number(!!b.profileExtractedAt) - Number(!!a.profileExtractedAt));
    return sorted.map((c) => ({
      value: c.id,
      disabled: !c.profileExtractedAt,
      label: `${c.name}${c.intentLevel && INTENTS[c.intentLevel] ? ` · ${c.intentLevel} ${INTENTS[c.intentLevel].label}` : ""}${c.profileExtractedAt ? "" : "（还没分析）"}`,
      search: [c.name, c.nickname, c.brandPref ?? ""].join(" "),
    }));
  }, [customers]);

  const vehicleOptions = useMemo(
    () => vehicles.map((v) => ({ value: v.id, label: `${v.title}${v.price !== null ? ` · ${priceText(v.price)}` : ""}`, search: v.title })),
    [vehicles],
  );

  const switchMode = (m: Mode) => {
    setMode(m);
    setError(null);
  };

  return (
    <PageShell
      title="匹配中心"
      lede="人找车、车找人。每一台的加减分都说得出理由，引的是客户原话。"
      aside={
        <Segmented
          value={mode}
          onChange={(v) => switchMode(v as Mode)}
          options={[
            { value: "customer", label: "人找车" },
            { value: "vehicle", label: "车找人" },
          ]}
        />
      }
    >
      {!desktop && (
        <Alert className="rise" style={stagger(1)} type="info" showIcon message="这是在浏览器里打开的界面预览，客户、车源和分数都是编的。" />
      )}
      {error && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon closable
          message="匹配没有做成" description={<div className="err">{error}</div>} onClose={() => setError(null)}
        />
      )}

      <section className="card rise" style={stagger(2)}>
        {mode === "customer" ? (
          <>
            <div className="match-pick">
              <label className="filter">
                给谁找车
                <Select
                  showSearch aria-label="给谁找车" style={{ minWidth: 320 }} value={customerId ?? undefined}
                  options={customerOptions} disabled={demo && analyzed.length <= 1}
                  filterOption={(input, option) => (customerOptions.find((o) => o.value === option?.value)?.search ?? "").toLowerCase().includes(input.toLowerCase())}
                  onChange={(v) => setCustomerId(v)}
                  notFoundContent={customers.length ? "没有这样的人" : "客户库还是空的"}
                />
              </label>
              {analyzed.length === 0 && customers.length > 0 && (
                <Button size="small" onClick={() => go("customers")}>
                  去分析客户
                </Button>
              )}
            </div>
            {customer && !customer.profileExtractedAt && (
              <Alert
                type="info" showIcon className="card-alert" message="这个客户还没分析标签，没法比。"
                action={<Button size="small" type="primary" onClick={() => go("customers", { customer: String(customer.id) })}>去客户库</Button>}
              />
            )}
            {customer?.profileExtractedAt && (
              <div className="match-subject">
                <div className="subject-line">
                  <b>{customer.name}</b>
                  {customer.intentLevel && INTENTS[customer.intentLevel] && (
                    <Tooltip title={INTENTS[customer.intentLevel].hint}>
                      <Tag className={`tag intent ${customer.intentLevel}`}>{customer.intentLevel} {INTENTS[customer.intentLevel].label}</Tag>
                    </Tooltip>
                  )}
                  <span>预算 <span className="mono range">{budgetText(customer.budgetMin, customer.budgetMax)}</span></span>
                  {customer.brandPref && <span>关注 <span className="range">{customer.brandPref}</span></span>}
                  <ColdMeter days={customer.inactiveDays} />
                  {customer.stale && <Tag className="tag imp stale">有新消息</Tag>}
                </div>
                {customer.profileSummary && <p className="profile-clip">{customer.profileSummary}</p>}
              </div>
            )}
          </>
        ) : (
          <>
            <div className="match-pick">
              <label className="filter">
                给哪台车找人
                <Select
                  showSearch aria-label="给哪台车找人" style={{ minWidth: 360 }} value={vehicleId ?? undefined}
                  options={vehicleOptions} disabled={demo && vehicles.length <= 1}
                  filterOption={(input, option) => (vehicleOptions.find((o) => o.value === option?.value)?.search ?? "").toLowerCase().includes(input.toLowerCase())}
                  onChange={(v) => setVehicleId(v)}
                  notFoundContent={vehicles.length ? "没有这样的车" : "车源里还没有在售的车"}
                />
              </label>
              {vehicles.length === 0 && (
                <Button size="small" onClick={() => go("vehicles")}>
                  去录车源
                </Button>
              )}
            </div>
            {vehicle && (
              <div className="match-subject">
                <div className="subject-line">
                  <b>{vehicle.title}</b>
                  <span className="mono range">{priceText(vehicle.price)}</span>
                  <span className="mono range">{mileageText(vehicle.mileage)}</span>
                  {vehicleFacts(vehicle).map((f) => (
                    <span key={f}>{f}</span>
                  ))}
                </div>
                {vehicle.highlights && <p className="profile-clip">{vehicle.highlights}</p>}
              </div>
            )}
          </>
        )}
      </section>

      {result && (
        <section className="card rise" style={stagger(3)}>
          <div className="match-head">
            <h3>{mode === "customer" ? "排在售的车" : "排分析过的客户"}</h3>
            <span className="muted">
              {result.semantic ? "标签打分，加了一层「意思上像不像」" : "只按标签打分。配了向量模型会多一层意思上的相近"}
            </span>
            {vehicleResult && (vehicleResult.unfit > 0 || vehicleResult.notBuying > 0 || vehicleResult.unanalyzed > 0) && (
              <span className="muted">
                没列的：
                {[
                  vehicleResult.unfit && `${fmtInt(vehicleResult.unfit)} 人预算、车型对不上`,
                  vehicleResult.notBuying && `${fmtInt(vehicleResult.notBuying)} 人说了不买`,
                  vehicleResult.unanalyzed && `${fmtInt(vehicleResult.unanalyzed)} 人还没分析`,
                ]
                  .filter(Boolean)
                  .join("，")}
              </span>
            )}
          </div>

          {loading && (
            <div className="pv-loading" aria-live="polite">
              <Spin size="small" />
              <span>正在排…</span>
            </div>
          )}
          {!loading && items.length === 0 ? (
            <p className="muted">
              {mode === "customer"
                ? forCustomer?.excluded.length ? "在售的车都和这个客户的预算、车型对不上，往下看没往上排的。" : "车源里还没有在售的车。"
                : vehicleResult && vehicleResult.unfit + vehicleResult.notBuying > 0
                  ? "没有列得出来的客户，看上面「没列的」。"
                  : "没有分析过的客户。"}
            </p>
          ) : loading ? null : (
            <ol className="match-list">
              {items.map((m, i) => (
                <li className="match-row" key={m.id}>
                  <span className="mono rank">{i + 1}</span>
                  <Score score={m.score} similarity={m.similarity} />
                  <div className="match-main">
                    {"title" in m ? (
                      <VehicleLine v={m} />
                    ) : (
                      <CustomerLine c={m} go={go} />
                    )}
                    <Reasons reasons={m.reasons} />
                  </div>
                  <div className="match-actions">
                    <Button
                      type="primary" ghost disabled={!desktop && !demo}
                      onClick={() =>
                        go("scripts", {
                          customer: String(mode === "customer" ? customerId : m.id),
                          vehicle: String(mode === "customer" ? m.id : vehicleId),
                          scene: "arrival",
                          auto: "1",
                        })
                      }
                    >
                      生成话术
                    </Button>
                  </div>
                </li>
              ))}
            </ol>
          )}

          {result.items.length > FIRST && (
            <Button type="link" className="more" onClick={() => setMore(!more)}>
              {more ? "只看前几个" : `再看几个（还有 ${fmtInt(result.items.length - FIRST)} 个）`}
            </Button>
          )}

          {mode === "customer" && forCustomer && forCustomer.excluded.length > 0 && (
            <Collapse
              ghost size="small" className="excluded"
              items={[{
                key: "excluded",
                label: `没往上排的 ${fmtInt(forCustomer.excluded.length)} 台`,
                children: (
                  <ul className="excluded-list">
                    {forCustomer.excluded.map((e) => (
                      <li key={e.id}>
                        <b>{e.title}</b>
                        <span className="muted">{e.reason}</span>
                      </li>
                    ))}
                  </ul>
                ),
              }]}
            />
          )}
        </section>
      )}
    </PageShell>
  );
}

function Score({ score, similarity }: { score: number; similarity: number | null }) {
  return (
    <div className="score" aria-label={`匹配分 ${score}`}>
      <span className="mono score-num">{score}</span>
      <span className="score-bar" aria-hidden>
        <i style={{ width: `${Math.max(0, Math.min(100, score))}%` }} />
      </span>
      {similarity !== null && <span className="score-sim">意思相近 {similarity.toFixed(2)}</span>}
    </div>
  );
}

function Reasons({ reasons }: { reasons: Reason[] }) {
  if (reasons.length === 0) return <p className="muted small">对得上客户说过的话的地方不多。</p>;
  return (
    <ul className="reasons">
      {reasons.map((r, i) => (
        <li key={i} data-sign={r.points > 0 ? "plus" : r.points < 0 ? "minus" : "zero"}>
          <span className="mono pts">{r.points > 0 ? `+${r.points}` : r.points}</span>
          <span className="why">{r.text}</span>
          {r.quote && <span className="quote">「{r.quote}」</span>}
        </li>
      ))}
    </ul>
  );
}

function VehicleLine({ v }: { v: VehicleMatches["items"][number] }) {
  return (
    <>
      <div className="match-title">
        <b>{v.title}</b>
        <span className="muted">{priceText(v.price)}</span>
        <span className="muted">{mileageText(v.mileage)}</span>
        {vehicleFacts(v).map((f) => (
          <span className="muted" key={f}>{f}</span>
        ))}
      </div>
      {v.highlights && <div className="muted small">{v.highlights}</div>}
    </>
  );
}

function CustomerLine({ c, go }: { c: CustomerMatches["items"][number]; go: Go }) {
  return (
    <>
      <div className="match-title">
        <button type="button" className="row-open" onClick={() => go("customers", { customer: String(c.id) })} title="去客户库看这个人的画像和聊天记录">
          {c.name}
        </button>
        {c.intentLevel && INTENTS[c.intentLevel] && <Tag className={`tag intent ${c.intentLevel}`}>{c.intentLevel} {INTENTS[c.intentLevel].label}</Tag>}
        <span className="muted">预算 <span className="mono">{budgetText(c.budgetMin, c.budgetMax)}</span></span>
        {c.brandPref && <span className="muted">{c.brandPref}</span>}
        <ColdMeter days={c.inactiveDays} />
      </div>
      {c.profileSummary && <div className="profile-clip">{c.profileSummary}</div>}
    </>
  );
}
