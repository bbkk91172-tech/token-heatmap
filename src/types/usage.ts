export interface UsageSummary {
  totalRequests: number;
  totalCost: string;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalCacheCreationTokens: number;
  totalCacheReadTokens: number;
  successRate: number;
  /** input + output + cache_creation + cache_read */
  realTotalTokens: number;
  /** cache_read / (input + cache_creation + cache_read), range 0–1 */
  cacheHitRate: number;
}

export interface UsageSummaryByApp {
  appType: string;
  summary: UsageSummary;
}

export interface DailyStats {
  /**
   * Backend bucket timestamp:
   * - Hourly (range <= 24h): RFC3339 local datetime, e.g. "2026-04-17T08:00:00+08:00"
   * - Daily (range > 24h): RFC3339 local midnight, e.g. "2026-04-17T00:00:00+08:00"
   *   (Frontend also safely parses bare "YYYY-MM-DD" as local midnight.)
   */
  date: string;
  requestCount: number;
  totalCost: string;
  totalTokens: number;
  totalInputTokens: number;
  totalOutputTokens: number;
  totalCacheCreationTokens: number;
  totalCacheReadTokens: number;
}

export interface ModelStats {
  model: string;
  requestCount: number;
  /** Real consumption tokens: input + output + cache_creation + cache_read */
  totalTokens: number;
  totalCost: string;
  avgCostPerRequest: string;
  successRate: number;
  cacheReadTokens: number;
  cacheableInputTokens: number;
}

export interface SessionSyncResult {
  imported: number;
  skipped: number;
  filesScanned: number;
  suspectedDuplicates: number;
  deferredFiles: number;
  errors: string[];
}

export interface CcSwitchDbInfo {
  found: boolean;
  defaultPath: string;
  proxyLogCount: number;
  rollupCount: number;
}

export interface CcSwitchImportResult {
  importedLogs: number;
  skippedDuplicateLogs: number;
  importedRollups: number;
  sourcePath: string;
}

export interface LiteLlmPricingStatus {
  updatedAt: number | null;
  syncedModelCount: number;
  totalPricingCount: number;
  recalculatedLogs: number;
  recalculatedRollups: number;
  source: string;
  lastError: string | null;
}

export type AppTheme = "dark" | "light";
export const THEME_STYLES = [
  "claude",
  "apple",
  "github",
  "linear",
  "vercel",
] as const;
export type ThemeStyle = (typeof THEME_STYLES)[number];
export type DisplayCurrency = "CNY" | "USD";

export interface AppSettings {
  theme: AppTheme;
  themeStyle: ThemeStyle;
  currency: DisplayCurrency;
  cnyRate: number;
  autoSyncIntervalSec: number;
  closeToTray?: boolean;
  dailyBudgetEnabled?: boolean;
  dailyBudgetAmount?: number;
  dailyBudgetCurrency?: DisplayCurrency;
}

export interface ExchangeRateResult {
  usdToCny: number;
  updatedAt: number;
  source: string;
}

export type UsageMetric = "cost" | "requests" | "tokens" | "hitRate";

export type UsageRangePreset =
  | "all"
  | "today"
  | "7d"
  | "30d"
  | "90d"
  | "this_year"
  | "custom";

export interface UsageRangeSelection {
  preset: UsageRangePreset;
  customStartDate?: number;
  customEndDate?: number;
  liveEndTime?: boolean;
}

export interface UsageScopeFilters {
  appType?: string;
  model?: string;
}

export type AppTypeFilter = "all" | string;

export type CacheWriteAvailability = "ok" | "partial" | "na";

const NO_CACHE_WRITE_APP_TYPES: ReadonlySet<string> = new Set([
  "gemini",
  "grokbuild",
]);

const PARTIAL_CACHE_WRITE_APP_TYPES: ReadonlySet<string> = new Set([
  "pi",
  "omp",
  "mcode",
  "mimocode",
  "mimo",
  "kimi",
  "workbuddy",
  "codebuddy",
]);

export function getCacheWriteAvailability(
  appTypes: readonly string[],
): CacheWriteAvailability {
  if (appTypes.length === 0) return "ok";
  const unavailable = appTypes.filter((t) =>
    NO_CACHE_WRITE_APP_TYPES.has(t),
  ).length;
  if (unavailable === appTypes.length) return "na";
  const partial = appTypes.some((t) => PARTIAL_CACHE_WRITE_APP_TYPES.has(t));
  return unavailable === 0 && !partial ? "ok" : "partial";
}
