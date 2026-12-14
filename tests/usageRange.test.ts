import { describe, expect, it } from "vitest";
import {
  canShowHeatmapForRange,
  chooseTrendBucketPlan,
  formatUsageRangeTriggerLabel,
  getUsageRangePresetLabel,
  isLargeHeatmapRange,
  parseStoredUsageRange,
  resolvePreviousUsageRange,
  resolveUsageRange,
} from "@/lib/usageRange";

describe("usageRange", () => {
  // 2026-04-17 15:30:00 local time
  const fixedNow = new Date(2026, 3, 17, 15, 30, 0).getTime();
  const fixedEndTs = Math.floor(fixedNow / 1000);

  it("resolves 'all' with undefined startDate", () => {
    const r = resolveUsageRange({ preset: "all" }, fixedNow);
    expect(r.startDate).toBeUndefined();
    expect(r.endDate).toBe(fixedEndTs);
    expect(getUsageRangePresetLabel("all")).toBe("全部");
  });

  it("resolves 'today' to local midnight of the current day", () => {
    const r = resolveUsageRange({ preset: "today" }, fixedNow);
    const expectedStart = Math.floor(new Date(2026, 3, 17, 0, 0, 0).getTime() / 1000);
    expect(r.startDate).toBe(expectedStart);
    expect(r.endDate).toBe(fixedEndTs);
  });

  it("resolves 7d, 30d, 90d lookback ranges inclusive of today", () => {
    const r7 = resolveUsageRange({ preset: "7d" }, fixedNow);
    expect(r7.startDate).toBe(
      Math.floor(new Date(2026, 3, 11, 0, 0, 0).getTime() / 1000),
    );

    const r30 = resolveUsageRange({ preset: "30d" }, fixedNow);
    expect(r30.startDate).toBe(
      Math.floor(new Date(2026, 2, 19, 0, 0, 0).getTime() / 1000),
    );

    const r90 = resolveUsageRange({ preset: "90d" }, fixedNow);
    expect(r90.startDate).toBe(
      Math.floor(new Date(2026, 0, 18, 0, 0, 0).getTime() / 1000),
    );
  });

  it("resolves 'this_year' to Jan 1 local midnight", () => {
    const r = resolveUsageRange({ preset: "this_year" }, fixedNow);
    expect(r.startDate).toBe(
      Math.floor(new Date(2026, 0, 1, 0, 0, 0).getTime() / 1000),
    );
    expect(r.endDate).toBe(fixedEndTs);
  });

  it("resolves custom fixed and live-end ranges and formats trigger labels", () => {
    const startTs = Math.floor(new Date(2026, 2, 1, 0, 0, 0).getTime() / 1000);
    const endTs = Math.floor(new Date(2026, 2, 10, 23, 59, 59).getTime() / 1000);

    const fixedCustom = resolveUsageRange(
      {
        preset: "custom",
        customStartDate: startTs,
        customEndDate: endTs,
        liveEndTime: false,
      },
      fixedNow,
    );
    expect(fixedCustom).toEqual({ startDate: startTs, endDate: endTs });
    expect(
      formatUsageRangeTriggerLabel(
        {
          preset: "custom",
          customStartDate: startTs,
          customEndDate: endTs,
          liveEndTime: false,
        },
        fixedNow,
      ),
    ).toBe("03/01 - 03/10");

    const liveCustom = resolveUsageRange(
      {
        preset: "custom",
        customStartDate: startTs,
        customEndDate: endTs,
        liveEndTime: true,
      },
      fixedNow,
    );
    expect(liveCustom).toEqual({ startDate: startTs, endDate: fixedEndTs });
    expect(
      formatUsageRangeTriggerLabel(
        {
          preset: "custom",
          customStartDate: startTs,
          customEndDate: endTs,
          liveEndTime: true,
        },
        fixedNow,
      ),
    ).toBe("2026/03/01 → 现在");
  });

  it("partitions spans into sensible adaptive buckets from minutes to months", () => {
    const base = Math.floor(new Date(2026, 11, 13, 10, 0, 0).getTime() / 1000);
    expect(chooseTrendBucketPlan(base, base + 45 * 60)).toMatchObject({
      unit: "minute",
      requestBucketSeconds: 300,
      step: 5,
    });
    expect(chooseTrendBucketPlan(base, base + 2 * 3600)).toMatchObject({
      unit: "minute",
      requestBucketSeconds: 600,
      step: 10,
    });
    expect(chooseTrendBucketPlan(base, base + 3 * 3600)).toMatchObject({
      unit: "minute",
      requestBucketSeconds: 900,
      step: 15,
    });
    expect(chooseTrendBucketPlan(base, base + 6 * 3600)).toMatchObject({
      unit: "minute",
      requestBucketSeconds: 1800,
      step: 30,
    });
    expect(chooseTrendBucketPlan(base, base + 20 * 3600)).toMatchObject({
      unit: "hour",
      requestBucketSeconds: 3600,
      step: 1,
    });
    expect(chooseTrendBucketPlan(base, base + 48 * 3600)).toMatchObject({
      unit: "hour",
      requestBucketSeconds: 7200,
      step: 2,
    });
    expect(chooseTrendBucketPlan(base, base + 72 * 3600)).toMatchObject({
      unit: "hour",
      requestBucketSeconds: 10800,
      step: 3,
    });
    expect(chooseTrendBucketPlan(base, base + 30 * 86400)).toMatchObject({
      unit: "day",
      requestBucketSeconds: null,
    });
    expect(chooseTrendBucketPlan(base, base + 90 * 86400)).toMatchObject({
      unit: "week",
      requestBucketSeconds: null,
    });
    expect(chooseTrendBucketPlan(base, base + 400 * 86400)).toMatchObject({
      unit: "month",
      requestBucketSeconds: null,
    });
  });

  it("defaults large presets to heatmap and short or custom spans to trend charts", () => {
    const decNow = new Date(2026, 11, 13, 21, 0, 0).getTime();
    expect(isLargeHeatmapRange({ preset: "all" }, decNow)).toBe(true);
    expect(isLargeHeatmapRange({ preset: "this_year" }, decNow)).toBe(true);
    expect(isLargeHeatmapRange({ preset: "90d" }, decNow)).toBe(true);
    expect(isLargeHeatmapRange({ preset: "30d" }, decNow)).toBe(false);
    expect(isLargeHeatmapRange({ preset: "7d" }, decNow)).toBe(false);
    expect(isLargeHeatmapRange({ preset: "today" }, decNow)).toBe(false);
    expect(
      isLargeHeatmapRange(
        {
          preset: "custom",
          customStartDate: Math.floor(new Date(2026, 0, 1).getTime() / 1000),
          customEndDate: Math.floor(decNow / 1000),
        },
        decNow,
      ),
    ).toBe(false);

    // Single-day 'today' cannot show multi-day heatmap; multi-day ranges can
    expect(canShowHeatmapForRange({ preset: "today" }, decNow)).toBe(false);
    expect(canShowHeatmapForRange({ preset: "30d" }, decNow)).toBe(true);
    expect(canShowHeatmapForRange({ preset: "90d" }, decNow)).toBe(true);
  });

  it("resolves previous comparison windows and safely parses stored ranges", () => {
    expect(resolvePreviousUsageRange({ preset: "all" }, fixedNow)).toBeNull();

    const prevToday = resolvePreviousUsageRange({ preset: "today" }, fixedNow);
    expect(prevToday?.label).toBe("较昨日同期");
    const todayStart = Math.floor(new Date(2026, 3, 17, 0, 0, 0).getTime() / 1000);
    const yesterdayStart = Math.floor(new Date(2026, 3, 16, 0, 0, 0).getTime() / 1000);
    expect(prevToday?.range.customStartDate).toBe(yesterdayStart);
    expect(prevToday?.range.customEndDate).toBeLessThan(todayStart);

    const prev7d = resolvePreviousUsageRange({ preset: "7d" }, fixedNow);
    expect(prev7d?.label).toBe("较上 7 天");
    const cur7d = resolveUsageRange({ preset: "7d" }, fixedNow);
    expect(prev7d?.range.customEndDate).toBe(cur7d.startDate! - 1);

    const prevYear = resolvePreviousUsageRange({ preset: "this_year" }, fixedNow);
    expect(prevYear?.label).toBe("较去年同期");
    expect(prevYear?.range.customStartDate).toBe(
      Math.floor(new Date(2025, 0, 1, 0, 0, 0).getTime() / 1000),
    );

    const prevCustom = resolvePreviousUsageRange(
      {
        preset: "custom",
        customStartDate: 1_700_010_000,
        customEndDate: 1_700_020_000,
        liveEndTime: false,
      },
      fixedNow,
    );
    expect(prevCustom?.label).toBe("较上周期");
    expect(prevCustom?.range.customEndDate).toBe(1_700_009_999);
    expect(prevCustom?.range.customStartDate).toBe(1_699_999_999);

    expect(parseStoredUsageRange(null)).toEqual({ preset: "all" });
    expect(parseStoredUsageRange("not-json")).toEqual({ preset: "all" });
    expect(parseStoredUsageRange(JSON.stringify({ preset: "30d" }))).toEqual({
      preset: "30d",
    });
    expect(
      parseStoredUsageRange(
        JSON.stringify({
          preset: "custom",
          customStartDate: 1_700_000_000,
          customEndDate: 1_700_086_400,
          liveEndTime: false,
        }),
      ),
    ).toEqual({
      preset: "custom",
      customStartDate: 1_700_000_000,
      customEndDate: 1_700_086_400,
      liveEndTime: false,
    });
    // Inverted custom bounds safely fall back to 'all'
    expect(
      parseStoredUsageRange(
        JSON.stringify({
          preset: "custom",
          customStartDate: 2000,
          customEndDate: 1000,
          liveEndTime: false,
        }),
      ),
    ).toEqual({ preset: "all" });
  });
});
