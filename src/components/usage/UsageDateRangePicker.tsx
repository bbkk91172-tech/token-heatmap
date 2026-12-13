import { useEffect, useMemo, useState } from "react";
import * as PopoverPrimitive from "@radix-ui/react-popover";
import {
  CalendarDays,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
} from "lucide-react";
import { HoverTip } from "@/components/ui/HoverTip";
import { useUsageFirstDate } from "@/lib/query/usage";
import {
  PRESET_ORDER,
  getUsageRangePresetLabel,
  resolveUsageRange,
} from "@/lib/usageRange";
import { cn } from "@/lib/utils";
import type { UsageRangeSelection } from "@/types/usage";
import { ZH_LOCALE } from "./format";

type DraftField = "start" | "end";

export interface UsageDateRangePickerProps {
  selection: UsageRangeSelection;
  onApply: (selection: UsageRangeSelection) => void;
  triggerLabel: string;
}

function startOfDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate());
}

function endOfDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate(), 23, 59, 59);
}

function isSameDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  );
}

function toTs(d: Date): number {
  return Math.floor(d.getTime() / 1000);
}

function fromTs(ts: number): Date {
  return new Date(ts * 1000);
}

function fmtDate(ts: number): string {
  const d = fromTs(ts);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function fmtTime(ts: number): string {
  const d = fromTs(ts);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

function getDayBoundaryTs(day: Date, field: DraftField): number {
  return toTs(field === "start" ? startOfDay(day) : endOfDay(day));
}

function parseDateInput(value: string, field: DraftField): number | null {
  const match = /^(\d{4,})-(\d{2})-(\d{2})$/.exec(value);
  if (!match) return null;
  const y = Number(match[1]);
  const m = Number(match[2]);
  const d = Number(match[3]);
  if (y < 1000) return null;
  const date = new Date(y, m - 1, d);
  if (date.getMonth() !== m - 1 || date.getDate() !== d) return null;
  return getDayBoundaryTs(date, field);
}

function parseTimeInput(ts: number, value: string): number {
  const [h, min] = value.split(":").map(Number);
  if (!Number.isFinite(h) || !Number.isFinite(min)) return ts;
  const base = fromTs(ts);
  return toTs(
    new Date(base.getFullYear(), base.getMonth(), base.getDate(), h, min),
  );
}

function setDateKeepTime(ts: number, day: Date): number {
  const base = fromTs(ts);
  return toTs(
    new Date(
      day.getFullYear(),
      day.getMonth(),
      day.getDate(),
      base.getHours(),
      base.getMinutes(),
    ),
  );
}

function parseLocalDayStart(value: string | null | undefined): number | null {
  const match = value ? /^(\d{4})-(\d{2})-(\d{2})$/.exec(value) : null;
  if (!match) return null;
  return toTs(
    new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3])),
  );
}

function endOfTodayTs(): number {
  const now = new Date();
  return toTs(
    new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 59),
  );
}

function getCalendarDays(month: Date): Date[] {
  const first = new Date(month.getFullYear(), month.getMonth(), 1);
  const gridStart = new Date(first);
  gridStart.setDate(first.getDate() - first.getDay());
  return Array.from({ length: 42 }, (_, i) => {
    const d = new Date(gridStart);
    d.setDate(gridStart.getDate() + i);
    return d;
  });
}

function resolveCalendarRange(selection: UsageRangeSelection): {
  startDate: number;
  endDate: number;
} {
  const r = resolveUsageRange(selection);
  if (r.startDate == null) {
    return { startDate: r.endDate - 30 * 24 * 60 * 60, endDate: r.endDate };
  }
  return { startDate: r.startDate, endDate: r.endDate };
}

const WEEKDAY_HEADERS = ["日", "一", "二", "三", "四", "五", "六"];

export function UsageDateRangePicker({
  selection,
  onApply,
  triggerLabel,
}: UsageDateRangePickerProps) {
  const [open, setOpen] = useState(false);
  const [activeField, setActiveField] = useState<DraftField>("start");
  const initialRange = useMemo(
    () => resolveCalendarRange(selection),
    [selection],
  );
  const [draftStart, setDraftStart] = useState(initialRange.startDate);
  const [draftEnd, setDraftEnd] = useState(initialRange.endDate);
  const [draftLiveEnd, setDraftLiveEnd] = useState(
    selection.preset === "custom" ? (selection.liveEndTime ?? false) : false,
  );
  const [hasEditedDraft, setHasEditedDraft] = useState(
    selection.preset === "custom",
  );
  const [displayMonth, setDisplayMonth] = useState(
    () =>
      new Date(
        fromTs(initialRange.startDate).getFullYear(),
        fromTs(initialRange.startDate).getMonth(),
        1,
      ),
  );
  const [error, setError] = useState<string | null>(null);
  const [dateText, setDateText] = useState<Record<DraftField, string | null>>({
    start: null,
    end: null,
  });

  const firstUsageDateQuery = useUsageFirstDate(undefined, {
    refetchInterval: false,
  });
  const minTs = parseLocalDayStart(firstUsageDateQuery.data);
  const maxTs = endOfTodayTs();
  const clampTs = (ts: number) =>
    Math.min(Math.max(ts, minTs ?? Number.NEGATIVE_INFINITY), maxTs);

  useEffect(() => {
    if (!open) return;
    const r = resolveCalendarRange(selection);
    setDraftStart(r.startDate);
    setDraftEnd(r.endDate);
    setDraftLiveEnd(
      selection.preset === "custom" ? (selection.liveEndTime ?? false) : false,
    );
    setHasEditedDraft(selection.preset === "custom");
    setDisplayMonth(
      new Date(
        fromTs(r.startDate).getFullYear(),
        fromTs(r.startDate).getMonth(),
        1,
      ),
    );
    setActiveField("start");
    setError(null);
    setDateText({ start: null, end: null });
  }, [open, selection]);

  useEffect(() => {
    if (!open || !draftLiveEnd) return;
    const tick = () => setDraftEnd(Math.floor(Date.now() / 1000));
    tick();
    const id = window.setInterval(tick, 1000);
    return () => window.clearInterval(id);
  }, [open, draftLiveEnd]);

  const calendarDays = useMemo(
    () => getCalendarDays(displayMonth),
    [displayMonth],
  );

  const startDay = fromTs(draftStart);
  const endDay = fromTs(draftEnd);
  const today = new Date();

  const handleDatePick = (day: Date) => {
    setError(null);
    setDateText({ start: null, end: null });

    if (draftLiveEnd) {
      setDraftStart(clampTs(setDateKeepTime(draftStart, day)));
      return;
    }

    const nextTs = clampTs(getDayBoundaryTs(day, activeField));

    if (activeField === "start") {
      setDraftStart(nextTs);
      if (
        !hasEditedDraft ||
        isSameDay(startDay, endDay) ||
        nextTs > draftEnd
      ) {
        setDraftEnd(clampTs(getDayBoundaryTs(day, "end")));
      }
      setActiveField("end");
    } else if (nextTs < draftStart) {
      setDraftStart(clampTs(getDayBoundaryTs(day, "start")));
      setDraftEnd(nextTs);
      setActiveField("end");
    } else {
      setDraftEnd(nextTs);
    }

    setHasEditedDraft(true);

    if (
      day.getMonth() !== displayMonth.getMonth() ||
      day.getFullYear() !== displayMonth.getFullYear()
    ) {
      setDisplayMonth(new Date(day.getFullYear(), day.getMonth(), 1));
    }
  };

  const handleApply = () => {
    setError(null);
    const start = clampTs(draftStart);
    const end = draftLiveEnd ? draftEnd : clampTs(draftEnd);
    if (start > end) {
      setError("开始时间不能晚于结束时间");
      return;
    }
    onApply({
      preset: "custom",
      customStartDate: start,
      customEndDate: end,
      liveEndTime: draftLiveEnd,
    });
    setOpen(false);
  };

  const renderField = (field: DraftField) => {
    const isActive = activeField === field;
    const isEndLive = field === "end" && draftLiveEnd;
    const ts = field === "start" ? draftStart : draftEnd;
    const setTs = field === "start" ? setDraftStart : setDraftEnd;
    const label = field === "start" ? "开始时间" : "结束时间";

    return (
      <div
        className={cn(
          "rounded-lg border px-2.5 py-2 transition-colors",
          isEndLive
            ? "cursor-not-allowed border-border bg-subtle opacity-55"
            : isActive
              ? "cursor-pointer border-action bg-surface ring-1 ring-ring"
              : "cursor-pointer border-border bg-surface hover:border-strong",
        )}
        onClick={() => {
          if (!isEndLive) setActiveField(field);
        }}
      >
        <div className="mb-1 text-[11px] font-medium text-fg-3">{label}</div>
        <div className="flex items-center gap-1.5">
          <input
            type="date"
            aria-label={`${label}日期`}
            className={cn(
              "h-6 min-w-0 flex-1 border-0 bg-transparent p-0 text-xs text-fg-1 outline-none",
              isEndLive && "pointer-events-none",
            )}
            value={dateText[field] ?? fmtDate(ts)}
            min={minTs != null ? fmtDate(minTs) : undefined}
            max={fmtDate(maxTs)}
            onChange={(e) => {
              if (isEndLive) return;
              const raw = e.target.value;
              const next = parseDateInput(raw, field);
              setDateText((prev) => ({
                ...prev,
                [field]: next == null ? raw : null,
              }));
              if (next == null) return;
              const d = fromTs(next);
              if (field === "start") {
                setDraftStart(next);
                if (
                  !hasEditedDraft ||
                  isSameDay(startDay, endDay) ||
                  next > draftEnd
                ) {
                  setDraftEnd(getDayBoundaryTs(d, "end"));
                }
              } else if (next < draftStart) {
                setDraftStart(getDayBoundaryTs(d, "start"));
                setDraftEnd(next);
              } else {
                setDraftEnd(next);
              }
              setHasEditedDraft(true);
              setDisplayMonth(new Date(d.getFullYear(), d.getMonth(), 1));
              setError(null);
            }}
            onFocus={() => {
              if (!isEndLive) setActiveField(field);
            }}
            onBlur={() => setDateText((prev) => ({ ...prev, [field]: null }))}
            readOnly={isEndLive}
          />
          <input
            type="time"
            step={60}
            aria-label={`${label}时刻`}
            className={cn(
              "h-6 w-[76px] flex-none border-0 bg-transparent p-0 text-xs tabular-nums text-fg-1 outline-none",
              isEndLive && "pointer-events-none",
            )}
            value={fmtTime(ts)}
            onChange={(e) => {
              if (isEndLive) return;
              setTs(parseTimeInput(ts, e.target.value));
              setError(null);
            }}
            onFocus={() => {
              if (!isEndLive) setActiveField(field);
            }}
            readOnly={isEndLive}
          />
        </div>
      </div>
    );
  };

  return (
    <PopoverPrimitive.Root open={open} onOpenChange={setOpen}>
      <PopoverPrimitive.Trigger asChild>
        <button
          type="button"
          title={`时间范围：${triggerLabel}`}
          className={cn(
            "inline-flex h-8 max-w-[230px] shrink-0 items-center gap-1.5 rounded-lg border border-strong bg-surface pl-2.5 pr-2 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle",
            selection.preset !== "all" && "border-action/60",
          )}
        >
          <CalendarDays
            aria-hidden="true"
            className="h-3.5 w-3.5 shrink-0 text-fg-3"
          />
          <span className="min-w-0 truncate tabular-nums">{triggerLabel}</span>
          <ChevronDown
            aria-hidden="true"
            className="h-3.5 w-3.5 shrink-0 text-fg-3"
          />
        </button>
      </PopoverPrimitive.Trigger>

      <PopoverPrimitive.Portal>
        <PopoverPrimitive.Content
          align="start"
          sideOffset={6}
          collisionPadding={12}
          className="usage-range-popover animate-surface-in z-[110] w-[600px] max-w-[calc(100vw-2rem)] rounded-xl border border-strong bg-surface p-3 shadow-surface-lg outline-none"
        >
          {/* Presets */}
          <div className="flex flex-wrap gap-1.5 border-b border-border pb-2.5">
            {PRESET_ORDER.map((preset) => {
              const active = selection.preset === preset;
              return (
                <button
                  key={preset}
                  type="button"
                  aria-pressed={active}
                  onClick={() => {
                    onApply({ preset });
                    setOpen(false);
                  }}
                  className={cn(
                    "h-7 rounded-md border px-2.5 text-xs font-medium transition-colors",
                    active
                      ? "border-action bg-action-soft text-action-text"
                      : "border-border bg-surface text-fg-2 hover:bg-subtle hover:text-fg-1",
                  )}
                >
                  {getUsageRangePresetLabel(preset)}
                </button>
              );
            })}
          </div>

          {/* Custom Date/Time + Calendar */}
          <div className="usage-range-layout mt-3 flex flex-col gap-3">
            <div className="usage-range-fields space-y-2">
              <p className="m-0 text-xs text-fg-3">选择自定义起止日期</p>
              {renderField("start")}
              {renderField("end")}

              <label className="flex cursor-pointer select-none items-center gap-2 pt-0.5 text-xs text-fg-2">
                <input
                  type="checkbox"
                  checked={draftLiveEnd}
                  onChange={(e) => {
                    const live = e.target.checked;
                    setDraftLiveEnd(live);
                    if (live) {
                      setDraftEnd(Math.floor(Date.now() / 1000));
                      setActiveField("start");
                    }
                  }}
                  className="h-3.5 w-3.5 rounded border-strong accent-[var(--action-bg)]"
                />
                <span>结束时间跟随当前时刻</span>
              </label>

              {error && (
                <p className="m-0 text-xs text-danger-text">{error}</p>
              )}

              <div className="flex gap-2 pt-1">
                <button
                  type="button"
                  onClick={() => setOpen(false)}
                  className="h-7 flex-1 rounded-md border border-border bg-surface text-xs font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
                >
                  取消
                </button>
                <button
                  type="button"
                  onClick={handleApply}
                  className="h-7 flex-1 rounded-md bg-action text-xs font-semibold text-action-fg transition-opacity hover:opacity-90"
                >
                  确定
                </button>
              </div>
            </div>

            {/* Calendar */}
            <div className="usage-range-calendar rounded-lg border border-border bg-subtle p-2.5">
              <div className="mb-2 flex items-center justify-between">
                <HoverTip content="上个月">
                  <button
                    type="button"
                    aria-label="上个月"
                    onClick={() =>
                      setDisplayMonth(
                        new Date(
                          displayMonth.getFullYear(),
                          displayMonth.getMonth() - 1,
                          1,
                        ),
                      )
                    }
                    className="inline-flex h-6 w-6 items-center justify-center rounded-md text-fg-2 transition-colors hover:bg-selected hover:text-fg-1"
                  >
                    <ChevronLeft className="h-3.5 w-3.5" />
                  </button>
                </HoverTip>

                <HoverTip content="跳回本月">
                  <button
                    type="button"
                    onClick={() =>
                      setDisplayMonth(
                        new Date(today.getFullYear(), today.getMonth(), 1),
                      )
                    }
                    className="text-xs font-semibold text-fg-1 transition-colors hover:text-action-text"
                  >
                    {displayMonth.toLocaleDateString(ZH_LOCALE, {
                      year: "numeric",
                      month: "long",
                    })}
                  </button>
                </HoverTip>

                <HoverTip content="下个月">
                  <button
                    type="button"
                    aria-label="下个月"
                    onClick={() =>
                      setDisplayMonth(
                        new Date(
                          displayMonth.getFullYear(),
                          displayMonth.getMonth() + 1,
                          1,
                        ),
                      )
                    }
                    className="inline-flex h-6 w-6 items-center justify-center rounded-md text-fg-2 transition-colors hover:bg-selected hover:text-fg-1"
                  >
                    <ChevronRight className="h-3.5 w-3.5" />
                  </button>
                </HoverTip>
              </div>

              <div className="mb-1 grid grid-cols-7 text-center text-[11px] font-medium text-fg-3">
                {WEEKDAY_HEADERS.map((label) => (
                  <div key={label} className="py-0.5">
                    {label}
                  </div>
                ))}
              </div>

              <div className="grid grid-cols-7 gap-0.5">
                {calendarDays.map((day) => {
                  const isCurrentMonth =
                    day.getMonth() === displayMonth.getMonth();
                  const isToday = isSameDay(day, today);
                  const isStart = isSameDay(day, startDay);
                  const isEnd = isSameDay(day, endDay);
                  const dayStart = startOfDay(day);
                  const inRange =
                    dayStart >= startOfDay(startDay) &&
                    dayStart <= startOfDay(endDay);
                  const isEndpoint = isStart || isEnd;
                  const isOutOfBounds =
                    (minTs != null && dayStart < startOfDay(fromTs(minTs))) ||
                    dayStart > fromTs(maxTs);

                  return (
                    <button
                      key={`${day.getFullYear()}-${day.getMonth()}-${day.getDate()}`}
                      type="button"
                      aria-label={day.toLocaleDateString(ZH_LOCALE)}
                      aria-current={isToday ? "date" : undefined}
                      aria-pressed={isEndpoint}
                      disabled={isOutOfBounds}
                      onClick={() => handleDatePick(day)}
                      className={cn(
                        "h-7 rounded-md text-xs tabular-nums transition-colors",
                        !isCurrentMonth && "text-fg-3 opacity-60",
                        isOutOfBounds &&
                          "cursor-not-allowed text-fg-3 opacity-30",
                        isCurrentMonth &&
                          !inRange &&
                          !isOutOfBounds &&
                          "text-fg-1 hover:bg-selected",
                        inRange &&
                          !isEndpoint &&
                          "bg-action-soft text-fg-1",
                        isEndpoint &&
                          "bg-action font-semibold text-action-fg",
                        isToday &&
                          !isEndpoint &&
                          "ring-1 ring-[var(--border-strong)]",
                      )}
                    >
                      {day.getDate()}
                    </button>
                  );
                })}
              </div>
            </div>
          </div>
        </PopoverPrimitive.Content>
      </PopoverPrimitive.Portal>
    </PopoverPrimitive.Root>
  );
}
