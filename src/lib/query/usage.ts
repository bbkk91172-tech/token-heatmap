import { useEffect } from "react";
import {
  keepPreviousData,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { usageApi } from "@/lib/api/usage";
import { resolveUsageRange } from "@/lib/usageRange";
import type { UsageRangeSelection, UsageScopeFilters } from "@/types/usage";

export interface UsageQueryOptions {
  enabled?: boolean;
  refetchInterval?: number | false;
  bucketSeconds?: number;
}

export const usageKeys = {
  all: ["usage"] as const,
  summary: (
    preset: UsageRangeSelection["preset"],
    customStartDate: number | undefined,
    customEndDate: number | undefined,
    filters?: UsageScopeFilters,
    liveEndTime?: boolean,
  ) =>
    [
      ...usageKeys.all,
      "summary",
      preset,
      customStartDate ?? 0,
      customEndDate ?? 0,
      liveEndTime ?? false,
      filters?.appType ?? null,
      filters?.model ?? null,
    ] as const,
  summaryByApp: (
    preset: UsageRangeSelection["preset"],
    customStartDate: number | undefined,
    customEndDate: number | undefined,
    model?: string,
    liveEndTime?: boolean,
  ) =>
    [
      ...usageKeys.all,
      "summary-by-app",
      preset,
      customStartDate ?? 0,
      customEndDate ?? 0,
      liveEndTime ?? false,
      model ?? null,
    ] as const,
  trends: (
    preset: UsageRangeSelection["preset"],
    customStartDate: number | undefined,
    customEndDate: number | undefined,
    filters?: UsageScopeFilters,
    liveEndTime?: boolean,
    bucketSeconds?: number,
  ) =>
    [
      ...usageKeys.all,
      "trends",
      preset,
      customStartDate ?? 0,
      customEndDate ?? 0,
      liveEndTime ?? false,
      filters?.appType ?? null,
      filters?.model ?? null,
      bucketSeconds ?? null,
    ] as const,
  firstDate: (filters?: UsageScopeFilters) =>
    [
      ...usageKeys.all,
      "first-date",
      filters?.appType ?? null,
      filters?.model ?? null,
    ] as const,
  modelStats: (
    preset: UsageRangeSelection["preset"],
    customStartDate: number | undefined,
    customEndDate: number | undefined,
    filters?: UsageScopeFilters,
    liveEndTime?: boolean,
  ) =>
    [
      ...usageKeys.all,
      "model-stats",
      preset,
      customStartDate ?? 0,
      customEndDate ?? 0,
      liveEndTime ?? false,
      filters?.appType ?? null,
      filters?.model ?? null,
    ] as const,
  lastSync: () => [...usageKeys.all, "session-last-sync"] as const,
  ccSwitchDb: () => [...usageKeys.all, "ccswitch-db"] as const,
  pricingStatus: () => [...usageKeys.all, "pricing-status"] as const,
};

function normalizeFilters(filters?: UsageScopeFilters): UsageScopeFilters {
  return {
    appType:
      !filters?.appType || filters.appType === "all"
        ? undefined
        : filters.appType,
    model: filters?.model || undefined,
  };
}

export function useUsageSummary(
  range: UsageRangeSelection,
  filters?: UsageScopeFilters,
  options?: UsageQueryOptions,
) {
  const effective = normalizeFilters(filters);
  return useQuery({
    queryKey: usageKeys.summary(
      range.preset,
      range.customStartDate,
      range.customEndDate,
      effective,
      range.liveEndTime,
    ),
    queryFn: () => {
      const { startDate, endDate } = resolveUsageRange(range);
      return usageApi.getUsageSummary(
        startDate,
        endDate,
        effective.appType,
        effective.model,
      );
    },
    enabled: options?.enabled ?? true,
    placeholderData: keepPreviousData,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function useUsageSummaryByApp(
  range: UsageRangeSelection,
  model?: string,
  options?: UsageQueryOptions,
) {
  return useQuery({
    queryKey: usageKeys.summaryByApp(
      range.preset,
      range.customStartDate,
      range.customEndDate,
      model,
      range.liveEndTime,
    ),
    queryFn: () => {
      const { startDate, endDate } = resolveUsageRange(range);
      return usageApi.getUsageSummaryByApp(startDate, endDate, model);
    },
    enabled: options?.enabled ?? true,
    placeholderData: keepPreviousData,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function useUsageTrends(
  range: UsageRangeSelection,
  filters?: UsageScopeFilters,
  options?: UsageQueryOptions,
) {
  const effective = normalizeFilters(filters);
  const bucketSeconds = options?.bucketSeconds;
  return useQuery({
    queryKey: usageKeys.trends(
      range.preset,
      range.customStartDate,
      range.customEndDate,
      effective,
      range.liveEndTime,
      bucketSeconds,
    ),
    queryFn: () => {
      const { startDate, endDate } = resolveUsageRange(range);
      return usageApi.getUsageTrends(
        startDate,
        endDate,
        effective.appType,
        effective.model,
        bucketSeconds,
      );
    },
    enabled: options?.enabled ?? true,
    placeholderData: keepPreviousData,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function useUsageFirstDate(
  filters?: UsageScopeFilters,
  options?: UsageQueryOptions,
) {
  const effective = normalizeFilters(filters);
  return useQuery({
    queryKey: usageKeys.firstDate(effective),
    queryFn: () =>
      usageApi.getUsageFirstDate(effective.appType, effective.model),
    enabled: options?.enabled ?? true,
    placeholderData: keepPreviousData,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function useModelStats(
  range: UsageRangeSelection,
  filters?: UsageScopeFilters,
  options?: UsageQueryOptions,
) {
  const effective = normalizeFilters(filters);
  return useQuery({
    queryKey: usageKeys.modelStats(
      range.preset,
      range.customStartDate,
      range.customEndDate,
      effective,
      range.liveEndTime,
    ),
    queryFn: () => {
      const { startDate, endDate } = resolveUsageRange(range);
      return usageApi.getModelStats(
        startDate,
        endDate,
        effective.appType,
        effective.model,
      );
    },
    enabled: options?.enabled ?? true,
    placeholderData: keepPreviousData,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function useSessionUsageLastSync(options?: UsageQueryOptions) {
  return useQuery({
    queryKey: usageKeys.lastSync(),
    queryFn: () => usageApi.getSessionUsageLastSync(),
    enabled: options?.enabled ?? true,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function useDetectCcSwitchDb(options?: UsageQueryOptions) {
  return useQuery({
    queryKey: usageKeys.ccSwitchDb(),
    queryFn: () => usageApi.detectCcSwitchDb(),
    enabled: options?.enabled ?? true,
    staleTime: 60_000,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

export function usePricingStatus(options?: UsageQueryOptions) {
  return useQuery({
    queryKey: usageKeys.pricingStatus(),
    queryFn: () => usageApi.getPricingStatus(),
    enabled: options?.enabled ?? true,
    staleTime: 60_000,
    refetchInterval: options?.refetchInterval ?? false,
  });
}

/**
 * Subscribe to backend `"usage-updated"` events and invalidate all `["usage"]` queries.
 * Safely no-ops outside Tauri WebView (e.g., unit tests or browser preview).
 */
export function useUsageEventBridge() {
  const queryClient = useQueryClient();

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;

    const subscribe = async () => {
      try {
        const stop = await listen("usage-updated", () => {
          void queryClient.invalidateQueries({ queryKey: usageKeys.all });
        });
        if (!active) {
          stop();
        } else {
          unlisten = stop;
        }
      } catch {
        // Non-Tauri environment (browser/vitest)
      }
    };

    void subscribe();

    return () => {
      active = false;
      unlisten?.();
    };
  }, [queryClient]);
}
