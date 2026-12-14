import { useState, type FormEvent } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { CalendarDays, Check, Plus, X } from "lucide-react";
import { useAppSettings } from "@/context/AppSettingsContext";
import {
  anniversary, modelConflict, presets, previousDay, type Brand, type Subscription,
} from "@/lib/subscriptions";
import { BrandIcon } from "./Brand";

interface Props {
  initial?: Subscription;
  today: string;
  plans: Subscription[];
  history: string[];
  busy: boolean;
  error: string;
  onClose: () => void;
  onSave: (plans: Subscription[], id: string) => void;
}

function splitRules(text: string) {
  return [...new Set(text.split(/[\s,，;；]+/).map(s => s.trim().toLowerCase()).filter(Boolean))];
}

const options = [...Object.keys(presets), "custom"] as Brand[];

export function SubscriptionEditor({ initial, today, plans, history, busy, error, onClose, onSave }: Props) {
  const { settings } = useAppSettings();
  const [brand, setBrand] = useState<Brand>(initial?.brand ?? "gpt");
  const [vendor, setVendor] = useState(initial?.vendor ?? "");
  const [name, setName] = useState(initial?.name ?? "");
  const [start, setStart] = useState(initial?.start ?? today);
  const [months, setMonths] = useState(String(initial?.months ?? 1));
  const [currency, setCurrency] = useState(initial?.currency ?? settings.currency);
  const [fee, setFee] = useState(initial?.amountCents == null ? "" : String(initial.amountCents / 100));
  const [selected, setSelected] = useState(initial?.models ?? []);
  const [prefixes, setPrefixes] = useState(initial?.prefixes.join(", ") ?? "");
  const [extra, setExtra] = useState("");
  const [query, setQuery] = useState("");
  const [validation, setValidation] = useState("");
  const count = Number(months);
  const valid = start.length === 10 && start >= "1900-01-01" && count > 0 && Number.isInteger(count)
    && count + Number(start.slice(0, 4)) * 12 + Number(start.slice(5, 7)) < 120000;
  const label = brand === "custom" ? vendor.trim() : presets[brand].label;
  const amount = fee.trim() === "" ? null : Math.round(Number(fee) * 100);
  const matched = [...new Set([...selected, ...history])].filter(m => m.toLowerCase().includes(query.trim().toLowerCase()));

  function submit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    if (!valid) return setValidation("请填写有效的开始日期和订阅月数");
    if (!label) return setValidation("请填写供应商名称");
    if (amount != null && (!Number.isSafeInteger(amount) || amount < 0)) return setValidation("请检查实付金额");
    const plan: Subscription = {
      id: initial?.id ?? crypto.randomUUID(),
      brand, name: name.trim() || label, vendor: brand === "custom" ? label : "",
      start, months: count, amountCents: amount, currency,
      models: brand === "custom" ? [...new Set([...selected, ...splitRules(extra)])] : [],
      prefixes: brand === "custom" ? splitRules(prefixes).map(p => p.replace(/\*+$/, "")) : [],
    };
    const problem = modelConflict(plan, plans, history);
    if (problem) return setValidation(problem);
    setValidation("");
    onSave(initial ? plans.map(p => p.id === plan.id ? plan : p) : [plan, ...plans], plan.id);
  }

  return (
    <Dialog.Root open onOpenChange={open => { if (!open && !busy) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="desk-scrim" />
        <Dialog.Content className="subscription-modal animate-surface-in" aria-describedby="subscription-hint">
          <div className="desk-between editor-head">
            <Dialog.Title>{initial ? "编辑订阅" : "添加订阅"}</Dialog.Title>
            <Dialog.Close className="desk-icon" disabled={busy} aria-label="关闭"><X /></Dialog.Close>
          </div>
          <form onSubmit={submit} onChange={() => setValidation("")}>
            <div className="editor-scroll">
            <fieldset disabled={busy} className="editor-body">
              <div>
                <div className="field-label">供应商</div>
                <div className="brand-choices" role="group" aria-label="供应商">
                  {options.map(key =>
                    <button key={key} type="button" aria-pressed={brand === key} onClick={() => {
                      setBrand(key);
                      setValidation("");
                    }}>
                      {key === "custom" ? <Plus /> : <BrandIcon brand={key} />}
                      {key === "custom" ? "自定义" : presets[key].label}
                    </button>)}
                </div>
                <div id="subscription-hint" className="desk-note mt-2">
                  {brand === "custom" ? "关联同一厂商的模型，勾选或手填均可。" :
                    "自动匹配 " + presets[brand].vendor + " 的模型，包含同名模型的其他渠道用量。"}
                </div>
              </div>
              <div className="editor-pair">
                {brand === "custom" &&
                  <label>供应商名称<input className="desk-input" required placeholder="输入厂商名称"
                    value={vendor} onChange={e => setVendor(e.target.value)} /></label>}
                <label>订阅名称<input className="desk-input" placeholder={label || "输入订阅名称"} value={name}
                  onChange={e => setName(e.target.value)} /></label>
                <div>
                  <label htmlFor="plan-fee">整期实付金额 <span className="desk-note">选填</span></label>
                  <div className="field-row">
                    <select className="desk-input" value={currency} aria-label="实付币种"
                      onChange={e => setCurrency(e.target.value === "USD" ? "USD" : "CNY")}>
                      <option value="CNY">¥ CNY</option><option value="USD">$ USD</option>
                    </select>
                    <input className="desk-input" type="number" min="0" step="0.01" placeholder="可留空"
                      id="plan-fee" value={fee} onChange={e => setFee(e.target.value)} />
                  </div>
                </div>
                <label>开始日期<input className="desk-input" required type="date" min="1900-01-01" max="9999-11-30"
                  value={start} onChange={e => setStart(e.target.value)} /></label>
                <label>订阅时长（个月）<input className="desk-input" required min={1} step={1} type="number"
                  value={months} onChange={e => setMonths(e.target.value)} /></label>
              </div>
              {brand === "custom" && <>
                <div>
                  <div className="desk-between">
                    <span>历史模型 · 已选 {selected.length}</span>
                    <input className="desk-input model-search" aria-label="查找历史模型" value={query}
                      placeholder="查找历史模型" onChange={e => setQuery(e.target.value)} />
                  </div>
                  <div className="model-picks">
                    {matched.map(model => (
                      <label key={model}>
                        <input type="checkbox" checked={selected.includes(model)}
                          onChange={e => setSelected(e.target.checked ? [...selected, model] : selected.filter(m => m !== model))} />
                        {model}
                      </label>
                    ))}
                    {!matched.length && <span className="desk-note">没有匹配的记录，可在下方填写。</span>}
                  </div>
                </div>
                <div className="editor-pair">
                  <label>补充完整模型名<input className="desk-input" value={extra} placeholder="例如 deepseek-chat"
                    onChange={e => setExtra(e.target.value)} /></label>
                  <label>匹配前缀<input className="desk-input" value={prefixes} placeholder="例如 deepseek-"
                    onChange={e => setPrefixes(e.target.value)} /></label>
                </div>
                <div className="desk-note">多个名称用逗号分隔，前缀会自动匹配后续新版本。</div>
              </>}
              <div className="editor-summary desk-between" aria-live="polite">
                <span className="desk-actions"><CalendarDays size={15} />{valid ? start + " 至 " + previousDay(anniversary(start, count)) : "待填写周期"}</span>
                <span>{amount == null ? "仅统计等值金额" : valid && amount >= 0 ?
                  "月均 " + (currency === "CNY" ? "¥" : "$") + (amount / 100 / count).toFixed(2) : "—"}</span>
              </div>
            </fieldset>
            </div>
            <div className="editor-footer">
              {(validation || error) && <p className="desk-error" role="alert">{validation || error}</p>}
              <div className="desk-actions">
                <Dialog.Close disabled={busy} type="button" className="desk-button">取消</Dialog.Close>
                <button className="desk-button primary" disabled={busy} type="submit"><Check />{busy ? "保存中…" : "保存订阅"}</button>
              </div>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
