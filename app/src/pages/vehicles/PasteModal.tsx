import { useEffect, useState } from "react";
import { Alert, Button, Input, Modal, Table } from "antd";
import type { ColumnsType } from "antd/es/table";
import { addVehicles, parseVehicleText, toEngineError } from "../../lib/api";
import { fmtInt } from "../../lib/format";
import { mileageText, priceText, vehicleFacts } from "../../lib/labels";
import type { Added, VehicleInput } from "../../lib/types";
import type { Go } from "../../Shell";

const EXAMPLE = "19年卡罗拉 1.2T 白 6万公里 7.5万\n2020款凯美瑞 2.0G 豪华版，4万公里，白色，一手车，9万，可分期\n哈弗H6 2021年 5.6万公里 白 7.8万";

/** 粘贴一段话：车商发的车单、朋友圈文案，没有固定格式。让模型认成几台车，看一眼再加进车源 */
export default function PasteModal({
  open, onClose, onGo, onAdded,
}: {
  open: boolean;
  onClose: () => void;
  onGo: Go;
  /** 加进去了几台、重复几台。车源页拿去报一声 */
  onAdded: (result: Added) => void;
}) {
  const [text, setText] = useState("");
  const [parsed, setParsed] = useState<VehicleInput[] | null>(null);
  const [checked, setChecked] = useState<number[]>([]);
  const [busy, setBusy] = useState<"parse" | "add" | null>(null);
  const [error, setError] = useState<{ message: string; needSettings: boolean } | null>(null);

  useEffect(() => {
    if (open) {
      setParsed(null);
      setChecked([]);
      setError(null);
      setBusy(null);
    }
  }, [open]);

  async function parse() {
    if (!text.trim()) return;
    setBusy("parse");
    setError(null);
    setParsed(null);
    try {
      const list = await parseVehicleText(text);
      setParsed(list);
      setChecked(list.map((_, i) => i));
      if (list.length === 0) setError({ message: "这段话里没认出车来。一行一台、把品牌车型和价格写清楚再试。", needSettings: false });
    } catch (e) {
      const err = toEngineError(e);
      setError({ message: err.message, needSettings: err.code === "MODEL_NOT_CONFIGURED" });
    } finally {
      setBusy(null);
    }
  }

  async function add() {
    if (!parsed) return;
    setBusy("add");
    setError(null);
    try {
      const picked = parsed.filter((_, i) => checked.includes(i));
      onAdded(await addVehicles(picked));
      onClose();
    } catch (e) {
      setError({ message: toEngineError(e).message, needSettings: false });
      setBusy(null);
    }
  }

  const columns: ColumnsType<VehicleInput> = [
    { title: "标题", dataIndex: "title", key: "title", render: (t: string, r) => t || `${r.brand} ${r.model}`.trim() || "—" },
    { title: "价格", key: "price", width: 90, align: "right", render: (_, r) => <span className="mono">{priceText(r.price)}</span> },
    { title: "里程", key: "mileage", width: 110, align: "right", render: (_, r) => <span className="mono">{mileageText(r.mileage)}</span> },
    { title: "其它", key: "facts", render: (_, r) => vehicleFacts(r).join(" · ") || <span className="muted">—</span> },
  ];

  return (
    <Modal
      open={open}
      width={760}
      styles={{ body: { maxHeight: "calc(100vh - 210px)", overflowY: "auto", paddingRight: 4 } }}
      title="粘贴一段话，认成车源"
      onCancel={onClose}
      okText={parsed ? `把选中的 ${checked.length} 台加进车源` : "让模型认一下"}
      okButtonProps={{ disabled: parsed ? checked.length === 0 : !text.trim(), loading: busy !== null, "aria-label": "把选中的加进车源" }}
      onOk={parsed ? add : parse}
      cancelText="取消"
    >
      <Input.TextArea
        aria-label="车单文字"
        value={text}
        onChange={(e) => setText(e.target.value)}
        autoSize={{ minRows: parsed ? 3 : 7, maxRows: 10 }}
        placeholder={`一行一台、一段一台都行，格式随意。比如：\n${EXAMPLE}`}
        disabled={!!parsed || busy !== null}
      />
      {!parsed && (
        <p className="form-note">
          这段话会发给模型（用的是「设置」里「画像标签抽取」配的那套）。认出来先给你看一眼，点了才加进车源。
        </p>
      )}
      {error && (
        <Alert
          type="error" showIcon className="card-alert" message={error.message}
          action={error.needSettings ? <Button size="small" type="primary" onClick={() => onGo("settings")}>去设置</Button> : undefined}
        />
      )}
      {parsed && (
        <>
          <div className="block-head">
            <h4>认出了 {fmtInt(parsed.length)} 台</h4>
            <Button size="small" type="link" disabled={busy !== null} onClick={() => setParsed(null)}>
              重新粘贴
            </Button>
          </div>
          <Table<VehicleInput>
            size="small" rowKey={(_, index) => index ?? 0} pagination={false}
            columns={columns} dataSource={parsed} loading={busy === "add"}
            rowSelection={{
              selectedRowKeys: checked,
              onChange: (keys) => setChecked(keys.map(Number)),
              getCheckboxProps: () => ({ "aria-label": "选中这台车" }),
            }}
          />
          <p className="result-note">加进去以后点车名还能改。认错了的直接把勾去掉。</p>
        </>
      )}
    </Modal>
  );
}
