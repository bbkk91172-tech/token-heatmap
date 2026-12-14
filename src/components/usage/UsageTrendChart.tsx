import {
  type ReactNode,
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";
import {
  Area,
  AreaChart,
  Bar,
  BarChart,
  CartesianGrid,
  LabelList,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { BarChart3, Grid3X3, Info, TrendingUp } from "lucide-react";
import { useAppSettings } from "@/context/AppSettingsContext";
import { usePrefersReducedMotion } from "@/hooks/usePrefersReducedMotion";
import { useUsageFirstDate, useUsageTrends } from "@/lib/query/usage";
import {
  chooseTrendBucketPlan,
  countSpanCalendarDays,
  resolveUsageRange,
  type TrendBucketPlan,
} from "@/lib/usageRange";
import { cn } from "@/lib/utils";
import type { UsageMetric, UsageRangeSelection } from "@/types/usage";
import {
  ZH_LOCALE,
  fmtInt,
  formatHitRatePercent,
  formatTokensCompact,
  formatTokensShortZh,
  hitRateOf,
  parseFiniteNumber,
  parseTrendDate,
  type UsageTrendStatLike,
} from "./format";

export interface UsageTrendChartPoint {
  xKey: string;
  rawDate: string;
  label: string;
  /** Short interval label used in peak summaries, e.g. "14:00–15:00" or "12/13" */
  shortInterval: string;
  /** Full human-readable segment interval shown in hover tooltip */
  tooltipLabel: string;
  hour: number;
  inputTokens: number;
  outputTokens: number;
  cacheCreationTokens: number;
  cacheReadTokens: number;
  requests: number;
  tokens: number;
  cost: number | null;
  hitRate: number | null;
}

export interface UsageTrendChartProps {
  range: UsageRangeSelection;
  metric: UsageMetric;
  appType?: string;
  model?: string;
  embedded?: boolean;
  /** Controlled chart style ("bar" | "area"); falls back to internal state when omitted */
  chartType?: "bar" | "area";
  onChartTypeChange?: (next: "bar" | "area") => void;
  /** Optional right-side header controls (replaces default bar/area toggle in standalone mode) */
  headerActions?: ReactNode;
  /** Expected total requests from heatmap/summary (used to detect rolled-up single days) */
  expectedRequests?: number;
  /** Optional callback to return to the full 53-week heatmap view (standalone mode) */
  onBackToHeatmap?: () => void;
}

const WEEKDAY_SHORT_ZH = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

/**
 * Dynamic Y-axis floor for cache hit rate charts (usually 85–100%),
 * rounded down to 5% steps; falls back to 0 when values dip below 50%.
 */
export function hitRateAxisFloor(rates: (number | null)[]): number {
  const known = rates.filter((rate): rate is number => rate != null);
  if (known.length === 0) return 0;
  const min = Math.min(...known);
  const padded = min - Math.max((1 - min) / 2, 0.02);
  const floor = Math.floor(padded * 20 + 1e-9) / 20;
  return floor < 0.5 ? 0 : floor;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function fmtHM(d: Date): string {
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function fmtMD(d: Date): string {
  return `${pad2(d.getMonth() + 1)}/${pad2(d.getDate())}`;
}

function fmtYMD(d: Date): string {
  return `${String(d.getFullYear()).slice(-2)}/${pad2(d.getMonth() + 1)}/${pad2(d.getDate())}`;
}

function formatZhShortDate(date: Date): string {
  return `${date.getFullYear()}年${date.getMonth() + 1}月${date.getDate()}日`;
}

function formatZhMonthDay(date: Date): string {
  return `${date.getMonth() + 1}月${date.getDate()}日`;
}

function startOfLocalDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate());
}

function startOfWeekMonday(d: Date): Date {
  const day = startOfLocalDay(d);
  const offset = (day.getDay() + 6) % 7;
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() - offset);
}

function addLocalDays(d: Date, days: number): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days);
}

function localDayKey(d: Date): string {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

function parseLocalDateOnly(value: string | null | undefined): number | null {
  const match = value ? /^(\d{4})-(\d{2})-(\d{2})$/.exec(value) : null;
  if (!match) return null;
  return Math.floor(
    new Date(
      Number(match[1]),
      Number(match[2]) - 1,
      Number(match[3]),
    ).getTime() / 1000,
  );
}

/** Detect whether backend returned daily buckets despite a sub-day request (e.g. archived rollups) */
function resolveEffectiveBucketPlan(
  plan: TrendBucketPlan,
  trends: UsageTrendStatLike[] | undefined,
): TrendBucketPlan {
  if (plan.requestBucketSeconds == null || !trends || trends.length < 2) {
    return plan;
  }
  const t0 = parseTrendDate(trends[0].date).getTime();
  const t1 = parseTrendDate(trends[1].date).getTime();
  if (Number.isNaN(t0) || Number.isNaN(t1)) return plan;
  const stepSec = Math.round(Math.abs(t1 - t0) / 1000);
  // Backend fell back to daily buckets (accounting for 23h DST transitions)
  if (stepSec >= 22 * 60 * 60) {
    return {
      unit: "day",
      requestBucketSeconds: null,
      step: 1,
      label: "按天分布",
      stepText: "每天",
    };
  }
  return plan;
}

interface RawBucketAccumulator {
  xKey: string;
  rawDate: string;
  startDate: Date;
  endDate: Date;
  inputTokens: number;
  outputTokens: number;
  cacheCreationTokens: number;
  cacheReadTokens: number;
  requests: number;
  costSum: number;
  hasCost: boolean;
}

function aggregateDailyBuckets(
  trends: UsageTrendStatLike[],
  mode: "week" | "month",
  rangeStartDay: Date,
  rangeEndDay: Date,
  spansMultipleYears: boolean,
): UsageTrendChartPoint[] {
  const groups = new Map<string, RawBucketAccumulator>();

  for (const stat of trends) {
    const day = startOfLocalDay(parseTrendDate(stat.date));
    if (Number.isNaN(day.getTime())) continue;

    let key: string;
    let bucketStart: Date;
    let bucketEnd: Date;
    if (mode === "week") {
      const monday = startOfWeekMonday(day);
      const sunday = addLocalDays(monday, 6);
      key = localDayKey(monday);
      bucketStart = monday < rangeStartDay ? rangeStartDay : monday;
      bucketEnd = sunday > rangeEndDay ? rangeEndDay : sunday;
    } else {
      const firstOfMonth = new Date(day.getFullYear(), day.getMonth(), 1);
      const lastOfMonth = new Date(day.getFullYear(), day.getMonth() + 1, 0);
      key = `${day.getFullYear()}-${pad2(day.getMonth() + 1)}`;
      bucketStart = firstOfMonth < rangeStartDay ? rangeStartDay : firstOfMonth;
      bucketEnd = lastOfMonth > rangeEndDay ? rangeEndDay : lastOfMonth;
    }

    const parsedCost = parseFiniteNumber(stat.totalCost);
    const existing = groups.get(key);
    if (existing) {
      existing.inputTokens += stat.totalInputTokens;
      existing.outputTokens += stat.totalOutputTokens;
      existing.cacheCreationTokens += stat.totalCacheCreationTokens;
      existing.cacheReadTokens += stat.totalCacheReadTokens;
      existing.requests += stat.requestCount ?? 0;
      if (parsedCost != null) {
        existing.costSum += parsedCost;
        existing.hasCost = true;
      }
    } else {
      groups.set(key, {
        xKey: key,
        rawDate: stat.date,
        startDate: bucketStart,
        endDate: bucketEnd,
        inputTokens: stat.totalInputTokens,
        outputTokens: stat.totalOutputTokens,
        cacheCreationTokens: stat.totalCacheCreationTokens,
        cacheReadTokens: stat.totalCacheReadTokens,
        requests: stat.requestCount ?? 0,
        costSum: parsedCost ?? 0,
        hasCost: parsedCost != null,
      });
    }
  }

  return Array.from(groups.values()).map((bucket) => {
    const cacheable =
      bucket.inputTokens + bucket.cacheCreationTokens + bucket.cacheReadTokens;
    const hitRate = cacheable > 0 ? bucket.cacheReadTokens / cacheable : null;
    const tokens =
      bucket.inputTokens +
      bucket.outputTokens +
      bucket.cacheCreationTokens +
      bucket.cacheReadTokens;

    let label: string;
    let shortInterval: string;
    let tooltipLabel: string;

    if (mode === "week") {
      const sameYear =
        bucket.startDate.getFullYear() === bucket.endDate.getFullYear();
      label = spansMultipleYears
        ? fmtYMD(bucket.startDate)
        : fmtMD(bucket.startDate);
      shortInterval =
        localDayKey(bucket.startDate) === localDayKey(bucket.endDate)
          ? fmtMD(bucket.startDate)
          : `${fmtMD(bucket.startDate)}–${fmtMD(bucket.endDate)}`;
      tooltipLabel =
        localDayKey(bucket.startDate) === localDayKey(bucket.endDate)
          ? formatZhShortDate(bucket.startDate)
          : sameYear
            ? `${formatZhShortDate(bucket.startDate)} – ${formatZhMonthDay(bucket.endDate)}`
            : `${formatZhShortDate(bucket.startDate)} – ${formatZhShortDate(bucket.endDate)}`;
    } else {
      const y = bucket.startDate.getFullYear();
      const m = bucket.startDate.getMonth() + 1;
      label = spansMultipleYears ? `${String(y).slice(-2)}/${pad2(m)}` : `${m}月`;
      shortInterval = `${y}年${m}月`;
      tooltipLabel = `${y}年${m}月`;
    }

    return {
      xKey: bucket.xKey,
      rawDate: bucket.rawDate,
      label,
      shortInterval,
      tooltipLabel,
      hour: 0,
      inputTokens: bucket.inputTokens,
      outputTokens: bucket.outputTokens,
      cacheCreationTokens: bucket.cacheCreationTokens,
      cacheReadTokens: bucket.cacheReadTokens,
      requests: bucket.requests,
      tokens,
      cost: bucket.hasCost ? bucket.costSum : null,
      hitRate,
    };
  });
}

export function buildUsageTrendChartData(
  trends: UsageTrendStatLike[] | undefined,
  options: {
    plan: TrendBucketPlan;
    startDate: number;
    endDate: number;
  },
): UsageTrendChartPoint[] {
  if (!trends || trends.length === 0) return [];
  const { plan, startDate, endDate } = options;
  const rangeStartDate = new Date(startDate * 1000);
  const rangeEndDate = new Date(endDate * 1000);
  const spansMultipleYears =
    rangeStartDate.getFullYear() !== rangeEndDate.getFullYear();
  const spansMultipleDays =
    rangeStartDate.toDateString() !== rangeEndDate.toDateString();

  if (plan.unit === "week" || plan.unit === "month") {
    return aggregateDailyBuckets(
      trends,
      plan.unit,
      startOfLocalDay(rangeStartDate),
      startOfLocalDay(rangeEndDate),
      spansMultipleYears,
    );
  }

  const isSubDay = plan.unit === "minute" || plan.unit === "hour";
  const bucketMs = (plan.requestBucketSeconds ?? 3600) * 1000;

  return trends.map((stat) => {
    const pointDate = parseTrendDate(stat.date);
    const cost = parseFiniteNumber(stat.totalCost);
    const xKey = stat.date;

    let label: string;
    let shortInterval: string;
    let tooltipLabel: string;

    if (isSubDay) {
      const bucketEndDate = new Date(pointDate.getTime() + bucketMs);
      const startHM = fmtHM(pointDate);
      const sameBucketDay =
        pointDate.toDateString() === bucketEndDate.toDateString();
      const endsAtNextMidnight =
        !sameBucketDay &&
        bucketEndDate.getHours() === 0 &&
        bucketEndDate.getMinutes() === 0;
      const endHM = endsAtNextMidnight ? "24:00" : fmtHM(bucketEndDate);

      if (spansMultipleDays) {
        label =
          pointDate.getHours() === 0 && pointDate.getMinutes() === 0
            ? fmtMD(pointDate)
            : startHM;
        shortInterval = `${fmtMD(pointDate)} ${startHM}–${endHM}`;
        tooltipLabel =
          sameBucketDay || endsAtNextMidnight
            ? `${formatZhShortDate(pointDate)} ${startHM} – ${endHM}`
            : `${fmtMD(pointDate)} ${startHM} – ${fmtMD(bucketEndDate)} ${fmtHM(bucketEndDate)}`;
      } else {
        label = startHM;
        shortInterval = `${startHM}–${endHM}`;
        tooltipLabel = `${formatZhShortDate(pointDate)} ${startHM} – ${endHM}`;
      }
    } else {
      label = spansMultipleYears ? fmtYMD(pointDate) : fmtMD(pointDate);
      shortInterval = fmtMD(pointDate);
      tooltipLabel = `${formatZhShortDate(pointDate)} ${WEEKDAY_SHORT_ZH[pointDate.getDay()]}`;
    }

    return {
      xKey,
      rawDate: stat.date,
      label,
      shortInterval,
      tooltipLabel,
      hour: pointDate.getHours(),
      inputTokens: stat.totalInputTokens,
      outputTokens: stat.totalOutputTokens,
      cacheCreationTokens: stat.totalCacheCreationTokens,
      cacheReadTokens: stat.totalCacheReadTokens,
      requests: stat.requestCount ?? 0,
      tokens:
        stat.totalInputTokens +
        stat.totalOutputTokens +
        stat.totalCacheCreationTokens +
        stat.totalCacheReadTokens,
      cost: cost ?? null,
      hitRate: hitRateOf(stat),
    };
  });
}

export function formatUsageTrendTickLabel(
  xKey: string,
  chartData: UsageTrendChartPoint[],
): string {
  return chartData.find((row) => row.xKey === xKey)?.label ?? xKey;
}

function formatZhAxisTokenTick(value: unknown): string {
  const num = parseFiniteNumber(value);
  if (num == null) return "—";
  const abs = Math.abs(num);
  if (abs >= 1e11) return `${Number((num / 1e11).toFixed(1))}千亿`;
  if (abs >= 1e8) return `${Number((num / 1e8).toFixed(1))}亿`;
  if (abs >= 1e7) return `${Number((num / 1e7).toFixed(1))}千万`;
  if (abs >= 1e4) return `${Number((num / 1e4).toFixed(1))}万`;
  return String(Math.round(num));
}

const AXIS_TICK = { fill: "var(--text-3)", fontSize: 11 };

function useContainerWidth(active: boolean) {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);

  useLayoutEffect(() => {
    if (!active) return;
    const el = ref.current;
    if (!el) return;
    const measure = () => Math.round(el.getBoundingClientRect().width);
    setWidth(measure());

    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      const next = Math.round(entry.contentRect.width);
      flushSync(() => setWidth(next));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [active]);

  return [ref, width] as const;
}

const METRIC_LABELS: Record<UsageMetric, string> = {
  cost: "总成本",
  requests: "请求数",
  tokens: "Tokens",
  hitRate: "缓存命中率",
};

function formatTrendRangeSummary(
  range: UsageRangeSelection,
  startDate: number,
  endDate: number,
  plan: TrendBucketPlan,
  bucketCount: number,
): string {
  const start = new Date(startDate * 1000);
  const end = new Date(endDate * 1000);
  const sameDay = start.toDateString() === end.toDateString();

  let rangeText: string;
  if (sameDay) {
    rangeText =
      range.preset === "today"
        ? `${formatZhShortDate(start)}（今日）`
        : `${formatZhShortDate(start)} ${fmtHM(start)}–${fmtHM(end)}`;
  } else if (plan.unit === "minute" || plan.unit === "hour") {
    const fmt = (d: Date) =>
      d.toLocaleString(ZH_LOCALE, {
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        hourCycle: "h23",
      });
    rangeText = `${fmt(start)} – ${fmt(end)}`;
  } else {
    const days = countSpanCalendarDays(startDate, endDate);
    rangeText = `${formatZhShortDate(start)} – ${formatZhShortDate(end)}（${days} 天）`;
  }

  return bucketCount > 0
    ? `${rangeText} · ${plan.stepText}分段（${bucketCount} 段）`
    : `${rangeText} · ${plan.stepText}分段`;
}

const SKELETON_BAR_HEIGHTS = [34, 58, 42, 76, 62, 88, 52, 70, 44, 64, 82, 48] as const;

export function UsageTrendChart({
  range,
  metric,
  appType,
  model,
  embedded = false,
  chartType: controlledChartType,
  onChartTypeChange,
  headerActions,
  expectedRequests,
  onBackToHeatmap,
}: UsageTrendChartProps) {
  const { money, moneyTick, rate } = useAppSettings();
  const prefersReducedMotion = usePrefersReducedMotion();
  const [internalChartType, setInternalChartType] = useState<"bar" | "area">(
    "bar",
  );
  const chartType = controlledChartType ?? internalChartType;
  const setChartType = (next: "bar" | "area") => {
    setInternalChartType(next);
    onChartTypeChange?.(next);
  };

  const isAllPreset = range.preset === "all";
  const firstDateQuery = useUsageFirstDate(
    { appType, model },
    { enabled: isAllPreset },
  );

  // Anchor `resolved` to range identity so hover/UI re-renders never churn endDate or replay animations
  const resolved = useMemo(
    () => resolveUsageRange(range),
    [
      range.preset,
      range.customStartDate,
      range.customEndDate,
      range.liveEndTime,
    ],
  );
  const endDate = resolved.endDate;
  const allStartTs = isAllPreset
    ? (parseLocalDateOnly(firstDateQuery.data) ?? endDate - 30 * 24 * 60 * 60)
    : undefined;
  const startDate = isAllPreset
    ? (allStartTs ?? endDate - 30 * 24 * 60 * 60)
    : (resolved.startDate ?? endDate - 24 * 60 * 60);

  const requestedPlan = useMemo(
    () => chooseTrendBucketPlan(startDate, endDate),
    [startDate, endDate],
  );

  // When range is "all", pass explicit custom bounds starting at firstDate so backend returns full daily history
  const effectiveQueryRange = useMemo<UsageRangeSelection>(() => {
    if (!isAllPreset) return range;
    return {
      preset: "custom",
      customStartDate: startDate,
      liveEndTime: true,
    };
  }, [isAllPreset, range, startDate]);

  const {
    data: trends,
    isLoading: trendsLoading,
    isFetching,
  } = useUsageTrends(
    effectiveQueryRange,
    { appType, model },
    {
      enabled: isAllPreset
        ? firstDateQuery.isSuccess || firstDateQuery.isError
        : true,
      bucketSeconds: requestedPlan.requestBucketSeconds ?? undefined,
    },
  );

  const isLoading =
    (isAllPreset && firstDateQuery.isPending && !firstDateQuery.isError) ||
    trendsLoading;

  const effectivePlan = useMemo(
    () => resolveEffectiveBucketPlan(requestedPlan, trends),
    [requestedPlan, trends],
  );

  const isSubDay =
    effectivePlan.unit === "minute" || effectivePlan.unit === "hour";

  const chartData = useMemo(
    () =>
      buildUsageTrendChartData(trends, {
        plan: effectivePlan,
        startDate,
        endDate,
      }),
    [trends, effectivePlan, startDate, endDate],
  );

  const metricLabel = METRIC_LABELS[metric];

  const hasChartActivity = useMemo(
    () =>
      chartData.some(
        (pt) => pt.requests > 0 || pt.tokens > 0 || (pt.cost ?? 0) > 0,
      ),
    [chartData],
  );

  const isArchivedHourlyEmpty =
    !isLoading &&
    !isFetching &&
    isSubDay &&
    (expectedRequests ?? 0) > 0 &&
    !hasChartActivity;

  const peakPoint = useMemo(() => {
    let best: UsageTrendChartPoint | null = null;
    let bestVal = 0;
    for (const pt of chartData) {
      const val =
        metric === "tokens"
          ? pt.tokens
          : metric === "requests"
            ? pt.requests
            : metric === "cost"
              ? (pt.cost ?? 0)
              : (pt.hitRate ?? -1);
      if (val > bestVal) {
        bestVal = val;
        best = pt;
      }
    }
    return best;
  }, [chartData, metric]);

  const formatMetric = (value: unknown) => {
    if (metric === "cost") return money(value, 4);
    if (metric === "hitRate") {
      const parsed = parseFiniteNumber(value);
      return parsed == null ? "—" : formatHitRatePercent(parsed);
    }
    return fmtInt(value);
  };

  const formatCompactMetric = (pt: UsageTrendChartPoint): string => {
    if (metric === "tokens") return `${formatTokensCompact(pt.tokens)} Tokens`;
    if (metric === "requests") return `${fmtInt(pt.requests)} 次请求`;
    if (metric === "cost") {
      const digits = pt.cost != null && pt.cost > 0 && pt.cost < 0.01 ? 4 : 2;
      return pt.cost == null ? "—" : money(pt.cost, digits);
    }
    return pt.hitRate == null ? "—" : formatHitRatePercent(pt.hitRate);
  };

  const formatBarTopLabel = (value: unknown): string => {
    const num = parseFiniteNumber(value);
    if (num == null || num <= 0) return "";
    if (metric === "tokens") return formatTokensCompact(num);
    if (metric === "requests") return formatTokensCompact(num);
    if (metric === "cost") {
      const usd = rate > 0 ? num / rate : num;
      const digits = usd > 0 && usd < 0.01 ? 3 : 2;
      return money(usd, digits);
    }
    return formatHitRatePercent(num);
  };

  const formatYTick = (value: unknown) => {
    if (metric === "cost") return moneyTick(value);
    if (metric === "hitRate") {
      return `${+((Number(value) || 0) * 100).toFixed(1)}%`;
    }
    return formatZhAxisTokenTick(value);
  };

  const hitRateFloor = useMemo(
    () => hitRateAxisFloor(chartData.map((point) => point.hitRate)),
    [chartData],
  );

  const [chartBoxRef, measuredWidth] = useContainerWidth(
    !isArchivedHourlyEmpty,
  );
  const chartWidth = measuredWidth > 0 ? measuredWidth : 0;

  const renderedChartData = useMemo(
    () =>
      chartData.map((point) => ({
        ...point,
        costDisplay: point.cost == null ? null : point.cost * rate,
      })),
    [chartData, rate],
  );

  const dataKey = metric === "cost" ? "costDisplay" : metric;

  const rangeSummary = useMemo(
    () =>
      formatTrendRangeSummary(
        range,
        startDate,
        endDate,
        effectivePlan,
        chartData.length,
      ),
    [range, startDate, endDate, effectivePlan, chartData.length],
  );

  const showBarTopLabels =
    !embedded && chartType === "bar" && chartData.length > 0 && chartData.length <= 16;

  const renderTooltip = useCallback(({
    active,
    payload,
  }: {
    active?: boolean;
    payload?: ReadonlyArray<{ payload?: UsageTrendChartPoint; value?: unknown }>;
  }) => {
    if (!active || !payload || payload.length === 0) return null;
    const point = payload[0]?.payload;
    const heading = point?.tooltipLabel ?? point?.label ?? "";
    if (!point) {
      return (
        <div className="rounded-lg border border-strong bg-surface px-3 py-2 text-xs text-fg-1 shadow-surface-md">
          <p className="m-0 mb-1 font-semibold">{heading}</p>
          <div className="flex items-center gap-2 tabular-nums">
            <span
              aria-hidden="true"
              className="h-2 w-2 rounded-[2px] bg-chart-usage"
            />
            <span className="text-fg-2">{metricLabel}</span>
            <span className="ml-auto pl-3 font-medium">
              {formatMetric(payload[0]?.value)}
            </span>
          </div>
        </div>
      );
    }

    const costDigits =
      point.cost != null && point.cost > 0 && point.cost < 0.01 ? 4 : 2;
    const rows: Array<{
      key: UsageMetric;
      label: string;
      value: string;
    }> = [
      {
        key: "tokens",
        label: "真实消耗 Tokens",
        value: formatTokensShortZh(point.tokens),
      },
      { key: "requests", label: "请求数", value: fmtInt(point.requests) },
      {
        key: "cost",
        label: "成本",
        value: point.cost == null ? "—" : money(point.cost, costDigits),
      },
      {
        key: "hitRate",
        label: "缓存命中率",
        value:
          point.hitRate == null ? "—" : formatHitRatePercent(point.hitRate),
      },
    ];

    return (
      <div className="min-w-[208px] rounded-xl border border-strong bg-surface px-3.5 py-2.5 text-xs text-fg-1 shadow-surface-lg">
        <p className="m-0 mb-2 whitespace-nowrap font-semibold">{heading}</p>
        <div className="grid grid-cols-[auto_1fr] gap-x-5 gap-y-1">
          {rows.map((row) => (
            <div key={row.key} className="contents">
              <span
                className={cn(
                  "whitespace-nowrap",
                  row.key === metric
                    ? "font-medium text-fg-1"
                    : "text-fg-2",
                )}
              >
                {row.label}
              </span>
              <span
                className={cn(
                  "whitespace-nowrap text-right font-medium tabular-nums",
                  row.key === metric ? "text-action-text" : "text-fg-1",
                )}
              >
                {row.value}
              </span>
            </div>
          ))}
        </div>
      </div>
    );
  }, [metric, metricLabel, money]);

  const Chart = chartType === "bar" ? BarChart : AreaChart;
  const chartHeight = embedded ? 140 : 215;
  const Container = embedded ? "div" : "section";

  const defaultStyleToggle = (
    <div
      role="group"
      aria-label="图表样式"
      className="inline-flex items-center rounded-md border border-border bg-subtle p-0.5"
    >
      <button
        type="button"
        aria-pressed={chartType === "bar"}
        title="柱状图"
        onClick={() => setChartType("bar")}
        className={cn(
          "inline-flex h-5 items-center gap-1 rounded px-1.5 text-[11px] transition-colors",
          chartType === "bar"
            ? "bg-surface font-medium text-fg-1 shadow-surface-sm"
            : "text-fg-3 hover:text-fg-1",
        )}
      >
        <BarChart3 className="h-3 w-3" />
        <span>柱状</span>
      </button>
      <button
        type="button"
        aria-pressed={chartType === "area"}
        title="曲线图"
        onClick={() => setChartType("area")}
        className={cn(
          "inline-flex h-5 items-center gap-1 rounded px-1.5 text-[11px] transition-colors",
          chartType === "area"
            ? "bg-surface font-medium text-fg-1 shadow-surface-sm"
            : "text-fg-3 hover:text-fg-1",
        )}
      >
        <TrendingUp className="h-3 w-3" />
        <span>曲线</span>
      </button>
    </div>
  );

  return (
    <Container
      aria-labelledby={embedded ? undefined : "usage-trend-title"}
      className={embedded ? "pt-2.5" : "px-4 pb-3.5 pt-4"}
    >
      <div
        className={cn(
          "flex flex-wrap items-center justify-between gap-2",
          embedded ? "mb-1.5" : "mb-3 items-start",
        )}
      >
        {embedded ? (
          <h4 className="m-0 text-xs font-semibold text-fg-2">
            {metricLabel} · {effectivePlan.label}
          </h4>
        ) : (
          <div>
            <h2
              id="usage-trend-title"
              className="m-0 text-[13px] font-semibold text-fg-1"
            >
              {metricLabel} · {effectivePlan.label}
            </h2>
            <p className="m-0 mt-0.5 flex flex-wrap items-center gap-x-2 text-xs tabular-nums text-fg-3">
              <span>{rangeSummary}</span>
              {peakPoint && (
                <span>
                  · 峰值 {peakPoint.shortInterval}（
                  {formatCompactMetric(peakPoint)}）
                </span>
              )}
            </p>
          </div>
        )}

        <div className="flex shrink-0 items-center gap-2">
          {!embedded && onBackToHeatmap && (
            <button
              type="button"
              onClick={onBackToHeatmap}
              className="inline-flex h-6 items-center gap-1 rounded-md border border-border bg-surface px-2 text-[11px] font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
            >
              <Grid3X3 aria-hidden="true" className="h-3 w-3" />
              <span>全部热力图</span>
            </button>
          )}
          {!embedded && headerActions ? headerActions : defaultStyleToggle}
        </div>
      </div>

      {isArchivedHourlyEmpty ? (
        <div className="mt-2 flex items-start gap-2 rounded-lg border border-border bg-subtle px-3 py-2.5 text-xs text-fg-2">
          <Info
            aria-hidden="true"
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-fg-3"
          />
          <div>
            <div className="font-medium text-fg-1">
              该日期仅保留按日汇总数据
            </div>
            <p className="m-0 mt-0.5 text-fg-3">
              {embedded
                ? "历史归档数据不包含分小时明细，上方已展示当日汇总。按住 Shift 点击相邻日期可查看连续多日按天趋势。"
                : "历史归档数据不包含分小时明细，上方已展示当日汇总。可切换到多日区间或“全部”热力图查看按天趋势。"}
            </p>
          </div>
        </div>
      ) : (
        <div
          ref={chartBoxRef}
          className="mt-1 w-full"
          style={{ height: chartHeight }}
        >
          {isLoading ? (
            <div
              aria-label="正在加载趋势图"
              className="flex h-full items-end gap-2 px-4 pb-6 pt-3"
            >
              {SKELETON_BAR_HEIGHTS.map((pct, idx) => (
                <div
                  key={idx}
                  className="flex h-full flex-1 flex-col justify-end"
                >
                  <span
                    className="skeleton-block w-full rounded-t"
                    style={{ height: `${pct}%` }}
                  />
                </div>
              ))}
            </div>
          ) : chartData.length === 0 ? (
            <div className="flex h-full items-center justify-center text-xs text-fg-3">
              该时间区间暂无用量数据
            </div>
          ) : chartWidth > 0 ? (
            <Chart
              width={chartWidth}
              height={chartHeight}
              data={renderedChartData}
              margin={{
                top: showBarTopLabels ? 18 : 6,
                right: 8,
                left: 0,
                bottom: 0,
              }}
            >
              <CartesianGrid
                vertical={false}
                stroke="var(--chart-grid)"
                strokeWidth={1}
              />
              <XAxis
                dataKey="xKey"
                axisLine={false}
                tickLine={false}
                tick={AXIS_TICK}
                tickMargin={6}
                minTickGap={14}
                tickFormatter={(value) =>
                  formatUsageTrendTickLabel(String(value), chartData)
                }
                allowDuplicatedCategory={false}
              />
              <YAxis
                width={52}
                axisLine={false}
                tickLine={false}
                tick={AXIS_TICK}
                tickCount={4}
                domain={metric === "hitRate" ? [hitRateFloor, 1] : undefined}
                tickFormatter={formatYTick}
              />
              <Tooltip
                content={renderTooltip}
                cursor={
                  chartType === "bar"
                    ? { fill: "var(--bg-subtle)" }
                    : { stroke: "var(--text-3)", strokeDasharray: "3 3" }
                }
              />
              {chartType === "bar" ? (
                <Bar
                  dataKey={dataKey}
                  name={metricLabel}
                  fill="var(--chart-usage)"
                  radius={[3, 3, 0, 0]}
                  maxBarSize={36}
                  isAnimationActive={!prefersReducedMotion}
                  animationBegin={0}
                  animationDuration={320}
                  animationEasing="ease-out"
                >
                  {showBarTopLabels && (
                    <LabelList
                      dataKey={dataKey}
                      position="top"
                      offset={5}
                      formatter={formatBarTopLabel}
                      style={{
                        fill: "var(--text-3)",
                        fontSize: 10,
                        fontVariantNumeric: "tabular-nums",
                      }}
                    />
                  )}
                </Bar>
              ) : (
                <Area
                  type="monotone"
                  dataKey={dataKey}
                  name={metricLabel}
                  stroke="var(--chart-usage)"
                  strokeWidth={2}
                  fill="var(--chart-usage)"
                  fillOpacity={0.18}
                  dot={chartData.length <= 2 ? { r: 3 } : false}
                  activeDot={{ r: 4 }}
                  isAnimationActive={!prefersReducedMotion}
                  animationBegin={0}
                  animationDuration={320}
                  animationEasing="ease-out"
                />
              )}
            </Chart>
          ) : null}
        </div>
      )}
    </Container>
  );
}
