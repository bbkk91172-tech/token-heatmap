import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  CcSwitchDbInfo,
  CcSwitchImportResult,
  DailyStats,
  ExchangeRateResult,
  LiteLlmPricingStatus,
  ModelStats,
  SessionSyncResult,
  UsageSummary,
  UsageSummaryByApp,
} from "@/types/usage";

export const usageApi = {
  getUsageSummary: async (
    startDate?: number,
    endDate?: number,
    appType?: string,
    model?: string,
  ): Promise<UsageSummary> => {
    return invoke<UsageSummary>("get_usage_summary", {
      startDate,
      endDate,
      appType,
      model,
    });
  },

  getUsageSummaryByApp: async (
    startDate?: number,
    endDate?: number,
    model?: string,
  ): Promise<UsageSummaryByApp[]> => {
    return invoke<UsageSummaryByApp[]>("get_usage_summary_by_app", {
      startDate,
      endDate,
      model,
    });
  },

  getUsageTrends: async (
    startDate?: number,
    endDate?: number,
    appType?: string,
    model?: string,
    bucketSeconds?: number,
  ): Promise<DailyStats[]> => {
    return invoke<DailyStats[]>("get_usage_trends", {
      startDate,
      endDate,
      appType,
      model,
      bucketSeconds,
    });
  },

  /** Earliest usage record date in local "YYYY-MM-DD" format, or null if empty */
  getUsageFirstDate: async (
    appType?: string,
    model?: string,
  ): Promise<string | null> => {
    return invoke<string | null>("get_usage_first_date", {
      appType,
      model,
    });
  },

  getModelStats: async (
    startDate?: number,
    endDate?: number,
    appType?: string,
    model?: string,
  ): Promise<ModelStats[]> => {
    return invoke<ModelStats[]>("get_model_stats", {
      startDate,
      endDate,
      appType,
      model,
    });
  },

  syncSessionUsage: async (): Promise<SessionSyncResult> => {
    return invoke<SessionSyncResult>("sync_session_usage", {});
  },

  /** Last session scan timestamp in epoch ms, or null if never synced */
  getSessionUsageLastSync: async (): Promise<number | null> => {
    return invoke<number | null>("get_session_usage_last_sync", {});
  },

  detectCcSwitchDb: async (): Promise<CcSwitchDbInfo> => {
    return invoke<CcSwitchDbInfo>("detect_ccswitch_db", {});
  },

  importCcSwitchDb: async (dbPath?: string): Promise<CcSwitchImportResult> => {
    return invoke<CcSwitchImportResult>("import_ccswitch_db", {
      dbPath,
    });
  },

  getAppSettings: async (): Promise<AppSettings> => {
    return invoke<AppSettings>("get_app_settings", {});
  },

  saveAppSettings: async (settings: AppSettings): Promise<void> => {
    return invoke<void>("save_app_settings", { settings });
  },

  fetchExchangeRates: async (): Promise<ExchangeRateResult> => {
    return invoke<ExchangeRateResult>("fetch_exchange_rates", {});
  },

  getPricingStatus: async (): Promise<LiteLlmPricingStatus> => {
    return invoke<LiteLlmPricingStatus>("get_pricing_status", {});
  },

  syncLiteLlmPricing: async (): Promise<LiteLlmPricingStatus> => {
    return invoke<LiteLlmPricingStatus>("sync_litellm_pricing", {});
  },

  /** Notify the native startup Splash Screen that the main UI has hydrated its first frame */
  notifySplashMainReady: async (): Promise<void> => {
    await invoke<void>("splash_main_ready", {});
  },
};
