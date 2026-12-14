import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { AppSettingsProvider } from "@/context/AppSettingsContext";
import { UsageDashboard } from "@/components/usage/UsageDashboard";
import { usageApi } from "@/lib/api/usage";
import { localDay, type Subscription, type SubscriptionDay } from "@/lib/subscriptions";
import { THEME_STYLES, type AppSettings, type UsageSummary } from "@/types/usage";

vi.mock("@/lib/api/usage", () => ({
  usageApi: {
    getUsageSummary: vi.fn(),
    getUsageSummaryByApp: vi.fn(),
    getUsageTrends: vi.fn(),
    getUsageFirstDate: vi.fn(),
    getModelStats: vi.fn(),
    getSubscriptions: vi.fn(),
    saveSubscriptions: vi.fn(),
    getSubscriptionUsage: vi.fn(),
    getSessionUsageLastSync: vi.fn(),
    detectCcSwitchDb: vi.fn(),
    syncSessionUsage: vi.fn(),
    getAppSettings: vi.fn(),
    saveAppSettings: vi.fn(),
    fetchExchangeRates: vi.fn(),
    getPricingStatus: vi.fn(),
    syncLiteLlmPricing: vi.fn(),
    getAutostartEnabled: vi.fn().mockResolvedValue(false),
    setAutostartEnabled: vi.fn().mockResolvedValue(true),
    sendTestBudgetAlert: vi.fn().mockResolvedValue(undefined),
    notifySplashMainReady: vi.fn().mockResolvedValue(undefined),
  },
}));

const MOCK_SUMMARY: UsageSummary = {
  totalRequests: 20,
  totalCost: "100.000000",
  totalInputTokens: 200_000,
  totalOutputTokens: 100_000,
  totalCacheCreationTokens: 0,
  totalCacheReadTokens: 0,
  successRate: 100,
  realTotalTokens: 300_000,
  cacheHitRate: 0,
};

const BASE_SETTINGS: AppSettings = {
  theme: "dark",
  themeStyle: "apple",
  currency: "CNY",
  cnyRate: 8,
  autoSyncIntervalSec: 1800,
};

function renderApp() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <AppSettingsProvider>
        <UsageDashboard />
      </AppSettingsProvider>
    </QueryClientProvider>,
  );
}

describe("Multi-page navigation, subscriptions, and settings", () => {
  const today = localDay(new Date());

  beforeEach(() => {
    vi.clearAllMocks();
    window.localStorage.clear();

    vi.mocked(usageApi.getAppSettings).mockResolvedValue(BASE_SETTINGS);
    vi.mocked(usageApi.saveAppSettings).mockResolvedValue(undefined);
    vi.mocked(usageApi.fetchExchangeRates).mockRejectedValue(new Error("offline"));
    vi.mocked(usageApi.getUsageSummary).mockResolvedValue(MOCK_SUMMARY);
    vi.mocked(usageApi.getUsageSummaryByApp).mockResolvedValue([]);
    vi.mocked(usageApi.getUsageTrends).mockResolvedValue([]);
    vi.mocked(usageApi.getUsageFirstDate).mockResolvedValue(today);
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
      syncedModelCount: 429,
      totalPricingCount: 542,
      recalculatedLogs: 0,
      recalculatedRollups: 0,
      source: "litellm-github",
      lastError: null,
    });
    vi.mocked(usageApi.saveSubscriptions).mockResolvedValue(undefined);
  });

  afterEach(() => {
    document.documentElement.classList.remove("dark", "theme-switching");
    delete document.documentElement.dataset.themeStyle;
  });

  it("navigates between 用量统计 / 我的订阅 / 设置 while preserving usage filters and supports all 5 themes", async () => {
    vi.mocked(usageApi.getSubscriptions).mockResolvedValue([]);
    vi.mocked(usageApi.getSubscriptionUsage).mockResolvedValue([]);

    renderApp();

    // Verify usage page starts active and change filter to '近 30 天'
    expect(await screen.findByText("每日热力图")).toBeInTheDocument();
    fireEvent.click(screen.getByTitle("时间范围：全部"));
    fireEvent.click(screen.getByRole("button", { name: "近 30 天" }));
    expect(await screen.findByTitle("时间范围：近 30 天")).toBeInTheDocument();

    // Expand token breakdown on Usage page to confirm state stays mounted across page navigation
    fireEvent.click(screen.getByRole("button", { name: "展开 Token 构成" }));
    expect(screen.getByRole("button", { name: "收起 Token 构成" })).toHaveAttribute(
      "aria-expanded",
      "true",
    );

    // Switch to '我的订阅' -> sees empty onboarding state
    const nav = screen.getByRole("navigation", { name: "主导航" });
    fireEvent.click(within(nav).getByRole("button", { name: "我的订阅" }));
    expect(
      await screen.findByText("这段时间的用量，按 API 计费值多少钱？", {}, { timeout: 3000 }),
    ).toBeInTheDocument();

    // Switch to '设置' -> test all 5 themes, mode toggle, and desktop tray/autostart/budget switches
    fireEvent.click(within(nav).getByRole("button", { name: "设置" }));
    expect(
      await screen.findByRole("heading", { name: "设置" }, { timeout: 3000 }),
    ).toBeInTheDocument();

    for (const [style, label] of [
      ["claude", "Claude"],
      ["github", "GitHub"],
      ["linear", "Linear"],
      ["vercel", "Vercel"],
      ["apple", "Apple"],
    ] as const) {
      fireEvent.click(screen.getByRole("radio", { name: label }));
      expect(document.documentElement.dataset.themeStyle).toBe(style);
    }
    expect(THEME_STYLES).toHaveLength(5);

    fireEvent.click(screen.getByRole("button", { name: "浅色" }));
    expect(document.documentElement).not.toHaveClass("dark");

    // Verify new tray, autostart, and daily budget controls in Settings
    expect(
      screen.getByRole("switch", { name: "关闭窗口最小化到系统托盘" }),
    ).toHaveAttribute("aria-checked", "true");
    const budgetSwitch = screen.getByRole("switch", { name: "启用每日消费提醒" });
    expect(budgetSwitch).toHaveAttribute("aria-checked", "false");
    fireEvent.click(budgetSwitch);
    expect(screen.getByLabelText("每日消费提醒金额")).toBeInTheDocument();

    // Return to '用量统计' -> previous '近 30 天' filter AND expanded Hero breakdown are both preserved without remounting
    fireEvent.click(within(nav).getByRole("button", { name: "用量统计" }));
    expect(await screen.findByTitle("时间范围：近 30 天")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "收起 Token 构成" })).toHaveAttribute(
      "aria-expanded",
      "true",
    );
  });

  it("renders executive overview card + concurrent GPT subscriptions (¥800 value, ¥160 paid, ¥640 saved, 5x), supports adding, period toggling, and deleting", async () => {
    let savedPlans: Subscription[] = [
      {
        id: "gpt-1",
        brand: "gpt",
        vendor: "",
        name: "GPT Plus #1",
        start: today,
        months: 2,
        currency: "CNY",
        amountCents: 10000,
        models: [],
        prefixes: [],
      },
      {
        id: "gpt-2",
        brand: "gpt",
        vendor: "",
        name: "GPT Plus #2",
        start: today,
        months: 2,
        currency: "CNY",
        amountCents: 6000,
        models: [],
        prefixes: [],
      },
    ];
    const rows: SubscriptionDay[] = [
      { date: today, model: "gpt-5.4", requests: 12, tokens: 600_000, usd: "77.5" },
      { date: today, model: "gpt-5-mini", requests: 8, tokens: 200_000, usd: "22.5" },
    ];

    vi.mocked(usageApi.getSubscriptions).mockImplementation(async () => savedPlans);
    vi.mocked(usageApi.getSubscriptionUsage).mockResolvedValue(rows);
    vi.mocked(usageApi.saveSubscriptions).mockImplementation(async (next) => {
      savedPlans = next;
    });

    renderApp();

    const nav = screen.getByRole("navigation", { name: "主导航" });
    fireEvent.click(within(nav).getByRole("button", { name: "我的订阅" }));

    // Cumulative view: executive overview banner + vendor card (¥800 value, ¥160 paid, ¥640 saved, 5 倍)
    expect(await screen.findByText(/整期实付 ¥160\.00/, {}, { timeout: 3000 })).toBeInTheDocument();
    const overview = screen.getByLabelText("订阅价值总览");
    expect(within(overview).getByText("订阅期累计共省下")).toBeInTheDocument();
    expect(within(overview).getByText("¥640.00")).toBeInTheDocument();
    expect(within(overview).getByText("综合回本 5×")).toBeInTheDocument();

    expect(screen.getByText(/预计节省 ¥640\.00/)).toBeInTheDocument();
    expect(screen.getByText("5 倍")).toBeInTheDocument();
    expect(screen.getByText("gpt-5.4")).toBeInTheDocument();
    expect(screen.getByText("gpt-5-mini")).toBeInTheDocument();
    expect(screen.getByText(/LiteLLM \(GitHub\)/)).toBeInTheDocument();

    // Switch to '本月' -> prorated cost ¥80 (¥50 + ¥30), saved ¥720, 10 倍
    fireEvent.click(screen.getByRole("button", { name: "本月" }));
    expect(await screen.findByText(/本月分摊 ¥80\.00/)).toBeInTheDocument();
    expect(within(overview).getByText("本月订阅共省下")).toBeInTheDocument();
    expect(within(overview).getByText("综合回本 10×")).toBeInTheDocument();
    expect(screen.getByText(/预计节省 ¥720\.00/)).toBeInTheDocument();
    expect(screen.getByText("10 倍")).toBeInTheDocument();

    // Add a Claude subscription via modal
    fireEvent.click(screen.getByRole("button", { name: "添加订阅" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Claude" }));
    fireEvent.change(within(dialog).getByLabelText("订阅名称"), {
      target: { value: "Claude Pro" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "保存订阅" }));

    await waitFor(() => {
      expect(usageApi.saveSubscriptions).toHaveBeenCalledTimes(1);
    });
    expect(savedPlans.some((p) => p.name === "Claude Pro" && p.brand === "claude")).toBe(true);

    // Delete the newly added Claude subscription
    fireEvent.click(await screen.findByRole("button", { name: "删除 Claude Pro" }));
    const deleteDialog = await screen.findByRole("dialog");
    fireEvent.click(within(deleteDialog).getByRole("button", { name: "确认删除" }));
    await waitFor(() => {
      expect(savedPlans.some((p) => p.name === "Claude Pro")).toBe(false);
    });
  });

  it("distinguishes free (¥0 hides ratio), blank fee, missing price, and zero-usage cards", async () => {
    const plans: Subscription[] = [
      {
        id: "free-claude",
        brand: "claude",
        vendor: "",
        name: "Claude 免费赠送",
        start: today,
        months: 1,
        currency: "CNY",
        amountCents: 0,
        models: [],
        prefixes: [],
      },
      {
        id: "missing-kimi",
        brand: "kimi",
        vendor: "",
        name: "Kimi 会员",
        start: today,
        months: 1,
        currency: "CNY",
        amountCents: 4900,
        models: [],
        prefixes: [],
      },
      {
        id: "empty-glm",
        brand: "glm",
        vendor: "",
        name: "GLM 套餐",
        start: today,
        months: 1,
        currency: "CNY",
        amountCents: null,
        models: [],
        prefixes: [],
      },
    ];
    const rows: SubscriptionDay[] = [
      { date: today, model: "claude-sonnet-4-6", requests: 5, tokens: 100_000, usd: "10" },
      { date: today, model: "kimi-k2-unpriced", requests: 3, tokens: 50_000, usd: null },
    ];

    vi.mocked(usageApi.getSubscriptions).mockResolvedValue(plans);
    vi.mocked(usageApi.getSubscriptionUsage).mockResolvedValue(rows);

    renderApp();
    const nav = screen.getByRole("navigation", { name: "主导航" });
    fireEvent.click(within(nav).getByRole("button", { name: "我的订阅" }));

    // Free plan: shows saving ¥80.00 and NO ratio badge
    expect(await screen.findByText(/整期实付 ¥0\.00/)).toBeInTheDocument();
    expect(screen.getByText(/预计节省 ¥80\.00/)).toBeInTheDocument();
    expect(screen.queryByText(/倍$/)).not.toBeInTheDocument();

    // Missing price plan: shows '1 个模型未计价'
    expect(screen.getByText("1 个模型未计价")).toBeInTheDocument();

    // Zero-usage plan: shows '统计期内暂无用量记录'
    expect(screen.getByText("统计期内暂无用量记录")).toBeInTheDocument();
  });
});
