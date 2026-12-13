import type { DisplayCurrency } from "@/types/usage";

export const DEFAULT_CNY_RATE = 7.25;
export const ZH_LOCALE = "zh-CN";

export interface MoneyDisplay {
  currency: DisplayCurrency;
  rate: number;
}

export const USD_DISPLAY: MoneyDisplay = { currency: "USD", rate: 1 };

export function parseFiniteNumber(value: unknown): number | null {
  if (typeof value === "number") {
    return Number.isFinite(value) ? value : null;
  }
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (!trimmed) return null;
    const parsed = Number.parseFloat(trimmed);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

export function isValidExchangeRate(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

export function fmtInt(
  value: unknown,
  locale: string = ZH_LOCALE,
  fallback: string = "—",
): string {
  const num = parseFiniteNumber(value);
  if (num == null) return fallback;
  return new Intl.NumberFormat(locale).format(Math.trunc(num));
}

function groupThousands(fixed: string): string {
  const isNegative = fixed.startsWith("-");
  const unsigned = isNegative ? fixed.slice(1) : fixed;
  const [whole, frac] = unsigned.split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const formatted = frac == null ? grouped : `${grouped}.${frac}`;
  return isNegative ? `-${formatted}` : formatted;
}

export function getCurrencySymbol(currency: DisplayCurrency): string {
  return currency === "CNY" ? "¥" : "$";
}

function shownDigits(display: MoneyDisplay, digits: number): number {
  if (display.currency === "USD") return digits;
  return Math.max(0, Math.min(digits, 2));
}

/**
 * Format USD cost into the selected display currency (CNY or USD).
 * Stored backend values are always USD strings/numbers.
 */
export function formatMoney(
  usd: unknown,
  digits: number,
  display: MoneyDisplay,
  fallback: string = "—",
): string {
  const num = parseFiniteNumber(usd);
  if (num == null) return fallback;
  const rate =
    display.currency === "USD"
      ? 1
      : isValidExchangeRate(display.rate)
        ? display.rate
        : DEFAULT_CNY_RATE;
  const value = num * rate;
  const symbol = getCurrencySymbol(display.currency);
  const shown = shownDigits(display, digits);
  const fixed = value.toFixed(shown);
  if (shown < digits && value !== 0 && Number(fixed) === 0) {
    return `${symbol}${Number(value.toPrecision(2))}`;
  }
  return `${symbol}${groupThousands(fixed)}`;
}

/** Exact hover tooltip title for money (shows original USD when converted to CNY) */
export function formatMoneyTitle(
  usd: unknown,
  digits: number,
  display: MoneyDisplay,
): string | undefined {
  const num = parseFiniteNumber(usd);
  if (num == null) return undefined;
  if (display.currency === "USD") {
    return formatMoney(num, digits, USD_DISPLAY);
  }
  const cnyText = formatMoney(num, Math.min(digits, 4), {
    currency: "CNY",
    rate: display.rate,
  });
  const usdText = formatMoney(num, digits, USD_DISPLAY);
  return `${cnyText}（${usdText}，汇率 1 USD = ${display.rate.toFixed(2)} CNY）`;
}

/** Axis tick label: expects value already converted to the active display currency */
export function formatMoneyTick(
  value: unknown,
  display: MoneyDisplay,
): string {
  const num = parseFiniteNumber(value) ?? 0;
  const symbol = getCurrencySymbol(display.currency);
  const rounded = Number(num.toFixed(2));
  return `${symbol}${groupThousands(String(rounded))}`;
}

/**
 * Compact K/M/B token format for KPI cards and model table:
 * - < 10,000: full integer with thousand separators (e.g. "9,850")
 * - >= 10,000: up to 3 significant digits with K/M/B (e.g. "48.2K", "601M", "3.76B")
 */
export function formatTokensCompact(
  value: unknown,
  locale: string = ZH_LOCALE,
): string {
  const num = parseFiniteNumber(value);
  if (num == null) return "—";
  const abs = Math.abs(num);
  if (abs < 10_000) {
    return new Intl.NumberFormat(locale).format(Math.round(num));
  }
  const units: Array<[number, string]> = [
    [1e9, "B"],
    [1e6, "M"],
    [1e3, "K"],
  ];
  for (let i = 0; i < units.length; i++) {
    const [size, suffix] = units[i];
    if (abs >= size) {
      const scaled = Number((num / size).toPrecision(3));
      if (Math.abs(scaled) >= 1000 && i > 0) {
        const [biggerSize, biggerSuffix] = units[i - 1];
        return `${Number((num / biggerSize).toPrecision(3))}${biggerSuffix}`;
      }
      return `${scaled}${suffix}`;
    }
  }
  return String(num);
}

/**
 * Chinese compact count for heatmap subtitles and tooltip cards:
 * - >= 1e8 -> "X.XX 亿"
 * - >= 1e4 -> "X.X 万"
 * - < 1e4 -> locale formatted integer
 */
export function formatTokensShortZh(
  value: number,
  compactDecimals: 1 | 2 = 1,
): string {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1e8) return `${(value / 1e8).toFixed(2)} 亿`;
  if (value >= 1e4) return `${(value / 1e4).toFixed(compactDecimals)} 万`;
  return Math.round(value).toLocaleString(ZH_LOCALE);
}

export interface UsageTrendStatLike {
  date: string;
  requestCount?: number;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalCacheCreationTokens: number;
  totalCacheReadTokens: number;
  totalCost: string | number;
}

export function hitRateOf(stat: UsageTrendStatLike): number | null {
  const cacheable =
    stat.totalInputTokens +
    stat.totalCacheCreationTokens +
    stat.totalCacheReadTokens;
  return cacheable > 0 ? stat.totalCacheReadTokens / cacheable : null;
}

/** Cache hit rate percentage: 0–1 -> "93.7%" (or "100%" when >= 99.95%) */
export function formatHitRatePercent(rate: number): string {
  if (!Number.isFinite(rate)) return "—";
  const percent = Math.max(0, Math.min(100, rate * 100));
  return `${percent.toFixed(percent >= 99.95 ? 0 : 1)}%`;
}

/** Success rate percentage: 0–100 -> "99.5%" (or "100%" when >= 99.95%) */
export function formatSuccessRatePercent(rate: number): string {
  if (!Number.isFinite(rate)) return "—";
  const clamped = Math.max(0, Math.min(100, rate));
  return `${clamped.toFixed(clamped >= 99.95 ? 0 : 1)}%`;
}

/** Relative sync time in Chinese: "刚刚同步" / "N 分钟前" / "N 小时前" / "N 天前" */
export function formatRelativeSyncTime(
  timestampMs: number,
  nowMs: number = Date.now(),
): string {
  if (!Number.isFinite(timestampMs)) return "立即同步";
  const diffMinutes = Math.max(0, Math.floor((nowMs - timestampMs) / 60_000));
  if (diffMinutes < 1) return "刚刚同步";
  if (diffMinutes < 60) return `${diffMinutes} 分钟前`;
  const hours = Math.floor(diffMinutes / 60);
  if (hours < 24) return `${hours} 小时前`;
  return `${Math.floor(hours / 24)} 天前`;
}

/**
 * Parse backend DailyStats.date into a local Date.
 * Supports:
 * - RFC3339 with offset (backend primary format): "2026-04-17T00:00:00+08:00", "2026-04-17T08:00:00+08:00"
 * - Bare local date "YYYY-MM-DD" (parsed as local midnight, never UTC!)
 */
export function parseTrendDate(raw: string): Date {
  const dateOnly = /^(\d{4})-(\d{2})-(\d{2})$/.exec(raw.trim());
  if (dateOnly) {
    return new Date(
      Number(dateOnly[1]),
      Number(dateOnly[2]) - 1,
      Number(dateOnly[3]),
    );
  }
  return new Date(raw);
}
