import type { UsageRangePreset, UsageRangeSelection } from "@/types/usage";

const DAY_SECONDS = 24 * 60 * 60;

export interface ResolvedUsageRange {
  startDate: number | undefined;
  endDate: number;
}

export const PRESET_ORDER: UsageRangePreset[] = [
  "all",
  "today",
  "7d",
  "30d",
  "90d",
  "this_year",
];

function getStartOfLocalDayTs(nowMs: number): number {
  const date = new Date(nowMs);
  return Math.floor(
    new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime() /
      1000,
  );
}

function getLookbackDayStartTs(dayCount: number, nowMs: number): number {
  const now = new Date(nowMs);
  // Construct by local calendar year/month/day to remain DST-safe
  const start = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate() - (dayCount - 1),
  );
  return Math.floor(start.getTime() / 1000);
}

function getStartOfYearTs(nowMs: number): number {
  const now = new Date(nowMs);
  return Math.floor(new Date(now.getFullYear(), 0, 1).getTime() / 1000);
}

export function resolveUsageRange(
  selection: UsageRangeSelection,
  nowMs: number = Date.now(),
): ResolvedUsageRange {
  const endDate = Math.floor(nowMs / 1000);

  switch (selection.preset) {
    case "all":
      return { startDate: undefined, endDate };
    case "today":
      return { startDate: getStartOfLocalDayTs(nowMs), endDate };
    case "7d":
      return { startDate: getLookbackDayStartTs(7, nowMs), endDate };
    case "30d":
      return { startDate: getLookbackDayStartTs(30, nowMs), endDate };
    case "90d":
      return { startDate: getLookbackDayStartTs(90, nowMs), endDate };
    case "this_year":
      return { startDate: getStartOfYearTs(nowMs), endDate };
    case "custom": {
      const startDate = selection.customStartDate ?? endDate - DAY_SECONDS;
      const resolvedEnd = selection.liveEndTime
        ? endDate
        : (selection.customEndDate ?? endDate);
      return {
        startDate,
        endDate: resolvedEnd,
      };
    }
  }
}

export function getUsageRangePresetLabel(preset: UsageRangePreset): string {
  switch (preset) {
    case "all":
      return "全部";
    case "today":
      return "今天";
    case "7d":
      return "近 7 天";
    case "30d":
      return "近 30 天";
    case "90d":
      return "近 90 天";
    case "this_year":
      return "今年";
    case "custom":
      return "自定义区间";
  }
}

export function formatUsageRangeTriggerLabel(
  selection: UsageRangeSelection,
  nowMs: number = Date.now(),
): string {
  if (selection.preset !== "custom") {
    return getUsageRangePresetLabel(selection.preset);
  }
  const { startDate, endDate } = resolveUsageRange(selection, nowMs);
  const start = new Date((startDate ?? endDate) * 1000);
  const end = new Date(endDate * 1000);
  const sameYear = start.getFullYear() === end.getFullYear();
  const fmt = (d: Date, includeYear: boolean) => {
    const y = d.getFullYear();
    const m = String(d.getMonth() + 1).padStart(2, "0");
    const day = String(d.getDate()).padStart(2, "0");
    return includeYear ? `${y}/${m}/${day}` : `${m}/${day}`;
  };
  const sameDay =
    sameYear &&
    start.getMonth() === end.getMonth() &&
    start.getDate() === end.getDate();

  if (sameDay && !selection.liveEndTime) {
    return fmt(start, true);
  }
  if (selection.liveEndTime) {
    return `${fmt(start, true)} → 现在`;
  }
  return `${fmt(start, !sameYear)} - ${fmt(end, !sameYear)}`;
}

export type TrendBucketUnit = "minute" | "hour" | "day" | "week" | "month";

export interface TrendBucketPlan {
  unit: TrendBucketUnit;
  /** Sub-day bucket width in seconds passed to backend; null means daily backend fetch */
  requestBucketSeconds: number | null;
  /** Step size in `unit` (e.g. 5/10/15/30 min, 1/2/3 hour, 1 day/week/month) */
  step: number;
  /** Human-readable Chinese distribution label for headings */
  label: string;
  /** Short interval text for subtitles */
  stepText: string;
}

/** Inclusive local calendar day count covered by [startDate, endDate] (unix seconds) */
export function countSpanCalendarDays(
  startDate: number,
  endDate: number,
): number {
  const s = new Date(Math.min(startDate, endDate) * 1000);
  const e = new Date(Math.max(startDate, endDate) * 1000);
  const sUtc = Date.UTC(s.getFullYear(), s.getMonth(), s.getDate());
  const eUtc = Date.UTC(e.getFullYear(), e.getMonth(), e.getDate());
  return Math.max(1, Math.round((eUtc - sUtc) / (DAY_SECONDS * 1000)) + 1);
}

/**
 * Partition any time span [startDate, endDate] into a clean, readable number of
 * time segments (typically 7–60 segments) so users can inspect token usage per window.
 */
export function chooseTrendBucketPlan(
  startDate: number,
  endDate: number,
): TrendBucketPlan {
  const duration = Math.max(endDate - startDate, 0);

  if (duration <= 60 * 60) {
    return {
      unit: "minute",
      requestBucketSeconds: 5 * 60,
      step: 5,
      label: "按 5 分钟分布",
      stepText: "每 5 分钟",
    };
  }
  if (duration <= 2 * 60 * 60) {
    return {
      unit: "minute",
      requestBucketSeconds: 10 * 60,
      step: 10,
      label: "按 10 分钟分布",
      stepText: "每 10 分钟",
    };
  }
  if (duration <= 4 * 60 * 60) {
    return {
      unit: "minute",
      requestBucketSeconds: 15 * 60,
      step: 15,
      label: "按 15 分钟分布",
      stepText: "每 15 分钟",
    };
  }
  if (duration <= 8 * 60 * 60) {
    return {
      unit: "minute",
      requestBucketSeconds: 30 * 60,
      step: 30,
      label: "按 30 分钟分布",
      stepText: "每 30 分钟",
    };
  }
  if (duration <= DAY_SECONDS) {
    return {
      unit: "hour",
      requestBucketSeconds: 60 * 60,
      step: 1,
      label: "按小时分布",
      stepText: "每 1 小时",
    };
  }
  if (duration <= 2 * DAY_SECONDS) {
    return {
      unit: "hour",
      requestBucketSeconds: 2 * 60 * 60,
      step: 2,
      label: "按 2 小时分布",
      stepText: "每 2 小时",
    };
  }
  if (duration <= 3 * DAY_SECONDS) {
    return {
      unit: "hour",
      requestBucketSeconds: 3 * 60 * 60,
      step: 3,
      label: "按 3 小时分布",
      stepText: "每 3 小时",
    };
  }

  const calendarDays = countSpanCalendarDays(startDate, endDate);
  if (calendarDays <= 60) {
    return {
      unit: "day",
      requestBucketSeconds: null,
      step: 1,
      label: "按天分布",
      stepText: "每天",
    };
  }
  if (calendarDays <= 365) {
    return {
      unit: "week",
      requestBucketSeconds: null,
      step: 1,
      label: "按周分布",
      stepText: "每周",
    };
  }
  return {
    unit: "month",
    requestBucketSeconds: null,
    step: 1,
    label: "按月分布",
    stepText: "每月",
  };
}

/**
 * Large preset ranges (all, 90d, this_year when >45 days) default to the heatmap;
 * shorter spans (today, 7d, 30d) and user-defined custom ranges default to bar/curve charts.
 */
export function isLargeHeatmapRange(
  selection: UsageRangeSelection,
  nowMs: number = Date.now(),
): boolean {
  if (selection.preset === "all") return true;
  if (selection.preset === "custom") return false;
  const resolved = resolveUsageRange(selection, nowMs);
  if (resolved.startDate == null) return true;
  return countSpanCalendarDays(resolved.startDate, resolved.endDate) > 45;
}

/** Whether a range spans at least 2 calendar days and can be viewed as a daily heatmap */
export function canShowHeatmapForRange(
  selection: UsageRangeSelection,
  nowMs: number = Date.now(),
): boolean {
  if (selection.preset === "all") return true;
  const resolved = resolveUsageRange(selection, nowMs);
  if (resolved.startDate == null) return true;
  return countSpanCalendarDays(resolved.startDate, resolved.endDate) >= 2;
}

export interface PreviousUsageRange {
  range: UsageRangeSelection;
  /** Human-readable comparison prefix, e.g. "较昨日同期", "较上 7 天" */
  label: string;
}

/**
 * Resolve the immediately preceding comparison window of matching duration
 * for period-over-period delta badges on core KPI cards. Returns `null` for `"all"`.
 */
export function resolvePreviousUsageRange(
  selection: UsageRangeSelection,
  nowMs: number = Date.now(),
): PreviousUsageRange | null {
  if (selection.preset === "all") return null;

  const resolved = resolveUsageRange(selection, nowMs);
  if (resolved.startDate == null) return null;

  const { startDate, endDate } = resolved;
  const duration = Math.max(endDate - startDate, 0);

  if (selection.preset === "today") {
    const now = new Date(nowMs);
    const yesterdayStart = Math.floor(
      new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1).getTime() /
        1000,
    );
    const yesterdayEnd = Math.min(startDate - 1, yesterdayStart + Math.max(duration, 60));
    return {
      range: {
        preset: "custom",
        customStartDate: yesterdayStart,
        customEndDate: Math.max(yesterdayStart, yesterdayEnd),
        liveEndTime: false,
      },
      label: "较昨日同期",
    };
  }

  if (selection.preset === "this_year") {
    const now = new Date(nowMs);
    const prevYear = now.getFullYear() - 1;
    const prevYearStart = Math.floor(new Date(prevYear, 0, 1).getTime() / 1000);
    // Clamp month/day gracefully for leap day (Feb 29 -> Feb 28)
    const maxDayInPrevMonth = new Date(prevYear, now.getMonth() + 1, 0).getDate();
    const prevYearEnd = Math.floor(
      new Date(
        prevYear,
        now.getMonth(),
        Math.min(now.getDate(), maxDayInPrevMonth),
        now.getHours(),
        now.getMinutes(),
        now.getSeconds(),
      ).getTime() / 1000,
    );
    return {
      range: {
        preset: "custom",
        customStartDate: prevYearStart,
        customEndDate: Math.max(prevYearStart, prevYearEnd),
        liveEndTime: false,
      },
      label: "较去年同期",
    };
  }

  const prevEnd = startDate - 1;
  const prevStart = prevEnd - Math.max(duration, 1);

  const label =
    selection.preset === "7d"
      ? "较上 7 天"
      : selection.preset === "30d"
        ? "较上 30 天"
        : selection.preset === "90d"
          ? "较上 90 天"
          : "较上周期";

  return {
    range: {
      preset: "custom",
      customStartDate: prevStart,
      customEndDate: prevEnd,
      liveEndTime: false,
    },
    label,
  };
}

const VALID_PRESETS: ReadonlySet<string> = new Set([
  ...PRESET_ORDER,
  "custom",
]);

/** Safely deserialize a persisted `UsageRangeSelection` from localStorage. */
export function parseStoredUsageRange(
  raw: string | null | undefined,
): UsageRangeSelection {
  if (!raw) return { preset: "all" };
  try {
    const parsed = JSON.parse(raw) as Partial<UsageRangeSelection> | null;
    if (!parsed || typeof parsed !== "object" || !parsed.preset) {
      return { preset: "all" };
    }
    if (!VALID_PRESETS.has(parsed.preset)) {
      return { preset: "all" };
    }
    if (parsed.preset !== "custom") {
      return { preset: parsed.preset };
    }
    const start =
      typeof parsed.customStartDate === "number" &&
      Number.isFinite(parsed.customStartDate) &&
      parsed.customStartDate > 0
        ? Math.floor(parsed.customStartDate)
        : undefined;
    const end =
      typeof parsed.customEndDate === "number" &&
      Number.isFinite(parsed.customEndDate) &&
      parsed.customEndDate > 0
        ? Math.floor(parsed.customEndDate)
        : undefined;
    if (start == null) {
      return { preset: "all" };
    }
    const liveEndTime = Boolean(parsed.liveEndTime);
    if (!liveEndTime && (end == null || end < start)) {
      return { preset: "all" };
    }
    return {
      preset: "custom",
      customStartDate: start,
      customEndDate: liveEndTime ? undefined : end,
      liveEndTime,
    };
  } catch {
    return { preset: "all" };
  }
}
