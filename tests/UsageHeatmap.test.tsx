import React from "react";
import { describe, expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  UsageHeatmap,
  WEEKS,
  buildHeatmapUsageSelection,
  dayKey,
  monthLabelsOf,
  resolveHeatmapDayClick,
  spanStart,
  startOfDay,
  summarizeHeatmapRange,
} from "@/components/usage/UsageHeatmap";
import { usageApi } from "@/lib/api/usage";
import type { DailyStats } from "@/types/usage";

vi.mock("@/lib/api/usage", () => ({
  usageApi: {
    getUsageFirstDate: vi.fn(),
    getUsageTrends: vi.fn(),
  },
}));

function renderWithQuery(ui: React.ReactElement) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>{ui}</QueryClientProvider>,
  );
}

describe("UsageHeatmap pure helpers", () => {
  it("places month labels on columns containing day 1 and avoids col-0 collision", () => {
    const start = new Date(2025, 3, 21); // Monday Apr 21, 2025
    const weeks = Array.from({ length: WEEKS }, (_, w) =>
      Array.from({ length: 7 }, (_, d) => ({
        date: new Date(
          start.getFullYear(),
          start.getMonth(),
          start.getDate() + w * 7 + d,
        ),
      })),
    );
    const labels = monthLabelsOf(weeks);
    expect(labels).toHaveLength(WEEKS);
    // Col 1 contains May 1 -> distance < 3 so col 0 should remain null (no overlap)
    expect(labels[0]).toBeNull();
    expect(labels[1]).toBe(5);

    // When col 0 starts on day 3 and next month is 4 columns away, col 0 gets labeled
    const earlyStart = new Date(2025, 2, 3); // Monday Mar 3, 2025
    const earlyWeeks = Array.from({ length: 10 }, (_, w) =>
      Array.from({ length: 7 }, (_, d) => ({
        date: new Date(
          earlyStart.getFullYear(),
          earlyStart.getMonth(),
          earlyStart.getDate() + w * 7 + d,
        ),
      })),
    );
    const earlyLabels = monthLabelsOf(earlyWeeks);
    expect(earlyLabels[0]).toBe(3);
    expect(earlyLabels[4]).toBe(4);
  });

  it("handles single click toggle and Shift+click range normalization", () => {
    const d1 = new Date(2026, 3, 10);
    const d2 = new Date(2026, 3, 14);
    const d0 = new Date(2026, 3, 7);

    const s1 = resolveHeatmapDayClick(
      { selectedRange: null, rangeAnchor: null },
      d1,
      false,
    );
    expect(s1.selectedRange?.start).toEqual(startOfDay(d1));
    expect(s1.selectedRange?.end).toEqual(startOfDay(d1));

    // Shift+click forward
    const s2 = resolveHeatmapDayClick(s1, d2, true);
    expect(s2.selectedRange?.start).toEqual(startOfDay(d1));
    expect(s2.selectedRange?.end).toEqual(startOfDay(d2));
    expect(s2.rangeAnchor).toEqual(startOfDay(d1));

    // Shift+click backward from same anchor
    const s3 = resolveHeatmapDayClick(s2, d0, true);
    expect(s3.selectedRange?.start).toEqual(startOfDay(d0));
    expect(s3.selectedRange?.end).toEqual(startOfDay(d1));

    // Clicking the same single day again closes selection
    const s4 = resolveHeatmapDayClick(s1, d1, false);
    expect(s4.selectedRange).toBeNull();
  });

  it("summarizes range metrics and builds full-day unix bounds", () => {
    const d1 = new Date(2026, 3, 10);
    const d2 = new Date(2026, 3, 11);
    const byDay = new Map([
      [
        dayKey(d1),
        {
          date: "2026-04-10",
          requestCount: 10,
          totalCost: "1.5",
          totalInputTokens: 1000,
          totalOutputTokens: 500,
          totalCacheCreationTokens: 200,
          totalCacheReadTokens: 800,
        },
      ],
      [
        dayKey(d2),
        {
          date: "2026-04-11",
          requestCount: 5,
          totalCost: "0.5",
          totalInputTokens: 500,
          totalOutputTokens: 250,
          totalCacheCreationTokens: 0,
          totalCacheReadTokens: 500,
        },
      ],
    ]);

    const summary = summarizeHeatmapRange(
      { start: d1, end: d2 },
      byDay,
      new Date(2026, 3, 15),
    );
    expect(summary.days).toBe(2);
    expect(summary.activeDays).toBe(2);
    expect(summary.requests).toBe(15);
    expect(summary.tokens).toBe(3750);
    expect(summary.cost).toBeCloseTo(2.0);
    expect(summary.hitRate).toBeCloseTo(1300 / 3000);

    const sel = buildHeatmapUsageSelection({ start: d1, end: d2 });
    expect(sel.preset).toBe("custom");
    expect(sel.liveEndTime).toBe(false);
    expect(sel.customStartDate).toBe(
      Math.floor(new Date(2026, 3, 10, 0, 0, 0).getTime() / 1000),
    );
    expect(sel.customEndDate).toBe(
      Math.floor(new Date(2026, 3, 11, 23, 59, 59).getTime() / 1000),
    );
  });
});

describe("UsageHeatmap component interaction", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders 53-week grid, opens drill-down on single click, and selects continuous range on Shift+click", async () => {
    const today = startOfDay(new Date());
    const dayMinus2 = new Date(
      today.getFullYear(),
      today.getMonth(),
      today.getDate() - 2,
    );
    const dayMinus1 = new Date(
      today.getFullYear(),
      today.getMonth(),
      today.getDate() - 1,
    );

    const fmtIsoDate = (d: Date) =>
      `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

    const mockTrends: DailyStats[] = [
      {
        date: fmtIsoDate(dayMinus2),
        requestCount: 12,
        totalCost: "2.40",
        totalTokens: 150_000,
        totalInputTokens: 20_000,
        totalOutputTokens: 30_000,
        totalCacheCreationTokens: 10_000,
        totalCacheReadTokens: 90_000,
      },
      {
        date: fmtIsoDate(dayMinus1),
        requestCount: 25,
        totalCost: "4.10",
        totalTokens: 350_000,
        totalInputTokens: 40_000,
        totalOutputTokens: 60_000,
        totalCacheCreationTokens: 20_000,
        totalCacheReadTokens: 230_000,
      },
    ];

    vi.mocked(usageApi.getUsageFirstDate).mockResolvedValue(
      fmtIsoDate(spanStart(today, 0)),
    );
    vi.mocked(usageApi.getUsageTrends).mockResolvedValue(mockTrends);

    const onApplyRange = vi.fn();

    renderWithQuery(
      <UsageHeatmap metric="tokens" onApplyRange={onApplyRange} />,
    );

    await waitFor(() => {
      expect(
        document.querySelector(`[data-day-key="${dayKey(dayMinus2)}"]`),
      ).not.toBeNull();
    });

    // Verify weekday axis labels exist
    expect(screen.getByText("周一")).toBeInTheDocument();
    expect(screen.getByText("周三")).toBeInTheDocument();
    expect(screen.getByText("周五")).toBeInTheDocument();
    expect(screen.getByText("周日")).toBeInTheDocument();
    expect(screen.getByText("按住 Shift 点击可选择连续日期")).toBeInTheDocument();

    const cellA = document.querySelector(
      `[data-day-key="${dayKey(dayMinus2)}"]`,
    ) as HTMLButtonElement;
    const cellB = document.querySelector(
      `[data-day-key="${dayKey(today)}"]`,
    ) as HTMLButtonElement;

    const drawer = screen.getByTestId("usage-heatmap-drawer");
    expect(drawer).toHaveAttribute("data-state", "closed");

    // Click single day -> opens drawer
    fireEvent.click(cellA);
    expect(drawer).toHaveAttribute("data-state", "open");
    expect(cellA).toHaveAttribute("aria-pressed", "true");

    // Shift+click second day -> continuous 3-day range selected
    fireEvent.click(cellB, { shiftKey: true });
    expect(screen.getByText(/共 3 天/)).toBeInTheDocument();
    expect(cellB).toHaveAttribute("aria-pressed", "true");

    // Apply range button fires callback
    fireEvent.click(screen.getByRole("button", { name: "应用此区间到筛选" }));
    expect(onApplyRange).toHaveBeenCalledTimes(1);
    expect(onApplyRange.mock.calls[0][0].preset).toBe("custom");

    // Escape collapses drawer
    fireEvent.keyDown(window, { key: "Escape" });
    expect(drawer).toHaveAttribute("data-state", "closed");
  });
});
