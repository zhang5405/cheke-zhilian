import { useEffect, useState } from "react";
import { Alert, Button, InputNumber, Modal, Select, Table, Tag } from "antd";
import type { ColumnsType } from "antd/es/table";
import {
  importVehicles, inDesktop, pickSpreadsheet, previewVehicleRows, readVehicleSheet, toEngineError,
} from "../../lib/api";
import { demoParsedRows } from "../../lib/demo";
import { fmtInt } from "../../lib/format";
import { mileageText, priceText, vehicleFacts } from "../../lib/labels";
import type { ImportResult, SheetPreview, VehicleField, VehicleInput } from "../../lib/types";

type Step = "pick" | "map" | "done";

/** 记法里只留对上了列的 */
const clean = (mapping: Record<string, number>) => Object.fromEntries(Object.entries(mapping).filter(([, i]) => i >= 0));

/**
 * 从表格导入车源。车单没有固定格式，所以让用户指「哪一列对哪一项」。
 * 上次导过表头一样的表，那次的记法自动带回来；指完下面马上试读几行，看认得对不对。
 */
export default function ImportWizard({
  open, fields, demoData, onClose, onImported,
}: {
  open: boolean;
  fields: VehicleField[];
  /** 浏览器预览时假装读到了一张表 */
  demoData: SheetPreview | null;
  onClose: () => void;
  onImported: () => void;
}) {
  const desktop = inDesktop();
  const [step, setStep] = useState<Step>("pick");
  const [path, setPath] = useState("");
  const [sheet, setSheet] = useState<SheetPreview | null>(null);
  const [sheetName, setSheetName] = useState<string | null>(null);
  const [headerRow, setHeaderRow] = useState(0);
  const [mapping, setMapping] = useState<Record<string, number>>({});
  const [parsed, setParsed] = useState<VehicleInput[] | null>(null);
  const [result, setResult] = useState<ImportResult | null>(null);
  const [busy, setBusy] = useState<"read" | "import" | null>(null);
  const [error, setError] = useState<string | null>(null);

  // 每次打开从头来
  useEffect(() => {
    if (!open) return;
    setError(null);
    setResult(null);
    if (demoData) {
      setSheet(demoData);
      setSheetName(demoData.sheet);
      setHeaderRow(0);
      setMapping(clean(demoData.guess));
      setParsed(demoParsedRows());
      setStep("map");
    } else {
      setStep("pick");
      setSheet(null);
      setParsed(null);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  async function load(file: string, name: string | null, row: number) {
    setBusy("read");
    setError(null);
    try {
      const preview = await readVehicleSheet(file, name, row);
      setSheet(preview);
      setSheetName(preview.sheet);
      setHeaderRow(row);
      // 上次导过同样的表头就用上次的记法，没有就按表头的字猜
      setMapping(clean(preview.remembered ?? preview.guess));
      setStep("map");
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(null);
    }
  }

  async function pick() {
    try {
      const picked = await pickSpreadsheet();
      if (!picked) return;
      setPath(picked);
      await load(picked, null, 0);
    } catch (e) {
      setError(toEngineError(e).message);
    }
  }

  // 记法一变就试读几行，让人看到认出来是什么。停一下手再读，别每点一下都读一遍整张表
  useEffect(() => {
    if (!open || step !== "map" || !sheet) return;
    if (demoData) {
      setParsed(demoParsedRows());
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      previewVehicleRows({ filePath: path, sheet: sheetName, headerRow, mapping })
        .then((rows) => alive && setParsed(rows))
        .catch((e) => alive && setError(toEngineError(e).message));
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, step, path, sheetName, headerRow, mapping]);

  async function run() {
    setBusy("import");
    setError(null);
    try {
      if (demoData) {
        setResult({ added: demoParsedRows().length, duplicates: 0, skipped: [] });
      } else {
        setResult(await importVehicles({ filePath: path, sheet: sheetName, headerRow, mapping }));
      }
      setStep("done");
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(null);
    }
  }

  const rowCount = sheet ? Math.max(0, sheet.totalRows - headerRow - 1) : 0;
  const sample = (column: number | undefined) =>
    column === undefined ? "" : (sheet?.rows.slice(0, 3).map((r) => r[column]?.trim() || "空").join("  /  ") ?? "");

  const mappingColumns: ColumnsType<VehicleField> = [
    { title: "这一项", key: "field", width: 150, render: (_, [, label]) => label },
    {
      title: "对表格里的哪一列", key: "column", width: 300,
      render: (_, [name]) => (
        <Select
          allowClear
          showSearch={false}
          aria-label={`${labelOf(name)}对哪一列`}
          style={{ width: "100%" }}
          value={mapping[name] ?? undefined}
          options={sheet?.headers.map((h, i) => ({ value: i, label: h })) ?? []}
          onChange={(v) =>
            setMapping((prev) => {
              // 一列只对一项：别的地方已经用了这一列的，撤掉
              const next = Object.fromEntries(Object.entries(prev).filter(([k, i]) => k === name || i !== v));
              return v === undefined ? clean(next) : { ...next, [name]: v };
            })
          }
        />
      ),
    },
    {
      title: "这一列前几行长这样", key: "sample",
      render: (_, [name]) => <span className="muted mono sample">{sample(mapping[name])}</span>,
    },
  ];

  const labelOf = (name: string) => fields.find((f) => f[0] === name)?.[1] ?? name;

  const previewColumns: ColumnsType<VehicleInput> = [
    { title: "标题", dataIndex: "title", key: "title", render: (t: string, r) => t || `${r.brand} ${r.model}`.trim() || "—" },
    { title: "品牌 / 车型", key: "bm", width: 150, render: (_, r) => `${r.brand}${r.model ? ` ${r.model}` : ""}` || "—" },
    { title: "价格", key: "price", width: 90, align: "right", render: (_, r) => <span className="mono">{priceText(r.price)}</span> },
    { title: "里程", key: "mileage", width: 110, align: "right", render: (_, r) => <span className="mono">{mileageText(r.mileage)}</span> },
    { title: "其它", key: "facts", render: (_, r) => vehicleFacts(r).join(" · ") || <span className="muted">—</span> },
  ];

  return (
    <Modal
      open={open}
      width={900}
      styles={{ body: { maxHeight: "calc(100vh - 210px)", overflowY: "auto", paddingRight: 4 } }}
      title={step === "pick" ? "导入表格" : step === "map" ? "指一下哪一列对哪一项" : "导进去了"}
      onCancel={onClose}
      footer={
        step === "pick" ? (
          <Button onClick={onClose}>取消</Button>
        ) : step === "map" ? (
          <>
            <Button onClick={() => setStep("pick")}>换一个文件</Button>
            <Button onClick={() => setMapping(clean(sheet?.guess ?? {}))}>按表头自动对</Button>
            <Button
              type="primary" aria-label="导入这些行" loading={busy === "import"}
              disabled={busy !== null || !sheet || Object.keys(mapping).length === 0} onClick={run}
            >
              导入这 {fmtInt(rowCount)} 行
            </Button>
          </>
        ) : (
          <Button type="primary" onClick={onImported}>知道了</Button>
        )
      }
    >
      {error && (
        <Alert
          type="error" showIcon className="card-alert" message={error}
          action={step === "pick" ? <Button size="small" onClick={() => setError(null)}>关闭</Button> : undefined}
        />
      )}

      {step === "pick" && (
        <div className="wizard-pick">
          <p>
            支持 Excel（.xlsx、.xls）和 CSV。表头在哪一行、哪一列是什么，下一步指一下就行；
            下次表头一样的表会自动对上。
          </p>
          <Button type="primary" size="large" loading={busy === "read"} disabled={!desktop} onClick={pick}>
            选择表格
          </Button>
          {!desktop && <p className="form-note">这是浏览器里的预览，选不了文件。想看后面几步长什么样，打开 <span className="mono">#demo/vehicles/import</span>。</p>}
        </div>
      )}

      {step === "map" && sheet && (
        <div className="wizard-map">
          <div className="wizard-meta">
            <span className="mono file-name" title={path}>{sheet.fileName}</span>
            {sheet.sheets.length > 1 && (
              <label className="filter">
                工作表
                <Select
                  aria-label="工作表" style={{ minWidth: 160 }} value={sheetName}
                  options={sheet.sheets.map((s) => ({ value: s }))}
                  onChange={(v) => !demoData && void load(path, v, headerRow)}
                  disabled={!!demoData || busy !== null}
                />
              </label>
            )}
            <label className="filter">
              表头在第
              <InputNumber
                aria-label="表头在第几行" min={1} max={Math.max(1, sheet.totalRows)} precision={0}
                value={headerRow + 1} disabled={busy !== null}
                onChange={(v) => !demoData && sheet && v !== null && void load(path, sheetName, v - 1)}
              />
              行
            </label>
            <span className="muted">连表头一共 {fmtInt(sheet.totalRows)} 行{sheet.remembered ? " · 上次导过这样的表，记法已经带回来" : ""}</span>
            {busy === "read" && <Tag className="tag none">正在读…</Tag>}
          </div>

          <p className="form-note">至少对上一项。一般把「标题」「价格」「里程」对上就够了，别的项程序会从标题里自己认。</p>
          <div className="wizard-cols">
            <Table<VehicleField>
              size="small" rowKey={([name]) => name} pagination={false}
              columns={mappingColumns} dataSource={fields} loading={busy === "read"}
            />
            <div className="wizard-preview">
              <div className="block-head">
                <h4>试读出来的样子</h4>
                <span className="muted">前 {parsed?.length ?? 0} 行。数字和单位认错了，回去改上面</span>
              </div>
              <Table<VehicleInput>
                size="small" rowKey={(r) => r.title} pagination={false}
                columns={previewColumns} dataSource={(parsed ?? []).slice(0, 8)}
                loading={!demoData && parsed === null}
                locale={{ emptyText: "还没有对上任何一列" }}
              />
            </div>
          </div>
        </div>
      )}

      {step === "done" && result && (
        <div className="import-result">
          <dl className="result-facts">
            <div>
              <dt>加进车源</dt>
              <dd className="mono">{fmtInt(result.added)}</dd>
            </div>
            <div>
              <dt>和库里重复</dt>
              <dd className="mono">{fmtInt(result.duplicates)}</dd>
            </div>
            <div>
              <dt>没认出来</dt>
              <dd className="mono">{fmtInt(result.skipped.length)}</dd>
            </div>
          </dl>
          <p className="result-note">
            {result.added > 0
              ? "这些车已经在「车源」里了，点车名能改。价格、里程没认出来的，卡片上会提醒。"
              : "这次没有新的车加进去。"}
            {!demoData && "记法存下来了，下次表头一样的表自动对上。"}
          </p>
          {result.skipped.length > 0 && (
            <Alert
              type="warning" showIcon className="result-alert"
              message="这些行没认出来，没有导"
              description={
                <ul className="fail-list">
                  {result.skipped.slice(0, 30).map((s) => (
                    <li key={s.row}>
                      第 {s.row} 行：{s.reason}
                      <span className="muted">（{s.preview}）</span>
                    </li>
                  ))}
                </ul>
              }
            />
          )}
        </div>
      )}
    </Modal>
  );
}
