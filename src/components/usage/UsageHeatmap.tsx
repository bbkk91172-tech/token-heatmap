import {
  Fragment,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { ChevronDown, X } from "lucide-react";
import { useAppSettings } from "@/context/AppSettingsContext";
import { useUsageFirstDate, useUsageTrends } from "@/lib/query/usage";
import { resolveUsageRange } from "@/lib/usageRange";
import { cn } from "@/lib/utils";
import type { UsageMetric, UsageRangeSelection } from "@/types/usage";
import {
  fmtInt,
  formatHitRatePercent,
  formatTokensCompact,
  formatTokensShortZh,
  hitRateOf,
  parseFiniteNumber,
  parseTrendDate,
  type UsageTrendStatLike,
} from "./format";
import { UsageTrendChart } from "./LazyUsageTrendChart";
import { UsageTooltipCard } from "./UsageTooltipCard";

export const WEEKS = 53;
const DAY_MS = 24 * 60 * 60 * 1000;
const LEVELS = [0, 1, 2, 3, 4] as const;
const FIRST_LABEL_MIN_COLUMNS = 3;
const WEEKDAY_LABELS = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

export interface UsageHeatmapProps {
  metric: UsageMetric;
  range?: UsageRangeSelection;
  appType?: string;
  model?: string;
  onApplyRange?: (selection: UsageRangeSelection) => void;
  headerActions?: ReactNode;
}

interface DayCell {
  key: string;
  date: Date;
  value: number | null;
  hitRate: number | null;
  tokens: number;
  requests: number;
  cost: number;
  future: boolean;
}

interface SpanGrid {
  start: Date;
  end: Date;
  weeks: DayCell[][];
  monthLabels: (number | null)[];
  totals: { tokens: number; requests: number; cost: number };
}

interface HoverState {
  cell: DayCell;
  x: number;
  y: number;
}

export interface HeatmapDayRange {
  start: Date;
  end: Date;
}

export interface HeatmapSelectionState {
  selectedRange: HeatmapDayRange | null;
  rangeAnchor: Date | null;
}

export interface HeatmapRangeSummary {
  days: number;
  activeDays: number;
  tokens: number;
  requests: number;
  cost: number;
  hitRate: number | null;
}

export function startOfDay(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

export function dayKey(date: Date): string {
  return `${date.getFullYear()}-${date.getMonth() + 1}-${date.getDate()}`;
}

/** Monday = 0 ... Sunday = 6 */
function weekdayIndex(date: Date): number {
  return (date.getDay() + 6) % 7;
}

function daysBetween(from: Date, to: Date): number {
  return Math.round(
    (Date.UTC(to.getFullYear(), to.getMonth(), to.getDate()) -
      Date.UTC(from.getFullYear(), from.getMonth(), from.getDate())) /
      DAY_MS,
  );
}

function addDays(date: Date, days: number): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days);
}

/** Monday starting the index-th 53-week span (0 = most recent 53 weeks ending this week) */
export function spanStart(today: Date, index: number): Date {
  const thisMonday = addDays(today, -weekdayIndex(today));
  return addDays(thisMonday, -((WEEKS - 1) * 7 + index * WEEKS * 7));
}

export function spanCountFor(
  firstDate: string | null | undefined,
  today: Date,
): number {
  const match = firstDate ? /^(\d{4})-(\d{2})-(\d{2})$/.exec(firstDate) : null;
  if (!match) return 1;
  const first = new Date(
    Number(match[1]),
    Number(match[2]) - 1,
    Number(match[3]),
  );
  const before = daysBetween(first, spanStart(today, 0));
  return before > 0 ? 1 + Math.ceil(before / (WEEKS * 7)) : 1;
}

function metricValue(
  stat: UsageTrendStatLike,
  metric: Exclude<UsageMetric, "hitRate">,
): number {
  if (metric === "requests") return stat.requestCount ?? 0;
  if (metric === "cost") return parseFiniteNumber(stat.totalCost) ?? 0;
  return (
    stat.totalInputTokens +
    stat.totalOutputTokens +
    stat.totalCacheCreationTokens +
    stat.totalCacheReadTokens
  );
}

export function normalizeHeatmapRange(a: Date, b: Date): HeatmapDayRange {
  const start = startOfDay(a);
  const end = startOfDay(b);
  return start.getTime() <= end.getTime()
    ? { start, end }
    : { start: end, end: start };
}

export function resolveHeatmapDayClick(
  current: HeatmapSelectionState,
  rawDate: Date,
  shiftKey: boolean,
): HeatmapSelectionState {
  const clicked = startOfDay(rawDate);

  if (shiftKey) {
    const anchor = current.rangeAnchor ?? current.selectedRange?.start ?? null;
    if (anchor) {
      return {
        selectedRange: normalizeHeatmapRange(anchor, clicked),
        rangeAnchor: anchor,
      };
    }
    return {
      selectedRange: { start: clicked, end: clicked },
      rangeAnchor: clicked,
    };
  }

  if (
    current.selectedRange &&
    daysBetween(current.selectedRange.start, current.selectedRange.end) === 0 &&
    dayKey(current.selectedRange.start) === dayKey(clicked)
  ) {
    return {
      selectedRange: null,
      rangeAnchor: null,
    };
  }

  return {
    selectedRange: { start: clicked, end: clicked },
    rangeAnchor: clicked,
  };
}

function isShiftKeyboardEvent(event: KeyboardEvent): boolean {
  return (
    event.key === "Shift" ||
    event.code === "ShiftLeft" ||
    event.code === "ShiftRight"
  );
}

export function isDayInHeatmapRange(
  date: Date,
  range: HeatmapDayRange | null,
): boolean {
  if (!range) return false;
  const target = startOfDay(date).getTime();
  return (
    target >= startOfDay(range.start).getTime() &&
    target <= startOfDay(range.end).getTime()
  );
}

export function isHeatmapRangeEndpoint(
  date: Date,
  range: HeatmapDayRange | null,
): boolean {
  if (!range) return false;
  const target = startOfDay(date).getTime();
  return (
    target === startOfDay(range.start).getTime() ||
    target === startOfDay(range.end).getTime()
  );
}

/**
 * Build inclusive local day range selection [00:00:00, 23:59:59] in unix seconds
 * so backend rollup bounds match cleanly.
 */
export function buildHeatmapUsageSelection(
  range: HeatmapDayRange,
): UsageRangeSelection {
  const { start, end } = normalizeHeatmapRange(range.start, range.end);
  const customStartDate = Math.floor(
    new Date(
      start.getFullYear(),
      start.getMonth(),
      start.getDate(),
      0,
      0,
      0,
    ).getTime() / 1000,
  );
  const customEndDate = Math.floor(
    new Date(
      end.getFullYear(),
      end.getMonth(),
      end.getDate(),
      23,
      59,
      59,
    ).getTime() / 1000,
  );
  return {
    preset: "custom",
    customStartDate,
    customEndDate,
    liveEndTime: false,
  };
}

export function summarizeHeatmapRange(
  range: HeatmapDayRange,
  byDay: ReadonlyMap<string, UsageTrendStatLike>,
  today: Date = startOfDay(new Date()),
): HeatmapRangeSummary {
  const normalized = normalizeHeatmapRange(range.start, range.end);
  const normalizedToday = startOfDay(today);
  const limit =
    normalized.end.getTime() <= normalizedToday.getTime()
      ? normalized.end
      : normalizedToday;

  let days = 0;
  let activeDays = 0;
  let tokens = 0;
  let requests = 0;
  let cost = 0;
  let cacheRead = 0;
  let cacheable = 0;

  for (
    let cursor = normalized.start;
    cursor.getTime() <= limit.getTime();
    cursor = addDays(cursor, 1)
  ) {
    days += 1;
    const stat = byDay.get(dayKey(cursor));
    if (!stat) continue;
    const dayTokens = metricValue(stat, "tokens");
    const dayRequests = stat.requestCount ?? 0;
    tokens += dayTokens;
    requests += dayRequests;
    cost += metricValue(stat, "cost");
    cacheRead += stat.totalCacheReadTokens;
    cacheable +=
      stat.totalInputTokens +
      stat.totalCacheCreationTokens +
      stat.totalCacheReadTokens;
    if (dayRequests > 0 || dayTokens > 0) {
      activeDays += 1;
    }
  }

  return {
    days: Math.max(days, 1),
    activeDays,
    tokens,
    requests,
    cost,
    hitRate: cacheable > 0 ? cacheRead / cacheable : null,
  };
}

function heatValue(
  stat: UsageTrendStatLike | undefined,
  metric: UsageMetric,
): number | null {
  if (!stat) return null;
  if (metric === "hitRate") return hitRateOf(stat);
  const value = metricValue(stat, metric);
  return value > 0 ? value : null;
}

function buildThresholds(values: (number | null)[]): number[] {
  const sorted = values
    .filter((v): v is number => v != null)
    .sort((a, b) => a - b);
  if (sorted.length === 0) return [Infinity, Infinity, Infinity];
  const at = (q: number) =>
    sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * q))];
  return [at(0.25), at(0.5), at(0.75)];
}

function levelOf(value: number | null, thresholds: number[]): number {
  if (value == null) return 0;
  if (value <= thresholds[0]) return 1;
  if (value <= thresholds[1]) return 2;
  if (value <= thresholds[2]) return 3;
  return 4;
}

function cellStyle(level: number) {
  return level === 0
    ? undefined
    : { backgroundColor: `var(--heat-${level})` };
}

/** Month label placed on the column containing the 1st of the month (plus col 0 if >= 3 cols away) */
export function monthLabelsOf(
  weeks: { date: Date; future?: boolean }[][],
): (number | null)[] {
  const labels = weeks.map((column) => {
    const first = column.find(
      (cell) => !cell.future && cell.date.getDate() === 1,
    );
    return first ? first.date.getMonth() + 1 : null;
  });
  if (labels.length > 0 && labels[0] == null) {
    const next = labels.findIndex((label) => label != null);
    if (next === -1 || next >= FIRST_LABEL_MIN_COLUMNS) {
      const firstVisible =
        weeks[0].find((cell) => !cell.future) ?? weeks[0][0];
      labels[0] = firstVisible.date.getMonth() + 1;
    }
  }
  return labels;
}

function formatZhShortDate(date: Date): string {
  return `${date.getFullYear()}年${date.getMonth() + 1}月${date.getDate()}日`;
}

function formatZhFullDate(date: Date): string {
  const wd = WEEKDAY_LABELS[weekdayIndex(date)];
  return `${formatZhShortDate(date)} ${wd}`;
}

function buildSpan(
  index: number,
  byDay: Map<string, UsageTrendStatLike>,
  metric: UsageMetric,
  today: Date,
): SpanGrid {
  const start = spanStart(today, index);
  const end = index === 0 ? today : addDays(spanStart(today, index - 1), -1);
  const weeks: DayCell[][] = [];
  const totals = { tokens: 0, requests: 0, cost: 0 };

  for (let w = 0; w < WEEKS; w++) {
    const column: DayCell[] = [];
    for (let d = 0; d < 7; d++) {
      const date = addDays(start, w * 7 + d);
      const stat = byDay.get(dayKey(date));
      const future = date.getTime() > today.getTime();
      const cell: DayCell = {
        key: dayKey(date),
        date,
        value: future ? null : heatValue(stat, metric),
        hitRate: stat ? hitRateOf(stat) : null,
        tokens: stat && !future ? metricValue(stat, "tokens") : 0,
        requests: stat && !future ? (stat.requestCount ?? 0) : 0,
        cost: stat && !future ? metricValue(stat, "cost") : 0,
        future,
      };
      totals.tokens += cell.tokens;
      totals.requests += cell.requests;
      totals.cost += cell.cost;
      column.push(cell);
    }
    weeks.push(column);
  }

  return { start, end, weeks, monthLabels: monthLabelsOf(weeks), totals };
}

function buildScopedSpans(
  rangeStart: Date,
  rangeEnd: Date,
  byDay: Map<string, UsageTrendStatLike>,
  metric: UsageMetric,
): SpanGrid[] {
  const normalizedStart = startOfDay(rangeStart);
  const normalizedEnd = startOfDay(rangeEnd);
  const effectiveStart =
    normalizedStart.getTime() <= normalizedEnd.getTime()
      ? normalizedStart
      : normalizedEnd;
  const effectiveEnd =
    normalizedStart.getTime() <= normalizedEnd.getTime()
      ? normalizedEnd
      : normalizedStart;

  const gridStart = addDays(effectiveStart, -weekdayIndex(effectiveStart));
  const gridEnd = addDays(effectiveEnd, 6 - weekdayIndex(effectiveEnd));
  const totalWeeks = Math.max(
    1,
    Math.round((daysBetween(gridStart, gridEnd) + 1) / 7),
  );

  const spans: SpanGrid[] = [];
  let chunkEndWeek = totalWeeks; // exclusive week offset from gridStart

  while (chunkEndWeek > 0) {
    const chunkStartWeek = Math.max(0, chunkEndWeek - WEEKS);
    const weekCount = chunkEndWeek - chunkStartWeek;
    const chunkMonday = addDays(gridStart, chunkStartWeek * 7);
    const chunkSunday = addDays(chunkMonday, weekCount * 7 - 1);

    const spanStartDate =
      chunkMonday.getTime() < effectiveStart.getTime()
        ? effectiveStart
        : chunkMonday;
    const spanEndDate =
      chunkSunday.getTime() > effectiveEnd.getTime()
        ? effectiveEnd
        : chunkSunday;

    const weeks: DayCell[][] = [];
    const totals = { tokens: 0, requests: 0, cost: 0 };

    for (let w = 0; w < weekCount; w++) {
      const column: DayCell[] = [];
      for (let d = 0; d < 7; d++) {
        const date = addDays(chunkMonday, w * 7 + d);
        const stat = byDay.get(dayKey(date));
        const outside =
          date.getTime() < effectiveStart.getTime() ||
          date.getTime() > effectiveEnd.getTime();
        const cell: DayCell = {
          key: dayKey(date),
          date,
          value: outside ? null : heatValue(stat, metric),
          hitRate: stat && !outside ? hitRateOf(stat) : null,
          tokens: stat && !outside ? metricValue(stat, "tokens") : 0,
          requests: stat && !outside ? (stat.requestCount ?? 0) : 0,
          cost: stat && !outside ? metricValue(stat, "cost") : 0,
          future: outside,
        };
        totals.tokens += cell.tokens;
        totals.requests += cell.requests;
        totals.cost += cell.cost;
        column.push(cell);
      }
      weeks.push(column);
    }

    spans.push({
      start: spanStartDate,
      end: spanEndDate,
      weeks,
      monthLabels: monthLabelsOf(weeks),
      totals,
    });

    chunkEndWeek = chunkStartWeek;
  }

  return spans;
}

function useHeatmapDailyTrends(
  range: UsageRangeSelection,
  filters: {
    appType?: string;
    model?: string;
  },
) {
  const isAllTime = range.preset === "all";
  const firstDateQuery = useUsageFirstDate(filters, { enabled: isAllTime });
  const today = startOfDay(new Date());

  const resolvedScoped = useMemo(() => {
    if (isAllTime) return null;
    const r = resolveUsageRange(range);
    const startTs = r.startDate ?? r.endDate;
    const rawStart = startOfDay(new Date(startTs * 1000));
    const rawEnd = startOfDay(new Date(r.endDate * 1000));
    const clampedEnd = rawEnd.getTime() > today.getTime() ? today : rawEnd;
    const clampedStart =
      rawStart.getTime() > clampedEnd.getTime() ? clampedEnd : rawStart;
    return {
      start: clampedStart,
      end: clampedEnd,
      startKey: dayKey(clampedStart),
      endKey: dayKey(clampedEnd),
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    isAllTime,
    range.preset,
    range.customStartDate,
    range.customEndDate,
    range.liveEndTime,
    dayKey(today),
  ]);

  const spanCount = isAllTime
    ? firstDateQuery.isSuccess
      ? spanCountFor(firstDateQuery.data, today)
      : firstDateQuery.isError
        ? 1
        : null
    : 1;

  const earliestSpanMonday = spanStart(today, (spanCount ?? 1) - 1);
  const allStartKey = dayKey(earliestSpanMonday);

  const selection = useMemo<UsageRangeSelection>(() => {
    if (!isAllTime && resolvedScoped) {
      const startSec = Math.floor(resolvedScoped.start.getTime() / 1000);
      const endDateObj = new Date(
        resolvedScoped.end.getFullYear(),
        resolvedScoped.end.getMonth(),
        resolvedScoped.end.getDate(),
        23,
        59,
        59,
      );
      const endSec = Math.floor(endDateObj.getTime() / 1000);
      // Ensure >24h span so backend always returns daily buckets for heatmap cells
      const safeStart =
        endSec - startSec <= 24 * 60 * 60 ? startSec - 24 * 60 * 60 : startSec;
      return {
        preset: "custom",
        customStartDate: safeStart,
        customEndDate: endSec,
        liveEndTime: false,
      };
    }
    return {
      preset: "custom",
      customStartDate: Math.floor(
        spanStart(startOfDay(new Date()), (spanCount ?? 1) - 1).getTime() /
          1000,
      ),
      liveEndTime: true,
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isAllTime, allStartKey, resolvedScoped?.startKey, resolvedScoped?.endKey]);

  const trendsQuery = useUsageTrends(selection, filters, {
    enabled: isAllTime ? spanCount != null : true,
  });

  return {
    isAllTime,
    scopedBounds: resolvedScoped,
    spanCount: spanCount ?? 1,
    trends: trendsQuery.data,
    isLoading:
      (isAllTime && firstDateQuery.isPending && !firstDateQuery.isError) ||
      trendsQuery.isLoading,
  };
}

export function UsageHeatmap({
  metric,
  range = { preset: "all" },
  appType,
  model,
  onApplyRange,
  headerActions,
}: UsageHeatmapProps) {
  const { money } = useAppSettings();
  const sectionRef = useRef<HTMLElement>(null);
  const [hover, setHover] = useState<HoverState | null>(null);
  const [showEarlier, setShowEarlier] = useState(false);
  const [rangeAnchor, setRangeAnchor] = useState<Date | null>(null);
  const [selectedRange, setSelectedRange] = useState<HeatmapDayRange | null>(
    null,
  );
  const [closingRange, setClosingRange] = useState<HeatmapDayRange | null>(
    null,
  );
  const shiftPressedRef = useRef(false);
  const pointerDownShiftCellRef = useRef<string | null>(null);
  const [isShiftPressed, setIsShiftPressed] = useState(false);

  const syncShiftPressed = useCallback((pressed: boolean) => {
    shiftPressedRef.current = pressed;
    setIsShiftPressed((prev) => (prev === pressed ? prev : pressed));
  }, []);

  useEffect(() => {
    if (selectedRange != null || closingRange == null) return;
    const timer = window.setTimeout(() => setClosingRange(null), 240);
    return () => window.clearTimeout(timer);
  }, [selectedRange, closingRange]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (isShiftKeyboardEvent(event) || event.shiftKey) {
        syncShiftPressed(true);
      }
      if (event.key === "Escape" && selectedRange != null) {
        setClosingRange(selectedRange);
        setSelectedRange(null);
        setRangeAnchor(null);
      }
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (isShiftKeyboardEvent(event) || !event.shiftKey) {
        syncShiftPressed(false);
      }
    };
    const onReset = () => {
      syncShiftPressed(false);
      pointerDownShiftCellRef.current = null;
    };
    const onVisibility = () => {
      if (document.hidden) onReset();
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onReset);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onReset);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [syncShiftPressed, selectedRange]);

  const showTooltip = (cell: DayCell, target: HTMLElement) => {
    const section = sectionRef.current;
    if (!section) return;
    const box = section.getBoundingClientRect();
    const rect = target.getBoundingClientRect();
    setHover({
      cell,
      x: rect.left + rect.width / 2 - box.left,
      y: rect.top - box.top,
    });
  };

  const { isAllTime, scopedBounds, spanCount, trends, isLoading } =
    useHeatmapDailyTrends(range, {
      appType,
      model,
    });

  // Reset inline drill-down drawer when outer date filter changes
  useEffect(() => {
    setSelectedRange(null);
    setClosingRange(null);
    setRangeAnchor(null);
    setShowEarlier(false);
  }, [
    range.preset,
    range.customStartDate,
    range.customEndDate,
    range.liveEndTime,
  ]);

  const heat = useMemo(() => {
    const byDay = new Map<string, UsageTrendStatLike>();
    for (const stat of trends ?? []) {
      const parsed = parseTrendDate(stat.date);
      if (!Number.isNaN(parsed.getTime())) {
        byDay.set(dayKey(parsed), stat);
      }
    }
    const today = startOfDay(new Date());
    const spans =
      !isAllTime && scopedBounds
        ? buildScopedSpans(scopedBounds.start, scopedBounds.end, byDay, metric)
        : Array.from({ length: spanCount }, (_, index) =>
            buildSpan(index, byDay, metric, today),
          );
    const nonFutureDays = spans
      .flatMap((span) => span.weeks.flat())
      .filter((cell) => !cell.future);
    const thresholds = buildThresholds(nonFutureDays.map((c) => c.value));

    return { spans, thresholds, byDay, today };
  }, [trends, metric, spanCount, isAllTime, scopedBounds]);

  const clearSelection = () => {
    if (selectedRange) {
      setClosingRange(selectedRange);
    }
    setSelectedRange(null);
    setRangeAnchor(null);
  };

  const handleDayClick = (rawDate: Date, shiftKey: boolean) => {
    const next = resolveHeatmapDayClick(
      { selectedRange, rangeAnchor },
      rawDate,
      shiftKey,
    );
    if (next.selectedRange == null) {
      clearSelection();
      return;
    }
    setClosingRange(null);
    setSelectedRange(next.selectedRange);
    setRangeAnchor(next.rangeAnchor);
  };

  const earlierCount = heat.spans.length - 1;
  const visibleSpans = showEarlier ? heat.spans : heat.spans.slice(0, 1);

  const isDrawerOpen = selectedRange != null;
  const displayedRange = selectedRange ?? closingRange;
  const previewRange =
    isShiftPressed && rangeAnchor && hover && !hover.cell.future
      ? normalizeHeatmapRange(rangeAnchor, hover.cell.date)
      : null;

  const drawerSelection = useMemo(
    () => (displayedRange ? buildHeatmapUsageSelection(displayedRange) : null),
    [displayedRange],
  );

  const drawerSummary = useMemo(
    () =>
      displayedRange
        ? summarizeHeatmapRange(displayedRange, heat.byDay, heat.today)
        : null,
    [displayedRange, heat.byDay, heat.today],
  );

  const drawerHeading =
    displayedRange && drawerSummary
      ? drawerSummary.days === 1
        ? formatZhFullDate(displayedRange.start)
        : `${formatZhShortDate(displayedRange.start)} – ${formatZhShortDate(displayedRange.end)}`
      : "";

  const drawerCostDigits =
    drawerSummary && drawerSummary.cost > 0 && drawerSummary.cost < 0.01
      ? 4
      : 2;

  return (
    <section
      ref={sectionRef}
      aria-labelledby="usage-heatmap-title"
      className="relative px-4 pb-3.5 pt-4"
    >
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <h2
            id="usage-heatmap-title"
            className="m-0 text-[13px] font-semibold text-fg-1"
          >
            每日热力图
          </h2>
          <p className="m-0 text-xs text-fg-3">
            点击日期查看当日分时趋势，按色阶对比每日用量强度
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-2.5">
          <span className="select-none text-xs text-fg-3">
            按住 Shift 点击可选择连续日期
          </span>
          {headerActions}
        </div>
      </div>

      {isLoading ? (
        <div
          aria-label="正在加载每日热力图"
          className="mt-3 select-none space-y-2.5"
        >
          <div className="flex items-center gap-2.5">
            <span className="skeleton-block h-4 w-40 rounded" />
            <span className="skeleton-block h-3.5 w-48 rounded" />
          </div>
          <div
            className="grid items-center gap-[3px]"
            style={{
              gridTemplateColumns: "max-content repeat(36, minmax(0, 1fr))",
            }}
          >
            <span />
            {Array.from({ length: 36 }).map((_, w) => (
              <span key={`sk-m-${w}`} className="h-4" />
            ))}
            {WEEKDAY_LABELS.map((label, d) => (
              <Fragment key={`sk-r-${d}`}>
                <span className="pr-1.5 text-[11px] leading-none text-fg-3">
                  {d % 2 === 0 ? label : ""}
                </span>
                {Array.from({ length: 36 }).map((_, w) => (
                  <span
                    key={`sk-${d}-${w}`}
                    className="skeleton-block aspect-square w-full rounded-[3px]"
                  />
                ))}
              </Fragment>
            ))}
          </div>
        </div>
      ) : (
        <div className="mt-3 select-none space-y-4">
          {visibleSpans.map((span) => {
            const colCount = span.weeks.length;
            const colTrack = colCount >= 45 ? "minmax(0, 1fr)" : "minmax(0, 22px)";
            const spanKey = `${dayKey(span.start)}-${dayKey(span.end)}-${range.preset}`;
            return (
              <div key={spanKey}>
                <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
                  <h3 className="m-0 text-[13px] font-semibold tabular-nums text-fg-1">
                    {`${formatZhShortDate(span.start)} – ${formatZhShortDate(span.end)}`}
                  </h3>
                  <span className="text-xs tabular-nums text-fg-3">
                    {formatTokensShortZh(span.totals.tokens)} Token ·{" "}
                    {formatTokensShortZh(span.totals.requests)} 次请求 ·{" "}
                    {money(span.totals.cost, 2)}
                  </span>
                </div>

                <div
                  className="mt-2 grid items-center gap-[3px]"
                  style={{
                    gridTemplateColumns: `max-content repeat(${colCount}, ${colTrack})`,
                  }}
                >
                <span />
                {span.weeks.map((_, w) => (
                  <span
                    key={`m-${w}`}
                    className="h-4 overflow-visible whitespace-nowrap text-[11px] leading-4 text-fg-3"
                  >
                    {span.monthLabels[w] != null
                      ? `${span.monthLabels[w]}月`
                      : ""}
                  </span>
                ))}

                {WEEKDAY_LABELS.map((label, d) => (
                  <Fragment key={`r-${d}`}>
                    <span className="pr-1.5 text-[11px] leading-none text-fg-3">
                      {d % 2 === 0 ? label : ""}
                    </span>
                    {span.weeks.map((column, colIdx) => {
                      const cell = column[d];
                      if (cell.future) {
                        return (
                          <div
                            key={cell.key}
                            aria-hidden="true"
                            className="aspect-square w-full rounded-[3px]"
                          />
                        );
                      }
                      const level = levelOf(cell.value, heat.thresholds);
                      const isSelected = isDayInHeatmapRange(
                        cell.date,
                        selectedRange,
                      );
                      const isEndpoint = isHeatmapRangeEndpoint(
                        cell.date,
                        selectedRange,
                      );
                      const isPreview =
                        previewRange != null &&
                        isDayInHeatmapRange(cell.date, previewRange) &&
                        !isSelected;
                      const cellCostDigits =
                        cell.cost > 0 && cell.cost < 0.01 ? 4 : 2;
                      const colDelayMs = Math.round(
                        (colIdx / Math.max(colCount - 1, 1)) * 220,
                      );
                      const baseStyle = cellStyle(level);

                      return (
                        <button
                          key={cell.key}
                          type="button"
                          data-day-key={cell.key}
                          data-level={level}
                          data-preview={isPreview ? "true" : undefined}
                          aria-pressed={isSelected}
                          aria-label={`${formatZhFullDate(cell.date)}：${formatTokensShortZh(cell.tokens)} Token，${fmtInt(cell.requests)} 次请求，${money(cell.cost, cellCostDigits)}`}
                          onMouseDown={(event) => {
                            if (event.button !== 0) return;
                            syncShiftPressed(event.shiftKey);
                            pointerDownShiftCellRef.current = event.shiftKey
                              ? cell.key
                              : null;
                            if (event.shiftKey) {
                              event.preventDefault();
                            }
                          }}
                          onClick={(event) => {
                            const fromPointerDown =
                              pointerDownShiftCellRef.current === cell.key;
                            pointerDownShiftCellRef.current = null;
                            const shiftHeld =
                              event.shiftKey ||
                              fromPointerDown ||
                              (event.detail === 0 && shiftPressedRef.current);
                            handleDayClick(cell.date, shiftHeld);
                          }}
                          onMouseEnter={(event) => {
                            syncShiftPressed(event.shiftKey);
                            showTooltip(cell, event.currentTarget);
                          }}
                          onMouseLeave={() => setHover(null)}
                          onFocus={(event) =>
                            showTooltip(cell, event.currentTarget)
                          }
                          onBlur={() => setHover(null)}
                          className={cn(
                            "heat-cell heat-cell-enter relative block aspect-square w-full cursor-pointer appearance-none border-0 p-0 transition-transform duration-100 hover:scale-110 focus-visible:z-10",
                            level === 0 && "bg-heat-0",
                            isEndpoint &&
                              "z-10 after:pointer-events-none after:absolute after:-inset-[1px] after:rounded-[4px] after:border-2 after:border-action",
                            isSelected &&
                              !isEndpoint &&
                              "after:pointer-events-none after:absolute after:inset-0 after:rounded-[3px] after:border after:border-action",
                            isPreview &&
                              "after:pointer-events-none after:absolute after:inset-0 after:rounded-[3px] after:border after:border-dashed after:border-action",
                          )}
                          style={{
                            ...baseStyle,
                            ["--col-delay" as string]: `${colDelayMs}ms`,
                          }}
                        />
                      );
                    })}
                  </Fragment>
                ))}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Floating hover card */}
      {hover && (
        <div
          role="tooltip"
          className="pointer-events-none absolute z-30"
          style={{
            left: hover.x,
            top: hover.y - 8,
            transform: `translate(${
              hover.x < 110
                ? "-12%"
                : hover.x > (sectionRef.current?.clientWidth ?? 0) - 110
                  ? "-88%"
                  : "-50%"
            }, -100%)`,
          }}
        >
          <UsageTooltipCard
            heading={formatZhFullDate(hover.cell.date)}
            tokens={hover.cell.tokens}
            requests={hover.cell.requests}
            cost={hover.cell.cost}
            hitRate={hover.cell.hitRate}
          />
        </div>
      )}

      {/* Footer: expand earlier spans + intensity legend */}
      <div className="mt-2.5 flex items-center gap-1.5 text-[11px] text-fg-3">
        {!isLoading && earlierCount > 0 && (
          <button
            type="button"
            aria-expanded={showEarlier}
            onClick={() => setShowEarlier((open) => !open)}
            className="-ml-1.5 inline-flex h-6 items-center gap-1 rounded-md px-2 text-xs font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
          >
            <span>
              {showEarlier ? "收起更早" : `显示更早 (${earlierCount} 段)`}
            </span>
            <ChevronDown
              className={cn(
                "h-3.5 w-3.5 transition-transform duration-150",
                showEarlier && "rotate-180",
              )}
            />
          </button>
        )}
        <div className="flex-1" />
        <span>少</span>
        {LEVELS.map((level) => (
          <span
            key={level}
            className={cn(
              "h-2.5 w-2.5 rounded-[2px]",
              level === 0 && "bg-heat-0",
            )}
            style={cellStyle(level)}
          />
        ))}
        <span>多</span>
      </div>

      {/* Inline Drill-down Drawer */}
      <div
        data-testid="usage-heatmap-drawer"
        data-state={isDrawerOpen ? "open" : "closed"}
        aria-hidden={!isDrawerOpen}
        className={cn(
          "grid transition-[grid-template-rows] duration-200 ease-out",
          isDrawerOpen ? "grid-rows-[1fr]" : "grid-rows-[0fr]",
        )}
        onTransitionEnd={(event) => {
          if (event.target === event.currentTarget && !isDrawerOpen) {
            setClosingRange(null);
          }
        }}
      >
        <div className="min-h-0 overflow-hidden">
          {displayedRange && drawerSelection && drawerSummary && (
            <div className="mt-3.5 border-t border-border pt-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 flex-wrap items-center gap-2">
                  <h3 className="m-0 text-[13px] font-semibold tabular-nums text-fg-1">
                    {drawerHeading}
                  </h3>
                  {drawerSummary.days > 1 && (
                    <span className="rounded-md bg-subtle px-2 py-0.5 text-[11px] font-medium tabular-nums text-fg-2">
                      共 {drawerSummary.days} 天（活跃 {drawerSummary.activeDays}{" "}
                      天）
                    </span>
                  )}
                </div>

                <div className="flex shrink-0 items-center gap-1.5">
                  {onApplyRange && (
                    <button
                      type="button"
                      onClick={() => onApplyRange(drawerSelection)}
                      className="inline-flex h-7 items-center rounded-md border border-strong bg-surface px-2.5 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle"
                    >
                      应用此区间到筛选
                    </button>
                  )}
                  <button
                    type="button"
                    aria-label="收起详情"
                    onClick={clearSelection}
                    className="inline-flex h-7 w-7 items-center justify-center rounded-md text-fg-3 transition-colors hover:bg-subtle hover:text-fg-1"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>

              <dl className="m-0 mt-2.5 grid grid-cols-2 gap-3 rounded-lg bg-subtle px-3.5 py-2.5 sm:grid-cols-4">
                <div className="min-w-0">
                  <dt className="text-[11px] text-fg-3">真实消耗 Tokens</dt>
                  <dd
                    className={cn(
                      "m-0 mt-0.5 truncate text-sm font-semibold tabular-nums",
                      metric === "tokens" ? "text-action-text" : "text-fg-1",
                    )}
                  >
                    {formatTokensCompact(drawerSummary.tokens)}
                  </dd>
                </div>
                <div className="min-w-0">
                  <dt className="text-[11px] text-fg-3">请求数</dt>
                  <dd
                    className={cn(
                      "m-0 mt-0.5 truncate text-sm font-semibold tabular-nums",
                      metric === "requests" ? "text-action-text" : "text-fg-1",
                    )}
                  >
                    {fmtInt(drawerSummary.requests)}
                  </dd>
                </div>
                <div className="min-w-0">
                  <dt className="text-[11px] text-fg-3">成本</dt>
                  <dd
                    className={cn(
                      "m-0 mt-0.5 truncate text-sm font-semibold tabular-nums",
                      metric === "cost" ? "text-action-text" : "text-fg-1",
                    )}
                  >
                    {money(drawerSummary.cost, drawerCostDigits)}
                  </dd>
                </div>
                <div className="min-w-0">
                  <dt className="text-[11px] text-fg-3">缓存命中率</dt>
                  <dd
                    className={cn(
                      "m-0 mt-0.5 truncate text-sm font-semibold tabular-nums",
                      metric === "hitRate" ? "text-action-text" : "text-fg-1",
                    )}
                  >
                    {drawerSummary.hitRate == null
                      ? "—"
                      : formatHitRatePercent(drawerSummary.hitRate)}
                  </dd>
                </div>
              </dl>

              <UsageTrendChart
                embedded
                range={drawerSelection}
                metric={metric}
                appType={appType}
                model={model}
                expectedRequests={drawerSummary.requests}
              />
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
