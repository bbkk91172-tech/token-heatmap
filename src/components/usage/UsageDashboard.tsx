import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import {
  BarChart3,
  Database,
  Grid3X3,
  RefreshCw,
  Sparkles,
  TrendingUp,
} from "lucide-react";
import { AppSidebar } from "@/components/layout/AppSidebar";
import {
  MAX_AUTO_SYNC_MINUTES,
  MIN_AUTO_SYNC_MINUTES,
  useAppSettings,
} from "@/context/AppSettingsContext";
import { usageApi } from "@/lib/api/usage";
import {
  usageKeys,
  useDetectCcSwitchDb,
  useModelStats,
  usePricingStatus,
  useSessionUsageLastSync,
  useUsageEventBridge,
  useUsageSummary,
  useUsageSummaryByApp,
} from "@/lib/query/usage";
import {
  canShowHeatmapForRange,
  formatUsageRangeTriggerLabel,
  isLargeHeatmapRange,
  parseStoredUsageRange,
  resolvePreviousUsageRange,
} from "@/lib/usageRange";
import { cn } from "@/lib/utils";
import type {
  AppTypeFilter,
  UsageMetric,
  UsageRangeSelection,
} from "@/types/usage";
import { AgentFilterBar } from "./AgentFilterBar";
import { ImportCcSwitchDialog } from "./ImportCcSwitchDialog";
import { ModelStatsTable } from "./ModelStatsTable";
import { UsageHeader, type Page } from "./UsageHeader";
import { UsageHeatmap } from "./UsageHeatmap";
import { UsageHero } from "./UsageHero";
import { UsageTrendChart } from "./LazyUsageTrendChart";
import { fmtInt } from "./format";
import "./pages.css";

const SubscriptionsPage = lazy(() => import("../subscriptions/SubscriptionsPage"));
const SettingsPage = lazy(() => import("./SettingsPage"));

const METRIC_STORAGE_KEY = "token-heatmap.active-metric";
const RANGE_STORAGE_KEY = "token-heatmap.active-range";
const APP_TYPE_STORAGE_KEY = "token-heatmap.active-app";
const TREND_STYLE_STORAGE_KEY = "token-heatmap.preferred-trend-style";
const SIDEBAR_COLLAPSED_STORAGE_KEY = "token-heatmap.sidebar-collapsed";
const IMPORT_DOT_DISMISSED_KEY = "token-heatmap.ccswitch-import-seen";
const VALID_METRICS: ReadonlyArray<UsageMetric> = [
  "cost",
  "requests",
  "tokens",
  "hitRate",
];

function readStorage(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // ignore storage failures
  }
}

function readInitialMetric(): UsageMetric {
  const raw = readStorage(METRIC_STORAGE_KEY);
  if (raw && VALID_METRICS.includes(raw as UsageMetric)) {
    return raw as UsageMetric;
  }
  return "tokens";
}

function readInitialRange(): UsageRangeSelection {
  return parseStoredUsageRange(readStorage(RANGE_STORAGE_KEY));
}

function readInitialAppType(): AppTypeFilter {
  const raw = readStorage(APP_TYPE_STORAGE_KEY);
  if (!raw || raw.length > 64) return "all";
  return raw;
}

function readInitialTrendStyle(): "bar" | "area" {
  const raw = readStorage(TREND_STYLE_STORAGE_KEY);
  return raw === "area" ? "area" : "bar";
}

function readInitialSidebarCollapsed(): boolean {
  return readStorage(SIDEBAR_COLLAPSED_STORAGE_KEY) === "1";
}

function readImportDotSeen(): boolean {
  return readStorage(IMPORT_DOT_DISMISSED_KEY) === "1";
}

type OverviewChartMode = "heatmap" | "bar" | "area";

const FALLBACK_PREV_RANGE: UsageRangeSelection = { preset: "all" };

export function UsageDashboard() {
  const queryClient = useQueryClient();
  const { settings, settingsLoaded, pushToast } = useAppSettings();

  const [range, setRange] = useState<UsageRangeSelection>(readInitialRange);
  const [page, setPage] = useState<Page>("usage");
  const [visitedPages, setVisitedPages] = useState<Record<Page, boolean>>({
    usage: true,
    subscriptions: false,
    settings: false,
  });
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(
    readInitialSidebarCollapsed,
  );
  const [appType, setAppType] = useState<AppTypeFilter>(readInitialAppType);
  const [model, setModel] = useState<string | undefined>(undefined);
  const [metric, setMetric] = useState<UsageMetric>(readInitialMetric);
  const [preferredTrendStyle, setPreferredTrendStyle] = useState<
    "bar" | "area"
  >(readInitialTrendStyle);
  const [chartModeOverride, setChartModeOverride] =
    useState<OverviewChartMode | null>(null);
  const [importOpen, setImportOpen] = useState(false);
  const [importDotSeen, setImportDotSeen] = useState<boolean>(readImportDotSeen);
  const [syncing, setSyncing] = useState(false);
  const [syncingPricing, setSyncingPricing] = useState(false);
  const [lastManualSyncAt, setLastManualSyncAt] = useState<number | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const syncingRef = useRef(false);
  const syncingPricingRef = useRef(false);

  // Per-page scroll refs & saved scroll positions so switching pages preserves scroll & UI state
  const scrollRefs = useRef<Record<Page, HTMLDivElement | null>>({
    usage: null,
    subscriptions: null,
    settings: null,
  });
  const scrollPositions = useRef<Record<Page, number>>({
    usage: 0,
    subscriptions: 0,
    settings: 0,
  });

  // Listen to backend "usage-updated" event to keep all queries fresh
  useUsageEventBridge();

  // Listen to backend daily spending budget alert events
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    const bind = async () => {
      try {
        const stop = await listen<{ message?: string }>("budget-alert", (ev) => {
          if (ev.payload?.message) {
            pushToast(ev.payload.message, "warning");
          }
        });
        if (!active) stop();
        else unlisten = stop;
      } catch {
        // Non-Tauri environment
      }
    };
    void bind();
    return () => {
      active = false;
      unlisten?.();
    };
  }, [pushToast]);

  // Keep relative sync timestamp fresh every 30s
  useEffect(() => {
    const id = window.setInterval(() => setNowMs(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, []);

  const handlePageChange = useCallback(
    (next: Page) => {
      if (next === page) return;
      const currentEl = scrollRefs.current[page];
      if (currentEl) {
        scrollPositions.current[page] = currentEl.scrollTop;
      }
      setVisitedPages((prev) => (prev[next] ? prev : { ...prev, [next]: true }));
      setPage(next);
    },
    [page],
  );

  useLayoutEffect(() => {
    const el = scrollRefs.current[page];
    if (el) {
      el.scrollTop = scrollPositions.current[page] ?? 0;
    }
  }, [page]);

  const handleToggleSidebar = useCallback(() => {
    setSidebarCollapsed((prev) => {
      const next = !prev;
      writeStorage(SIDEBAR_COLLAPSED_STORAGE_KEY, next ? "1" : "0");
      return next;
    });
  }, []);

  const handleMetricChange = useCallback((next: UsageMetric) => {
    setMetric(next);
    writeStorage(METRIC_STORAGE_KEY, next);
  }, []);

  const markImportSeen = useCallback(() => {
    setImportDotSeen(true);
    writeStorage(IMPORT_DOT_DISMISSED_KEY, "1");
  }, []);

  const scopedAppType = appType === "all" ? undefined : appType;

  const { data: lastBackendSyncAt } = useSessionUsageLastSync();
  const { data: ccSwitchDb, isLoading: detectingCcSwitch } =
    useDetectCcSwitchDb();
  const { data: pricingStatus } = usePricingStatus();

  const { data: summary, isLoading: summaryLoading } = useUsageSummary(range, {
    appType: scopedAppType,
    model,
  });

  // Period-over-period comparison anchored to 5-minute buckets to prevent unnecessary refetches
  const comparisonAnchorMs = Math.floor(nowMs / 300_000) * 300_000;
  const previousPeriod = useMemo(
    () => resolvePreviousUsageRange(range, comparisonAnchorMs),
    [range, comparisonAnchorMs],
  );
  const { data: previousSummary } = useUsageSummary(
    previousPeriod?.range ?? FALLBACK_PREV_RANGE,
    { appType: scopedAppType, model },
    { enabled: previousPeriod != null },
  );

  // Notify native Splash Screen once theme settings & initial summary are ready
  const splashReadyNotifiedRef = useRef(false);
  useEffect(() => {
    if (splashReadyNotifiedRef.current) return;
    const emitReady = () => {
      if (splashReadyNotifiedRef.current) return;
      splashReadyNotifiedRef.current = true;
      void usageApi.notifySplashMainReady?.().catch(() => {
        // Ignore outside Tauri runtime (e.g. unit tests / browser preview)
      });
    };

    if (settingsLoaded && !summaryLoading) {
      emitReady();
      return;
    }

    const fallbackId = window.setTimeout(emitReady, 1200);
    return () => window.clearTimeout(fallbackId);
  }, [settingsLoaded, summaryLoading]);

  const { data: apps = [] } = useUsageSummaryByApp(range, model);
  const { data: allTimeApps = [] } = useUsageSummaryByApp(
    { preset: "all" },
    undefined,
  );

  // Query models for current range + appType (without filtering out siblings by `model`)
  const { data: models = [], isLoading: modelsLoading } = useModelStats(range, {
    appType: scopedAppType,
  });

  // Check if entire database is empty (for friendly onboarding callout)
  const { data: allTimeSummary } = useUsageSummary(
    { preset: "all" },
    undefined,
  );
  const isAllTimeEmpty =
    allTimeSummary != null && allTimeSummary.totalRequests === 0;

  const runSync = useCallback(
    async (silent: boolean) => {
      if (syncingRef.current) return;
      syncingRef.current = true;
      setSyncing(true);
      try {
        const res = await usageApi.syncSessionUsage();
        const now = Date.now();
        setLastManualSyncAt(now);
        setNowMs(now);
        await queryClient.invalidateQueries({ queryKey: usageKeys.all });

        if (!silent) {
          const text =
            res.imported > 0
              ? `同步完成：扫描 ${fmtInt(res.filesScanned)} 个文件，新增 ${fmtInt(res.imported)} 条用量记录`
              : `已是最新：共扫描 ${fmtInt(res.filesScanned)} 个会话文件`;
          if (res.errors.length > 0) {
            pushToast(`${text}（${res.errors.length} 个文件解析异常）`, "warning");
          } else {
            pushToast(text, "success");
          }
        }
      } catch (err) {
        if (!silent) {
          pushToast(`同步失败：${String(err)}`, "error");
        }
      } finally {
        syncingRef.current = false;
        setSyncing(false);
      }
    },
    [queryClient, pushToast],
  );

  const handleSyncPricing = useCallback(async () => {
    if (syncingPricingRef.current) return;
    syncingPricingRef.current = true;
    setSyncingPricing(true);
    try {
      const status = await usageApi.syncLiteLlmPricing();
      setNowMs(Date.now());
      await queryClient.invalidateQueries({ queryKey: usageKeys.all });
      const recalcCount = status.recalculatedLogs + status.recalculatedRollups;
      const suffix =
        recalcCount > 0
          ? `，已按官方 API 单价重算 ${fmtInt(recalcCount)} 条记录`
          : "";
      pushToast(
        `已从 LiteLLM 同步 ${fmtInt(status.syncedModelCount)} 个官方模型单价${suffix}`,
        "success",
      );
    } catch (err) {
      pushToast(`同步 LiteLLM 价格失败：${String(err)}`, "error");
    } finally {
      syncingPricingRef.current = false;
      setSyncingPricing(false);
    }
  }, [queryClient, pushToast]);

  const lastSyncAt = useMemo(() => {
    const a = lastManualSyncAt ?? 0;
    const b = lastBackendSyncAt ?? 0;
    const best = Math.max(a, b);
    return best > 0 ? best : null;
  }, [lastManualSyncAt, lastBackendSyncAt]);

  const rangeLabel = useMemo(
    () => formatUsageRangeTriggerLabel(range, nowMs),
    [range, nowMs],
  );

  const handleRangeChange = useCallback((next: UsageRangeSelection) => {
    setRange(next);
    setChartModeOverride(null);
    writeStorage(RANGE_STORAGE_KEY, JSON.stringify(next));
  }, []);

  const handleAppTypeChange = useCallback(
    (next: AppTypeFilter) => {
      setAppType(next);
      writeStorage(APP_TYPE_STORAGE_KEY, next);
      if (next !== appType) {
        setModel(undefined);
      }
    },
    [appType],
  );

  const handleClearFilters = useCallback(() => {
    const defaultRange: UsageRangeSelection = { preset: "all" };
    setRange(defaultRange);
    setChartModeOverride(null);
    setAppType("all");
    setModel(undefined);
    writeStorage(RANGE_STORAGE_KEY, JSON.stringify(defaultRange));
    writeStorage(APP_TYPE_STORAGE_KEY, "all");
  }, []);

  const handleApplyHeatmapRange = useCallback(
    (nextRange: UsageRangeSelection) => {
      setRange(nextRange);
      setChartModeOverride(null);
      writeStorage(RANGE_STORAGE_KEY, JSON.stringify(nextRange));
      pushToast("已将选中日期区间应用到全局筛选", "info");
    },
    [pushToast],
  );

  const canShowHeatmap = useMemo(
    () => canShowHeatmapForRange(range, nowMs),
    [range, nowMs],
  );
  const defaultChartMode: OverviewChartMode = useMemo(
    () =>
      isLargeHeatmapRange(range, nowMs) ? "heatmap" : preferredTrendStyle,
    [range, nowMs, preferredTrendStyle],
  );
  const activeChartMode: OverviewChartMode =
    chartModeOverride != null &&
    (chartModeOverride !== "heatmap" || canShowHeatmap)
      ? chartModeOverride
      : defaultChartMode;

  const handleSelectChartMode = useCallback((next: OverviewChartMode) => {
    if (next === "bar" || next === "area") {
      setPreferredTrendStyle(next);
      writeStorage(TREND_STYLE_STORAGE_KEY, next);
    }
    setChartModeOverride(next);
  }, []);

  const chartModeSwitcher = (
    <div
      role="group"
      aria-label="图表视图"
      className="inline-flex items-center rounded-md border border-border bg-subtle p-0.5"
    >
      {canShowHeatmap && (
        <button
          type="button"
          aria-pressed={activeChartMode === "heatmap"}
          title="每日热力图"
          onClick={() => handleSelectChartMode("heatmap")}
          className={cn(
            "inline-flex h-5 items-center gap-1 rounded px-1.5 text-[11px] transition-colors",
            activeChartMode === "heatmap"
              ? "bg-surface font-medium text-fg-1 shadow-surface-sm"
              : "text-fg-3 hover:text-fg-1",
          )}
        >
          <Grid3X3 className="h-3 w-3" />
          <span>热力图</span>
        </button>
      )}
      <button
        type="button"
        aria-pressed={activeChartMode === "bar"}
        title="柱状图"
        onClick={() => handleSelectChartMode("bar")}
        className={cn(
          "inline-flex h-5 items-center gap-1 rounded px-1.5 text-[11px] transition-colors",
          activeChartMode === "bar"
            ? "bg-surface font-medium text-fg-1 shadow-surface-sm"
            : "text-fg-3 hover:text-fg-1",
        )}
      >
        <BarChart3 className="h-3 w-3" />
        <span>柱状</span>
      </button>
      <button
        type="button"
        aria-pressed={activeChartMode === "area"}
        title="曲线图"
        onClick={() => handleSelectChartMode("area")}
        className={cn(
          "inline-flex h-5 items-center gap-1 rounded px-1.5 text-[11px] transition-colors",
          activeChartMode === "area"
            ? "bg-surface font-medium text-fg-1 shadow-surface-sm"
            : "text-fg-3 hover:text-fg-1",
        )}
      >
        <TrendingUp className="h-3 w-3" />
        <span>曲线</span>
      </button>
    </div>
  );

  const showImportDot = Boolean(ccSwitchDb?.found) && !importDotSeen;
  const showSettingsDot = showImportDot || Boolean(pricingStatus?.lastError);
  const autoSyncMinutes = Math.min(
    MAX_AUTO_SYNC_MINUTES,
    Math.max(
      MIN_AUTO_SYNC_MINUTES,
      Math.round(settings.autoSyncIntervalSec / 60),
    ),
  );

  const openImport = useCallback(() => {
    setImportOpen(true);
    markImportSeen();
  }, [markImportSeen]);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-app text-fg-1">
      <UsageHeader
        syncing={syncing}
        lastSyncAt={lastSyncAt}
        nowMs={nowMs}
        onSync={() => void runSync(false)}
      />

      <div className="flex min-h-0 flex-1 overflow-hidden">
        <AppSidebar
          page={page}
          onPage={handlePageChange}
          collapsed={sidebarCollapsed}
          onToggleCollapse={handleToggleSidebar}
          showSettingsDot={showSettingsDot}
          autoSyncMinutes={autoSyncMinutes}
        />

        <main className="relative min-w-0 flex-1 overflow-hidden">
          {/* Usage Statistics Pane (kept mounted so scroll, hero expand, and heatmap drawer persist) */}
          <div
            ref={(el) => {
              scrollRefs.current.usage = el;
            }}
            hidden={page !== "usage"}
            className="page-enter usage-workspace h-full w-full overflow-y-auto"
          >
            <div className="usage-workspace-inner mx-auto flex w-full max-w-[1360px] flex-col gap-3.5 px-5 py-4">
              {/* Global Filter Bar */}
              <AgentFilterBar
                range={range}
                rangeLabel={rangeLabel}
                onRangeChange={handleRangeChange}
                appType={appType}
                onAppTypeChange={handleAppTypeChange}
                apps={apps}
                allTimeApps={allTimeApps}
                model={model}
                onModelChange={setModel}
                models={models}
                onClearFilters={handleClearFilters}
              />

              {/* Friendly Empty-State Onboarding Banner */}
              {isAllTimeEmpty && (
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-action/30 bg-action-soft px-4 py-3 text-xs">
                  <div className="flex items-center gap-2.5">
                    <Sparkles className="h-4 w-4 shrink-0 text-action-text" />
                    <div>
                      <span className="font-semibold text-fg-1">
                        尚未检测到本地 AI 用量记录
                      </span>
                      <span className="ml-2 text-fg-2">
                        可点击立即扫描本机 AI 编程工具日志
                        {ccSwitchDb?.found
                          ? "，或一键只读导入已检测到的 cc-switch 历史数据库"
                          : ""}
                        。
                      </span>
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <button
                      type="button"
                      disabled={syncing}
                      onClick={() => void runSync(false)}
                      className="inline-flex h-7 items-center gap-1.5 rounded-md bg-action px-3 text-xs font-semibold text-action-fg transition-opacity hover:opacity-90 disabled:opacity-50"
                    >
                      <RefreshCw className="h-3.5 w-3.5" />
                      <span>扫描本地会话</span>
                    </button>
                    {ccSwitchDb?.found && (
                      <button
                        type="button"
                        onClick={openImport}
                        className="inline-flex h-7 items-center gap-1.5 rounded-md border border-strong bg-surface px-3 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle"
                      >
                        <Database className="h-3.5 w-3.5" />
                        <span>导入 cc-switch 历史</span>
                      </button>
                    )}
                  </div>
                </div>
              )}

              {/* Responsive Container-Query Dual-Column Workspace on Wide Monitors */}
              <div className="usage-main-grid">
                {/* Unified Overview Card: 4 KPI Cards + Adaptive Heatmap / Bar / Curve Chart */}
                <div className="usage-panel overview-panel min-w-0 rounded-xl border border-border bg-surface shadow-surface-sm">
                  <UsageHero
                    summary={summary}
                    previousSummary={previousPeriod ? previousSummary : undefined}
                    comparisonLabel={previousPeriod?.label}
                    apps={apps}
                    appType={scopedAppType}
                    isLoading={summaryLoading}
                    metric={metric}
                    onMetricChange={handleMetricChange}
                  />
                  <div className="min-h-[296px]">
                    <div
                      key={activeChartMode === "heatmap" ? "heatmap" : "trend"}
                      className="chart-stage-enter"
                    >
                      {activeChartMode === "heatmap" ? (
                        <UsageHeatmap
                          metric={metric}
                          range={range}
                          appType={scopedAppType}
                          model={model}
                          onApplyRange={handleApplyHeatmapRange}
                          headerActions={chartModeSwitcher}
                        />
                      ) : (
                        <UsageTrendChart
                          range={range}
                          metric={metric}
                          appType={scopedAppType}
                          model={model}
                          chartType={activeChartMode}
                          onChartTypeChange={handleSelectChartMode}
                          expectedRequests={summary?.totalRequests}
                          headerActions={chartModeSwitcher}
                          onBackToHeatmap={
                            !canShowHeatmap
                              ? () => handleRangeChange({ preset: "all" })
                              : undefined
                          }
                        />
                      )}
                    </div>
                  </div>
                </div>

                {/* Streamlined Model Ranking Table */}
                <div className="usage-model-col min-w-0">
                  <ModelStatsTable
                    stats={models}
                    isLoading={modelsLoading}
                    selectedModel={model}
                    onSelectModel={setModel}
                  />
                </div>
              </div>
            </div>
          </div>

          {/* Subscriptions Pane (lazy-mounted on first visit, kept alive thereafter) */}
          {visitedPages.subscriptions && (
            <div
              ref={(el) => {
                scrollRefs.current.subscriptions = el;
              }}
              hidden={page !== "subscriptions"}
              className="page-enter h-full w-full overflow-y-auto"
            >
              <Suspense
                fallback={
                  <div className="desktop-page">
                    <div className="skeleton-block h-8 w-36 rounded-md" />
                    <div className="skeleton-block h-24 w-full rounded-xl" />
                    <div className="subscription-grid">
                      <div className="skeleton-block h-44 w-full rounded-xl" />
                      <div className="skeleton-block h-44 w-full rounded-xl" />
                    </div>
                  </div>
                }
              >
                <SubscriptionsPage nowMs={nowMs} pricing={pricingStatus} />
              </Suspense>
            </div>
          )}

          {/* Settings Pane (lazy-mounted on first visit, kept alive thereafter) */}
          {visitedPages.settings && (
            <div
              ref={(el) => {
                scrollRefs.current.settings = el;
              }}
              hidden={page !== "settings"}
              className="page-enter h-full w-full overflow-y-auto"
            >
              <Suspense
                fallback={
                  <div className="desktop-page">
                    <div className="skeleton-block h-8 w-24 rounded-md" />
                    <div className="settings-layout">
                      <div className="skeleton-block h-80 w-full rounded-xl" />
                      <div className="settings-stack">
                        <div className="skeleton-block h-44 w-full rounded-xl" />
                        <div className="skeleton-block h-44 w-full rounded-xl" />
                      </div>
                    </div>
                  </div>
                }
              >
                <SettingsPage
                  pricing={pricingStatus}
                  onImport={openImport}
                  onPricing={handleSyncPricing}
                  syncingPricing={syncingPricing}
                  onSync={() => void runSync(false)}
                  syncing={syncing}
                  showImportDot={showImportDot}
                />
              </Suspense>
            </div>
          )}
        </main>
      </div>

      <ImportCcSwitchDialog
        open={importOpen}
        onOpenChange={setImportOpen}
        dbInfo={ccSwitchDb}
        isDetecting={detectingCcSwitch}
        onImported={markImportSeen}
      />
    </div>
  );
}
