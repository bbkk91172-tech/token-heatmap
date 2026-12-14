import type { DisplayCurrency } from "@/types/usage";

export const presets = {
  gpt: { label: "GPT", vendor: "OpenAI" },
  gemini: { label: "Gemini", vendor: "Google" },
  claude: { label: "Claude", vendor: "Anthropic" },
  glm: { label: "GLM", vendor: "智谱" },
  kimi: { label: "Kimi", vendor: "月之暗面" },
} as const;
export type Brand = keyof typeof presets | "custom";
export type Period = "all" | "month";

export interface Subscription {
  id: string;
  brand: Brand;
  vendor: string;
  name: string;
  start: string;
  months: number;
  amountCents: number | null;
  currency: DisplayCurrency;
  models: string[];
  prefixes: string[];
}

export interface SubscriptionDay {
  date: string;
  model: string;
  requests: number;
  tokens: number;
  usd: string | null;
}

const pad = (n: number) => String(n).padStart(2, "0");
export function localDay(now: Date) {
  return [now.getFullYear(), pad(now.getMonth() + 1), pad(now.getDate())].join("-");
}

// Always anchor to the original day, so Jan 31 → Feb 28 → Mar 31.
// UTC is used only for calendar arithmetic. Day keys come from the local timezone.
export function anniversary(start: string, offset: number) {
  const [y, m, d] = start.split("-").map(Number);
  const last = new Date(Date.UTC(y, m + offset, 0)).getUTCDate();
  return new Date(Date.UTC(y, m - 1 + offset, Math.min(d, last))).toISOString().slice(0, 10);
}

export function previousDay(end: string) {
  return new Date(Date.parse(end + "T00:00:00Z") - 86400000).toISOString().slice(0, 10);
}

export function billingWindow(plan: Subscription, today: string, period: Period) {
  const end = anniversary(plan.start, plan.months);
  const elapsed = (Number(today.slice(0, 4)) - Number(plan.start.slice(0, 4))) * 12
    + Number(today.slice(5, 7)) - Number(plan.start.slice(5, 7));
  const index = Math.max(0, Math.min(plan.months - 1,
    elapsed - (elapsed >= 0 && anniversary(plan.start, elapsed) > today ? 1 : 0)));
  const monthly = period === "month";
  const start = monthly ? anniversary(plan.start, index) : plan.start;
  const stop = monthly ? anniversary(plan.start, index + 1) : end;
  const until = today < stop ? today : previousDay(stop);
  const amount = plan.amountCents;
  const base = amount == null ? 0 : Math.floor(amount / plan.months);
  const cost = !monthly || amount == null ? amount :
    index === plan.months - 1 ? amount - base * index : base;
  return { start, until, cost, end, active: plan.start <= today && today < end };
}

export function canonicalModel(raw: string) {
  return raw.trim().toLowerCase().split("/").pop()!.split(/[:@]/)[0]
    .replace(/^(?:(?:us|eu|apac|global|bedrock|openai|anthropic|google|moonshotai|moonshot|zhipu)\.)+/, "")
    .replace(/^claude-(?=(?:glm|gpt|gemini|kimi|moonshot|deepseek|qwen|minimax|codex|grok)[-._])/, "");
}

export function modelBrand(raw: string): Brand {
  const key = canonicalModel(raw);
  if (/^(?:gpt|chatgpt|codex|o[134])(?:[-._]|$)/.test(key)) return "gpt";
  if (/^claude(?:[-._]|$)/.test(key)) return "claude";
  if (/^gemini(?:[-._]|$)/.test(key)) return "gemini";
  if (/^(?:glm|chatglm)(?:[-._\d]|$)/.test(key)) return "glm";
  if (/^(?:kimi|moonshot)(?:[-._]|$)/.test(key)) return "kimi";
  return "custom";
}

// Known model families can also be recognized without offering a preset.
function modelFamily(raw: string) {
  const brand = modelBrand(raw);
  if (brand !== "custom") return brand;
  return canonicalModel(raw).match(/^(deepseek|qwen|minimax|grok|mistral|doubao|hunyuan|llama|ernie|step)(?:[-._\d]|$)/)?.[1];
}

function matches(plan: Subscription, raw: string) {
  if (plan.brand !== "custom") return modelBrand(raw) === plan.brand;
  const key = canonicalModel(raw);
  return plan.models.some(m => canonicalModel(m) === key)
    || plan.prefixes.some(p => canonicalModel(p) && key.startsWith(canonicalModel(p)));
}

export function groupKey(plan: Subscription) {
  if (plan.brand !== "custom") return plan.brand;
  const known = [...plan.models, ...plan.prefixes].map(modelBrand).find(b => b !== "custom");
  return known ?? "custom:" + plan.vendor.trim().toLowerCase();
}

export function modelConflict(plan: Subscription, others: Subscription[], history: string[]) {
  const rules = [...plan.models, ...plan.prefixes];
  if (plan.brand === "custom") {
    if (!rules.length || rules.some(r => !canonicalModel(r))) return "请勾选历史模型或填写有效的模型名、前缀";
    const keys = new Set([...rules, ...history.filter(m => matches(plan, m))]
      .map(modelFamily).filter(Boolean));
    if (keys.size > 1) return "一份订阅只支持一家厂商的模型，请分开添加";
  }
  for (const other of others) {
    if (other.id === plan.id || groupKey(plan) === groupKey(other)) continue;
    if (other.start >= anniversary(plan.start, plan.months) ||
        plan.start >= anniversary(other.start, other.months)) continue;
    if (plan.brand !== "custom" && other.brand !== "custom") continue;
    const clash = [...rules, ...other.models, ...other.prefixes, ...history]
      .find(m => matches(plan, m) && matches(other, m));
    if (clash) return "模型 " + clash + " 已关联订阅「" + other.name + "」，请检查匹配范围";
  }
  return "";
}

export interface ModelTotal {
  model: string;
  tokens: number;
  requests: number;
  usd: number;
  missing: boolean;
}

export function summarize(plans: Subscription[], rows: SubscriptionDay[], today: string, period: Period, rate: number) {
  const groups = new Map<string, Subscription[]>();
  for (const plan of plans) {
    const id = groupKey(plan);
    const group = groups.get(id) ?? [];
    group.push(plan);
    groups.set(id, group);
  }
  return Array.from(groups, ([key, entries]) => {
    const ranges = entries.map(plan => ({ plan, ...billingWindow(plan, today, period) }));
    const included = ranges.filter(r => period === "all" ? r.plan.start <= today : r.active);
    const totals = new Map<string, ModelTotal>();
    // Check membership in the union of matching intervals, not per-plan sums.
    for (const row of rows) {
      if (!included.some(r => r.start <= row.date && row.date <= r.until && matches(r.plan, row.model))) continue;
      const total = totals.get(row.model) ?? { model: row.model, tokens: 0, requests: 0, usd: 0, missing: false };
      total.requests += row.requests;
      total.tokens += row.tokens;
      if (row.usd == null || !Number.isFinite(Number(row.usd))) total.missing = true;
      else total.usd += Number(row.usd);
      totals.set(row.model, total);
    }
    const models = [...totals.values()].sort((a,b) => b.usd - a.usd || b.tokens - a.tokens);
    const missing = models.filter(m => m.missing).length;
    const usd = models.reduce((sum, m) => sum + m.usd, 0);
    const priced = included.filter(r => r.cost != null);
    const cost = priced.length > 0 && priced.length === included.length ?
      priced.reduce((sum, r) => sum + r.cost! / 100 / (r.plan.currency === "CNY" ? rate : 1), 0) : null;
    const primary = entries.find(p => p.brand !== "custom") ?? entries[0];
    const vendor = primary.brand === "custom" ? primary.vendor : presets[primary.brand].vendor;
    return {
      key, vendor, brand: primary.brand, name: entries.length === 1 ? primary.name : vendor,
      ranges, included, models, cost, usd, missing, partial: priced.length > 0 && cost == null,
      active: ranges.some(r => r.active), future: ranges.every(r => r.plan.start > today),
      requests: models.reduce((sum,m) => sum + m.requests, 0),
      tokens: models.reduce((sum,m) => sum + m.tokens, 0),
    };
  }).sort((a,b) => Number(b.active) - Number(a.active) || Number(b.future) - Number(a.future));
}

export type VendorSummary = ReturnType<typeof summarize>[number];
