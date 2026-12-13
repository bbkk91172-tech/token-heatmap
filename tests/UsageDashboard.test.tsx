import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { UsageDashboard } from "@/components/usage/UsageDashboard";
import { usageApi } from "@/lib/api/usage";
import { usageKeys } from "@/lib/query/usage";
import type { DailyStats, UsageSummary } from "@/types/usage";

vi.mock("@/lib/api/usage", () => ({
  usageApi: {
    getUsageSummary: vi.fn(),
    getUsageSummaryByApp: vi.fn(),
    getUsageTrends: vi.fn(),
    getUsageFirstDate: vi.fn(),
    getModelStats: vi.fn(),
    getSessionUsageLastSync: vi.fn(),
    detectCcSwitchDb: vi.fn(),
    syncSessionUsage: vi.fn(),
    getAppSettings: vi.fn(),
    saveAppSettings: vi.fn(),
    fetchExchangeRate: vi.fn(),
    getPricingStatus: vi.fn(),
    syncLiteLlmPricing: vi.fn(),
    notifySplashMainReady: vi.fn().mockResolvedValue(undefined),
  },
}));

const MOCK_SUMMARY: UsageSummary = {
  totalRequests: 120,
  totalCost: "12.500000",
  totalInputTokens: 200_000,
  totalOutputTokens: 100_000,
  totalCacheCreationTokens: 50_000,
  totalCacheReadTokens: 650_000,
  successRate: 100,
  realTotalTokens: 1_000_000,
  cacheHitRate: 0.7222,
};

function renderDashboard(initialSummary?: UsageSummary) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  if (initialSummary) {
    client.setQueryData(usageKeys.summary("all", undefined, undefined), initialSummary);
  }
  return render(
    <QueryClientProvider client={client}>
      <UsageDashboard />
    </QueryClientProvider>,
  );
}

describe("UsageDashboard adaptive chart switching", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.localStorage.clear();

    const now = new Date();
    const todayIso = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
    const hourlyStats: DailyStats[] = [
      {
        date: `${todayIso}T09:00:00+08:00`,
        requestCount: 40,
        totalCost: "4.00",
        totalTokens: 300_000,
        totalInputTokens: 60_000,
        totalOutputTokens: 40_000,
        totalCacheCreationTokens: 20_000,
        totalCacheReadTokens: 180_000,
      },
      {
        date: `${todayIso}T10:00:00+08:00`,
        requestCount: 80,
        totalCost: "8.50",
        totalTokens: 700_000,
        totalInputTokens: 140_000,
        totalOutputTokens: 60_000,
        totalCacheCreationTokens: 30_000,
        totalCacheReadTokens: 470_000,
      },
    ];

    vi.mocked(usageApi.getUsageSummary).mockResolvedValue(MOCK_SUMMARY);
    vi.mocked(usageApi.getUsageSummaryByApp).mockResolvedValue([]);
    vi.mocked(usageApi.getUsageTrends).mockResolvedValue(hourlyStats);
    vi.mocked(usageApi.getUsageFirstDate).mockResolvedValue(todayIso);
    vi.mocked(usageApi.getModelStats).mockResolvedValue([]);
    vi.mocked(usageApi.getSessionUsageLastSync).mockResolvedValue(null);
    vi.mocked(usageApi.detectCcSwitchDb).mockResolvedValue({
      found: false,
      defaultPath: "",
      proxyLogCount: 0,
      rollupCount: 0,
    });
    vi.mocked(usageApi.getPricingStatus).mockResolvedValue({
      updatedAt: 1797168000,
      syncedModelCount: 408,
      totalPricingCount: 450,
      recalculatedLogs: 0,
      recalculatedRollups: 0,
      source: "litellm-github",
      lastError: null,
    });
  });

  it("shows the product name in the main window header", async () => {
    renderDashboard();
    expect(await screen.findByRole("heading", { level: 1, name: "Token Heatmap" })).toBeVisible();
  });

  it("signals native readiness on the first commit when data is cached", () => {
    renderDashboard(MOCK_SUMMARY);
    expect(usageApi.notifySplashMainReady).toHaveBeenCalledTimes(1);
  });

  it("uses heatmap for large ranges ('全部', '近 90 天'), bar/curve chart for short spans ('今天', '近 30 天'), and supports manual view switching", async () => {
    renderDashboard();
    expect(usageApi.notifySplashMainReady).not.toHaveBeenCalled();

    // 1. Default '全部' -> heatmap
    expect(await screen.findByText("每日热力图")).toBeInTheDocument();

    // 2. Switch to '近 90 天' -> scoped heatmap (not 53 weeks!)
    fireEvent.click(screen.getByTitle("时间范围：全部"));
    fireEvent.click(screen.getByRole("button", { name: "近 90 天" }));
    expect(await screen.findByText("每日热力图")).toBeInTheDocument();

    // Can still switch '近 90 天' manually to 曲线图 (weekly trend)
    fireEvent.click(screen.getByRole("button", { name: "曲线" }));
    await waitFor(() => {
      expect(screen.getByText("Tokens · 按周分布")).toBeInTheDocument();
    });

    // 3. Switch to '近 30 天' -> defaults to trend chart (retaining preferred '曲线' style)
    fireEvent.click(screen.getByTitle("时间范围：近 90 天"));
    fireEvent.click(screen.getByRole("button", { name: "近 30 天" }));
    await waitFor(() => {
      expect(screen.getByText("Tokens · 按天分布")).toBeInTheDocument();
    });
    expect(screen.getByRole("button", { name: "曲线" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    // 4. Switch to '今天' -> sub-day trend chart with '全部热力图' jump-back button
    fireEvent.click(screen.getByTitle("时间范围：近 30 天"));
    fireEvent.click(screen.getByRole("button", { name: "今天" }));
    await waitFor(() => {
      expect(screen.queryByText("每日热力图")).not.toBeInTheDocument();
    });
    expect(screen.getByText(/（今日）/)).toBeInTheDocument();

    // 5. Click '全部热力图' -> restores '全部' and heatmap
    fireEvent.click(screen.getByRole("button", { name: "全部热力图" }));
    await waitFor(() => {
      expect(screen.getByText("每日热力图")).toBeInTheDocument();
    });
    expect(screen.getByTitle("时间范围：全部")).toBeInTheDocument();

    // 6. Auto-sync interval defaults to 30 min and exposes 5 min – 2 h selector
    const intervalTrigger = screen.getByRole("button", {
      name: /调整自动更新周期，当前每 30 分钟/,
    });
    fireEvent.click(intervalTrigger);
    expect(screen.getByText("自动更新周期")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "5 分钟" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "2 小时" })).toBeInTheDocument();

    // 7. LiteLLM official pricing popover shows official count and refresh trigger
    const pricingTrigger = screen.getByRole("button", {
      name: /查看或更新 LiteLLM 官方 API 价格库/,
    });
    fireEvent.click(pricingTrigger);
    expect(screen.getByText("LiteLLM 官方价格库")).toBeInTheDocument();
    expect(screen.getByText("450 个")).toBeInTheDocument();
    expect(usageApi.notifySplashMainReady).toHaveBeenCalledTimes(1);
  });
});
