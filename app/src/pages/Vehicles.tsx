import { useEffect, useMemo, useState } from "react";
import { Alert, Button, Empty, Input, Popconfirm, Segmented, Tag, Tooltip, message } from "antd";
import PageShell, { stagger } from "../components/PageShell";
import type { Go } from "../Shell";
import {
  deleteVehicle, inDesktop, listVehicles, setVehicleStatus, toEngineError, vehicleFields,
} from "../lib/api";
import { demoSheet, demoVehicles } from "../lib/demo";
import { fmtInt } from "../lib/format";
import { VEHICLE_FIELDS, mileageText, priceText, vehicleFacts } from "../lib/labels";
import type { Vehicle, VehicleField } from "../lib/types";
import VehicleForm from "./vehicles/VehicleForm";
import ImportWizard from "./vehicles/ImportWizard";
import PasteModal from "./vehicles/PasteModal";

type Status = "active" | "sold";

/** 浏览器没连上 Rust 时用的字段表。连上了以 Rust 那边为准 */
const FALLBACK_FIELDS: VehicleField[] = VEHICLE_FIELDS;

/** 车源页：在售的车一车一卡，录入、导入表格、粘贴一段话三条路都能进 */
export default function Vehicles({ active, onGo }: { active: boolean; onGo: Go }) {
  const desktop = inDesktop();
  const demo = !desktop && location.hash.startsWith("#demo");
  const scenario = demo ? (location.hash.split("/")[2] ?? "") : "";
  const [notify, context] = message.useMessage();

  const [rows, setRows] = useState<Vehicle[]>(() => (demo ? demoVehicles() : []));
  const [loaded, setLoaded] = useState(demo);
  const [blocked, setBlocked] = useState<string | null>(null);
  const [fields, setFields] = useState<VehicleField[]>(FALLBACK_FIELDS);
  const [status, setStatus] = useState<Status>("active");
  const [keyword, setKeyword] = useState("");
  // 录入表单：editing 是 null 表示关着；里面的 id 为 null 是新添
  const [editing, setEditing] = useState<{ id: number | null; vehicle: Vehicle | null } | null>(() =>
    scenario === "form" ? { id: null, vehicle: null } : scenario === "edit" ? { id: 1, vehicle: demoVehicles()[0] } : null,
  );
  const [wizard, setWizard] = useState(scenario === "import");
  const [pasting, setPasting] = useState(scenario === "paste");

  function refresh() {
    listVehicles()
      .then((list) => {
        setRows(list);
        setBlocked(null);
        setLoaded(true);
      })
      .catch((e) => setBlocked(toEngineError(e).message));
  }

  // 这一块是一直挂着的，每次切到它都重新读一遍车源
  useEffect(() => {
    if (!active || !desktop) return;
    refresh();
    vehicleFields().then(setFields).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, desktop]);

  const activeCars = rows.filter((r) => r.status === "active");
  const soldCars = rows.filter((r) => r.status === "sold");
  const noPrice = activeCars.filter((r) => r.price === null).length;
  const noMileage = activeCars.filter((r) => r.mileage === null).length;

  const shown = useMemo(() => {
    const kw = keyword.trim().toLowerCase();
    const pool = status === "active" ? activeCars : soldCars;
    if (!kw) return pool;
    return pool.filter((v) =>
      [v.title, v.brand, v.model, v.highlights, v.description, String(v.year ?? ""), v.color, v.licenseCity]
        .join("\n")
        .toLowerCase()
        .includes(kw),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rows, status, keyword]);

  async function toggle(v: Vehicle) {
    try {
      const updated = await setVehicleStatus(v.id, v.status === "sold" ? "active" : "sold");
      setRows((prev) => prev.map((r) => (r.id === v.id ? updated : r)));
      notify.success(updated.status === "sold" ? "标成已售了。匹配的时候不再拿它去对人" : "改回在售了");
    } catch (e) {
      notify.error(toEngineError(e).message);
    }
  }

  async function remove(v: Vehicle) {
    try {
      await deleteVehicle(v.id);
      setRows((prev) => prev.filter((r) => r.id !== v.id));
      notify.success("删掉了");
    } catch (e) {
      notify.error(toEngineError(e).message);
    }
  }

  return (
    <PageShell
      title="车源"
      lede="把在售的车录进来，匹配的时候用它去对人。车单没有固定格式：表格、一段话、手填都行，程序自己认。"
      aside={
        <>
          <Button onClick={() => setPasting(true)} disabled={!desktop && !demo}>
            粘贴一段话
          </Button>
          <Button onClick={() => setWizard(true)} disabled={!desktop && !demo}>
            导入表格
          </Button>
          <Button type="primary" onClick={() => setEditing({ id: null, vehicle: null })}>
            手动录入
          </Button>
        </>
      }
    >
      {context}
      {!desktop && (
        <Alert className="rise" style={stagger(1)} type="info" showIcon message="这是在浏览器里打开的界面预览，车源里是虚构数据。" />
      )}
      {desktop && blocked && (
        <Alert
          className="rise" style={stagger(1)} type="error" showIcon
          message="车源读不出来"
          description={<div className="err">{blocked}</div>}
        />
      )}

      {loaded && (
        <>
          <section className="stats four rise" style={stagger(2)}>
            <Stat label="在售" value={activeCars.length} note="匹配时拿这些去对人" />
            <Stat label="已售" value={soldCars.length} note="留着不删，以后看哪些好卖" />
            <Stat label="价格没填" value={noPrice} note={noPrice ? "没法和客户预算比，排不到前面" : "都填了"} />
            <Stat label="里程没填" value={noMileage} note={noMileage ? "客户对里程有要求时对不上" : "都填了"} />
          </section>

          <section className="card rise" style={stagger(3)}>
            <div className="toolbar">
              <Segmented
                value={status}
                onChange={(v) => setStatus(v as Status)}
                options={[
                  { value: "active", label: <>在售 <span className="mono cnt">{fmtInt(activeCars.length)}</span></> },
                  { value: "sold", label: <>已售 <span className="mono cnt">{fmtInt(soldCars.length)}</span></> },
                ]}
              />
              <Input
                allowClear
                placeholder="搜车型、品牌、卖点"
                value={keyword}
                onChange={(e) => setKeyword(e.target.value)}
                style={{ width: 240 }}
                aria-label="搜车源"
              />
              <span className="toolbar-note">{status === "active" ? "点车名可以改" : "卖掉的改回在售，又会拿去对人"}</span>
            </div>

            {shown.length === 0 ? (
              <Empty
                image={Empty.PRESENTED_IMAGE_SIMPLE}
                description={
                  rows.length === 0
                    ? "车源还是空的。右上角「手动录入」添一台，或者把车商发的车单粘进来。"
                    : status === "active"
                      ? "没有在售的车了"
                      : "没有已售的车"
                }
              />
            ) : (
              <div className="vehicle-grid">
                {shown.map((v) => (
                  <article className={`vehicle-card${v.price === null ? " gap" : ""}`} key={v.id}>
                    <div className="vehicle-head">
                      <h4>
                        <button
                          type="button" className="row-open" title="修改这台车"
                          onClick={() => setEditing({ id: v.id, vehicle: v })}
                        >
                          {v.title}
                        </button>
                      </h4>
                      {v.status === "sold" && <Tag className="tag none">已售</Tag>}
                    </div>
                    <div className={`vehicle-price mono${v.price === null ? " missing" : ""}`}>{priceText(v.price)}</div>
                    <div className="vehicle-facts">
                      <span className="mono">{mileageText(v.mileage)}</span>
                      {vehicleFacts(v).map((f) => (
                        <span key={f}>{f}</span>
                      ))}
                    </div>
                    {v.highlights && <div className="vehicle-highlights">{v.highlights}</div>}
                    {v.description && (
                      <Tooltip title={v.description} placement="topLeft">
                        <div className="profile-clip">{v.description}</div>
                      </Tooltip>
                    )}
                    <div className="vehicle-actions">
                      <Tooltip title={v.status === "sold" ? "已售的车不找人" : "去匹配中心，看哪些客户最适合这台车"}>
                        <Button
                          size="small" type="link" disabled={v.status === "sold"}
                          onClick={() => onGo("match", { vehicle: String(v.id) })}
                        >
                          找客户
                        </Button>
                      </Tooltip>
                      <Button size="small" type="link" onClick={() => setEditing({ id: v.id, vehicle: v })}>
                        修改
                      </Button>
                      <Popconfirm
                        title={v.status === "sold" ? "改回在售？" : "标成已售？"}
                        description={v.status === "sold" ? "匹配时又会拿它去对人" : "匹配时不再拿它去对人，车还留着"}
                        onConfirm={() => toggle(v)}
                      >
                        <Button size="small" type="link">
                          {v.status === "sold" ? "改回在售" : "标为已售"}
                        </Button>
                      </Popconfirm>
                      <Popconfirm title="删除这台车？" description="删了就没了，想清楚" onConfirm={() => remove(v)}>
                        <Button size="small" type="link" danger>
                          删除
                        </Button>
                      </Popconfirm>
                    </div>
                  </article>
                ))}
              </div>
            )}
          </section>
        </>
      )}

      <VehicleForm
        open={editing !== null}
        fields={fields}
        vehicle={editing?.vehicle ?? null}
        onClose={() => setEditing(null)}
        onSaved={(saved) => {
          setEditing(null);
          setRows((prev) => (prev.some((r) => r.id === saved.id) ? prev.map((r) => (r.id === saved.id ? saved : r)) : [saved, ...prev]));
          notify.success(editing?.id === null ? "加进车源了" : "存好了");
        }}
      />
      <ImportWizard
        open={wizard}
        fields={fields}
        demoData={demo && scenario === "import" ? demoSheet() : null}
        onClose={() => setWizard(false)}
        onImported={() => {
          setWizard(false);
          if (desktop) refresh();
        }}
      />
      <PasteModal
        open={pasting}
        onClose={() => setPasting(false)}
        onGo={onGo}
        onAdded={({ added, duplicates }) => {
          if (desktop) refresh();
          notify.success(
            `加进去 ${fmtInt(added)} 台${duplicates ? `，${fmtInt(duplicates)} 台和库里重复没加` : ""}。点车名能改。`,
          );
        }}
      />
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
