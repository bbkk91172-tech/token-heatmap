import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { UsageDashboard } from "@/components/usage/UsageDashboard";
import { usageApi } from "@/lib/api/usage";
import { usageKeys } from "@/lib/query/usage";
import type { DailyStats, UsageSummary, UsageSummaryByApp } from "@/types/usage";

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
    getAutostartEnabled: vi.fn().mockResolvedValue(false),
    setAutostartEnabled: vi.fn().mockResolvedValue(true),
    sendTestBudgetAlert: vi.fn().mockResolvedValue(undefined),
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

    // 6. Navigate to Settings via collapsible left sidebar to verify auto-sync presets & LiteLLM pricing
    const nav = screen.getByRole("navigation", { name: "主导航" });
    fireEvent.click(within(nav).getByRole("button", { name: "设置" }));
    expect(await screen.findByRole("heading", { name: "设置" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "5 分钟" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "2 小时" })).toBeInTheDocument();
    expect(screen.getByText(/450 个模型/)).toBeInTheDocument();
    expect(usageApi.notifySplashMainReady).toHaveBeenCalledTimes(1);
  });

  it("keeps historically detected agents stable and dimmed when zero in short ranges, persists filters, shows period deltas, and toggles sidebar", async () => {
    const allTimeAgents: UsageSummaryByApp[] = [
      { appType: "codex", summary: MOCK_SUMMARY },
      {
        appType: "agy",
        summary: { ...MOCK_SUMMARY, totalRequests: 50, realTotalTokens: 400_000 },
      },
    ];
    const todayOnlyAgents: UsageSummaryByApp[] = [
      {
        appType: "agy",
        summary: { ...MOCK_SUMMARY, totalRequests: 10, realTotalTokens: 100_000 },
      },
    ];
    vi.mocked(usageApi.getUsageSummaryByApp).mockImplementation(
      async (startDate) => (startDate == null ? allTimeAgents : todayOnlyAgents),
    );
    vi.mocked(usageApi.getUsageSummary).mockImplementation(async (startDate, endDate) => {
      // Previous period comparison query has an endDate strictly in the past
      const nowSec = Math.floor(Date.now() / 1000);
      if (startDate != null && endDate != null && endDate < nowSec - 3600) {
        return {
          ...MOCK_SUMMARY,
          totalCost: "6.250000",
          totalRequests: 60,
          realTotalTokens: 500_000,
          cacheHitRate: 0.6222,
        };
      }
      return MOCK_SUMMARY;
    });

    const firstRender = renderDashboard();

    // Both historically used agents appear in stable order
    const codexBtn = await screen.findByRole("button", { name: "Codex" });
    expect(screen.getByRole("button", { name: "Antigravity" })).toBeInTheDocument();
    expect(codexBtn).not.toHaveAttribute("data-zero-usage");

    // Switch to '近 7 天' -> Codex stays visible (dimmed with data-zero-usage="true") and period delta badges appear
    fireEvent.click(screen.getByTitle("时间范围：全部"));
    fireEvent.click(screen.getByRole("button", { name: "近 7 天" }));
    expect(await screen.findByTitle("时间范围：近 7 天")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Codex" })).toHaveAttribute(
        "data-zero-usage",
        "true",
      );
    });
    expect(await screen.findAllByText("较上 7 天 ↑100%")).toHaveLength(3);
    expect(screen.getByText("较上 7 天 ↑10.0pp")).toBeInTheDocument();

    // Select Codex & switch preferred chart style to 曲线 & collapse sidebar
    fireEvent.click(screen.getByRole("button", { name: "Codex" }));
    fireEvent.click(screen.getByRole("button", { name: "曲线" }));
    fireEvent.click(screen.getByRole("button", { name: "收起侧边栏" }));
    expect(screen.getByLabelText("侧边导航栏")).toHaveAttribute(
      "data-collapsed",
      "true",
    );

    // Remount -> persisted range, agent, trend style, and collapsed sidebar restore cleanly
    firstRender.unmount();
    renderDashboard();
    expect(await screen.findByTitle("时间范围：近 7 天")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Codex" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByRole("button", { name: "曲线" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByLabelText("侧边导航栏")).toHaveAttribute(
      "data-collapsed",
      "true",
    );
  });
});
