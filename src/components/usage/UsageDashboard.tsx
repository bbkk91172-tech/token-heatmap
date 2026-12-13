import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  BarChart3,
  Database,
  Grid3X3,
  RefreshCw,
  Sparkles,
  TrendingUp,
} from "lucide-react";
import { useAppSettings } from "@/context/AppSettingsContext";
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
import { UsageHeader } from "./UsageHeader";
import { UsageHeatmap } from "./UsageHeatmap";
import { UsageHero } from "./UsageHero";
import { UsageTrendChart } from "./LazyUsageTrendChart";
import { fmtInt } from "./format";

const METRIC_STORAGE_KEY = "token-heatmap.active-metric";
const IMPORT_DOT_DISMISSED_KEY = "token-heatmap.ccswitch-import-seen";
const VALID_METRICS: ReadonlyArray<UsageMetric> = [
  "cost",
  "requests",
  "tokens",
  "hitRate",
];

function readInitialMetric(): UsageMetric {
  try {
    const raw = window.localStorage.getItem(METRIC_STORAGE_KEY);
    if (raw && VALID_METRICS.includes(raw as UsageMetric)) {
      return raw as UsageMetric;
    }
  } catch {
    // ignore storage failures
  }
  return "tokens";
}

function readImportDotSeen(): boolean {
  try {
    return window.localStorage.getItem(IMPORT_DOT_DISMISSED_KEY) === "1";
  } catch {
    return false;
  }
}

type OverviewChartMode = "heatmap" | "bar" | "area";

export function UsageDashboard() {
  const queryClient = useQueryClient();
  const { settings, settingsLoaded, pushToast } = useAppSettings();

  const [range, setRange] = useState<UsageRangeSelection>({ preset: "all" });
  const [appType, setAppType] = useState<AppTypeFilter>("all");
  const [model, setModel] = useState<string | undefined>(undefined);
  const [metric, setMetric] = useState<UsageMetric>(readInitialMetric);
  const [preferredTrendStyle, setPreferredTrendStyle] = useState<
    "bar" | "area"
  >("bar");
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

  // Listen to backend "usage-updated" event to keep all queries fresh
  useUsageEventBridge();

  // Keep relative sync timestamp fresh every 30s
  useEffect(() => {
    const id = window.setInterval(() => setNowMs(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, []);

  const handleMetricChange = useCallback((next: UsageMetric) => {
    setMetric(next);
    try {
      window.localStorage.setItem(METRIC_STORAGE_KEY, next);
    } catch {
      // ignore
    }
  }, []);

  const markImportSeen = useCallback(() => {
    setImportDotSeen(true);
    try {
      window.localStorage.setItem(IMPORT_DOT_DISMISSED_KEY, "1");
    } catch {
      // ignore
    }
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
      // This effect runs after the dashboard commits. Hidden WebViews can
      // throttle animation frames, so signal readiness directly.
      emitReady();
      return;
    }

    const fallbackId = window.setTimeout(emitReady, 1200);
    return () => window.clearTimeout(fallbackId);
  }, [settingsLoaded, summaryLoading]);

  const { data: apps = [] } = useUsageSummaryByApp(range, model);

  // Query models for current range + appType (without filtering out siblings by `model`)
  // so both the model filter dropdown and the model ranking table let users switch/toggle smoothly.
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

  // Background periodic sync is owned by the Rust scheduler (5 min – 2 h, default 30 min)
  // and broadcasts "usage-updated" via useUsageEventBridge() upon each refresh.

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

  const handleRangeChange = (next: UsageRangeSelection) => {
    setRange(next);
    setChartModeOverride(null);
  };

  const handleAppTypeChange = (next: AppTypeFilter) => {
    setAppType(next);
    if (next !== appType) {
      setModel(undefined);
    }
  };

  const handleClearFilters = () => {
    setRange({ preset: "all" });
    setChartModeOverride(null);
    setAppType("all");
    setModel(undefined);
  };

  const handleApplyHeatmapRange = (nextRange: UsageRangeSelection) => {
    setRange(nextRange);
    setChartModeOverride(null);
    pushToast("已将选中日期区间应用到全局筛选", "info");
  };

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

  const handleSelectChartMode = (next: OverviewChartMode) => {
    if (next === "bar" || next === "area") {
      setPreferredTrendStyle(next);
    }
    setChartModeOverride(next);
  };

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

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-app text-fg-1">
      <UsageHeader
        syncing={syncing}
        lastSyncAt={lastSyncAt}
        nowMs={nowMs}
        onSync={() => void runSync(false)}
        pricingStatus={pricingStatus}
        syncingPricing={syncingPricing}
        onSyncPricing={() => void handleSyncPricing()}
        onOpenImport={() => {
          setImportOpen(true);
          markImportSeen();
        }}
        showImportDot={showImportDot}
      />

      <main className="flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[1320px] flex-col gap-3.5 px-5 py-4">
          {/* Global Filter Bar */}
          <AgentFilterBar
            range={range}
            rangeLabel={rangeLabel}
            onRangeChange={handleRangeChange}
            appType={appType}
            onAppTypeChange={handleAppTypeChange}
            apps={apps}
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
                    onClick={() => {
                      setImportOpen(true);
                      markImportSeen();
                    }}
                    className="inline-flex h-7 items-center gap-1.5 rounded-md border border-strong bg-surface px-3 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle"
                  >
                    <Database className="h-3.5 w-3.5" />
                    <span>导入 cc-switch 历史</span>
                  </button>
                )}
              </div>
            </div>
          )}

          {/* Unified Overview Card: 4 KPI Cards + Adaptive Heatmap / Bar / Curve Chart */}
          <div className="usage-panel overview-panel rounded-xl border border-border bg-surface shadow-surface-sm">
            <UsageHero
              summary={summary}
              apps={apps}
              appType={scopedAppType}
              isLoading={summaryLoading}
              metric={metric}
              onMetricChange={handleMetricChange}
            />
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

          {/* Streamlined Single-Card Model Ranking Table */}
          <ModelStatsTable
            stats={models}
            isLoading={modelsLoading}
            selectedModel={model}
            onSelectModel={setModel}
          />
        </div>
      </main>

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
