import { useEffect, useState } from "react";
import { Alert, AutoComplete, Button, Input, InputNumber, Modal, Segmented } from "antd";
import { inDesktop, recognizeVehicle, saveVehicle, toEngineError } from "../../lib/api";
import { BODY_TYPES, FIELD_NOTES, TRANSMISSIONS } from "../../lib/labels";
import type { Vehicle, VehicleField, VehicleInput } from "../../lib/types";

const EMPTY: VehicleInput = {
  title: "", brand: "", model: "", year: null, mileage: null, price: null, bodyType: "", transmission: "",
  displacement: null, color: "", licenseCity: "", highlights: "", description: "", status: "active",
};

/** 库里的一台车 → 表单里的内容 */
const toInput = (v: Vehicle): VehicleInput => {
  const { id: _id, createdAt: _c, updatedAt: _u, ...input } = v;
  return input;
};

/** 数字项的单位。和 Rust 那边约定的单位一致：价格是万，里程是公里 */
const UNITS: Record<string, string> = { mileage: "公里", price: "万", displacement: "升" };

/**
 * 录入一台车。最上面可以先写一句话（「19年卡罗拉 1.2T 白 6万公里 7.5万」），
 * 程序自己认成各项，不对的再改。也能一项一项手填。
 */
export default function VehicleForm({
  open, fields, vehicle, onClose, onSaved,
}: {
  open: boolean;
  fields: VehicleField[];
  /** 改的是哪台车。null 是新添 */
  vehicle: Vehicle | null;
  onClose: () => void;
  onSaved: (saved: Vehicle) => void;
}) {
  const desktop = inDesktop();
  const [form, setForm] = useState<VehicleInput>(EMPTY);
  const [line, setLine] = useState("");
  const [recognizing, setRecognizing] = useState(false);
  const [recognized, setRecognized] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // 每次打开都从那台车重新开始
  useEffect(() => {
    if (open) {
      setForm(vehicle ? toInput(vehicle) : EMPTY);
      setLine("");
      setRecognized(false);
      setError(null);
      setSaving(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, vehicle?.id]);

  const set = <K extends keyof VehicleInput>(key: K, value: VehicleInput[K]) =>
    setForm((prev) => ({ ...prev, [key]: value }));

  /** 一句话 → 各项。认出来的直接盖到表单上，标题就是这句话 */
  async function recognize() {
    const text = line.trim();
    if (!text) return;
    setRecognizing(true);
    setError(null);
    try {
      const parsed = await recognizeVehicle(text);
      // 之前手填的卖点、描述留着，其余用认出来的
      setForm((prev) => ({
        ...EMPTY, ...parsed,
        description: prev.description || parsed.description,
        highlights: prev.highlights || parsed.highlights,
      }));
      setLine("");
      setRecognized(true);
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setRecognizing(false);
    }
  }

  async function save() {
    setSaving(true);
    setError(null);
    try {
      onSaved(await saveVehicle(vehicle?.id ?? null, form));
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setSaving(false);
    }
  }

  const control = (name: string) => {
    if (name === "title") {
      return (
        <Input
          value={form.title} placeholder="不填的话，程序用下面认出来的拼一个" aria-label="标题"
          onChange={(e) => set("title", e.target.value)}
        />
      );
    }
    if (name === "bodyType" || name === "transmission") {
      const options = (name === "bodyType" ? BODY_TYPES : TRANSMISSIONS).map((o) => ({ value: o }));
      const key = name as "bodyType" | "transmission";
      return (
        <AutoComplete
          value={form[key]} options={options} aria-label={labelOf(name)} placeholder={FIELD_NOTES[name]}
          filterOption={(input, option) => String(option?.value ?? "").toLowerCase().includes(input.toLowerCase())}
          onChange={(v) => set(key, String(v))}
        />
      );
    }
    if (name === "highlights" || name === "description") {
      const key = name as "highlights" | "description";
      return (
        <Input.TextArea
          value={form[key]} autoSize={{ minRows: 2, maxRows: 5 }} aria-label={labelOf(name)} placeholder={FIELD_NOTES[name]}
          onChange={(e) => set(key, e.target.value)}
        />
      );
    }
    if (name in UNITS) {
      const key = name as "mileage" | "price" | "displacement";
      const numeric = name === "price" || name === "displacement";
      return (
        <InputNumber
          min={0} step={numeric ? 0.1 : 1} precision={numeric ? undefined : 0} value={form[key]} style={{ width: "100%" }}
          addonAfter={UNITS[name]} aria-label={labelOf(name)} placeholder={FIELD_NOTES[name]}
          onChange={(v) => set(key, v)}
        />
      );
    }
    if (name === "year") {
      return (
        <InputNumber
          min={1990} max={2100} precision={0} value={form.year} style={{ width: "100%" }} aria-label="年款"
          placeholder="2019" onChange={(v) => set("year", v)}
        />
      );
    }
    const key = name as "brand" | "model" | "color" | "licenseCity";
    return (
      <Input value={form[key]} aria-label={labelOf(name)} placeholder={FIELD_NOTES[name]} onChange={(e) => set(key, e.target.value)} />
    );
  };

  const labelOf = (name: string) => fields.find((f) => f[0] === name)?.[1] ?? name;
  const wide = new Set(["title", "highlights", "description"]);

  return (
    <Modal
      open={open}
      title={vehicle ? "修改这台车" : "录入一台车"}
      width={760}
      styles={{ body: { maxHeight: "calc(100vh - 210px)", overflowY: "auto", paddingRight: 4 } }}
      okText={vehicle ? "保存" : "加进车源"}
      cancelText="取消"
      confirmLoading={saving}
      onOk={save}
      onCancel={onClose}
      destroyOnHidden
    >
      <div className="quick-line">
        <Input
          value={line}
          aria-label="一句话"
          placeholder="先写一句话也行：19年卡罗拉 1.2T 白 6万公里 7.5万"
          disabled={!desktop}
          onPressEnter={recognize}
          onChange={(e) => setLine(e.target.value)}
        />
        <Button loading={recognizing} disabled={!desktop || !line.trim()} onClick={recognize}>
          认一下
        </Button>
      </div>
      {recognized && <p className="form-note">认出来的填在下面了，看一眼，不对的直接改。</p>}
      {!desktop && <p className="form-note">这是浏览器里的预览，填了也存不了。真的要录，在桌面程序里。</p>}
      {error && <Alert type="error" showIcon className="card-alert" message={error} />}
      <div className="form-grid vehicle-form">
        {fields.map(([name, label]) => (
          <label key={name} className={wide.has(name) ? "span2" : undefined}>
            {label}
            {control(name)}
          </label>
        ))}
        <label className="span2">
          状态
          <Segmented
            value={form.status === "sold" ? "sold" : "active"}
            onChange={(v) => set("status", String(v))}
            options={[
              { value: "active", label: "在售" },
              { value: "sold", label: "已售" },
            ]}
          />
        </label>
      </div>
    </Modal>
  );
}
