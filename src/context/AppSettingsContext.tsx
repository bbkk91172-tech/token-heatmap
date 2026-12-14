import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { usageApi } from "@/lib/api/usage";
import {
  DEFAULT_CNY_RATE,
  formatMoney,
  formatMoneyTick,
  formatMoneyTitle,
  isValidExchangeRate,
  type MoneyDisplay,
} from "@/components/usage/format";
import {
  THEME_STYLES,
  type AppSettings,
  type AppTheme,
  type DisplayCurrency,
  type ThemeStyle,
} from "@/types/usage";

export type ToastTone = "success" | "warning" | "error" | "info";

export interface ToastItem {
  id: number;
  message: string;
  tone: ToastTone;
}

export const MIN_AUTO_SYNC_MINUTES = 5;
export const MAX_AUTO_SYNC_MINUTES = 120;
export const DEFAULT_AUTO_SYNC_MINUTES = 30;
export const MIN_AUTO_SYNC_INTERVAL_SEC = MIN_AUTO_SYNC_MINUTES * 60;
export const MAX_AUTO_SYNC_INTERVAL_SEC = MAX_AUTO_SYNC_MINUTES * 60;
export const DEFAULT_AUTO_SYNC_INTERVAL_SEC = DEFAULT_AUTO_SYNC_MINUTES * 60;
export const DEFAULT_DAILY_BUDGET_AMOUNT = 50;

export function clampAutoSyncIntervalSec(seconds: number): number {
  if (!Number.isFinite(seconds)) return DEFAULT_AUTO_SYNC_INTERVAL_SEC;
  return Math.min(
    Math.max(Math.round(seconds), MIN_AUTO_SYNC_INTERVAL_SEC),
    MAX_AUTO_SYNC_INTERVAL_SEC,
  );
}

export function sanitizeDailyBudgetAmount(amount: number): number {
  if (!Number.isFinite(amount) || amount <= 0 || amount > 1_000_000) {
    return DEFAULT_DAILY_BUDGET_AMOUNT;
  }
  return Math.round(amount * 100) / 100;
}

const DEFAULT_SETTINGS: AppSettings = {
  theme: "dark",
  themeStyle: "apple",
  currency: "CNY",
  cnyRate: DEFAULT_CNY_RATE,
  autoSyncIntervalSec: DEFAULT_AUTO_SYNC_INTERVAL_SEC,
  closeToTray: true,
  dailyBudgetEnabled: false,
  dailyBudgetAmount: DEFAULT_DAILY_BUDGET_AMOUNT,
  dailyBudgetCurrency: "CNY",
};

interface AppSettingsContextValue {
  settings: AppSettings;
  settingsLoaded: boolean;
  exchangeRateSource: string | null;
  display: MoneyDisplay;
  rate: number;
  money: (usd: unknown, digits?: number) => string;
  moneyTitle: (usd: unknown, digits?: number) => string | undefined;
  moneyTick: (value: unknown) => string;
  setTheme: (theme: AppTheme) => void;
  setThemeStyle: (style: ThemeStyle) => void;
  toggleTheme: () => void;
  setCurrency: (currency: DisplayCurrency) => void;
  toggleCurrency: () => void;
  setAutoSyncIntervalSec: (seconds: number) => void;
  setCloseToTray: (enabled: boolean) => void;
  setDailyBudget: (patch: {
    enabled?: boolean;
    amount?: number;
    currency?: DisplayCurrency;
  }) => void;
  toasts: ToastItem[];
  pushToast: (message: string, tone?: ToastTone) => void;
  dismissToast: (id: number) => void;
}

const AppSettingsContext = createContext<AppSettingsContextValue | null>(null);

function applyDocumentTheme(
  { theme, themeStyle }: AppSettings,
  suppressTransition: boolean,
) {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  if (suppressTransition) {
    root.classList.add("theme-switching");
  }
  root.classList.toggle("dark", theme === "dark");
  root.dataset.themeStyle = themeStyle;
  if (suppressTransition) {
    window.requestAnimationFrame(() => {
      window.requestAnimationFrame(() => {
        root.classList.remove("theme-switching");
      });
    });
  }
}

export function AppSettingsProvider({
  children,
}: {
  children: React.ReactNode;
}) {
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  const [exchangeRateSource, setExchangeRateSource] = useState<string | null>(
    null,
  );
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastIdRef = useRef(1);
  const settingsRef = useRef(settings);
  const saveQueue = useRef(Promise.resolve());

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  const pushToast = useCallback(
    (message: string, tone: ToastTone = "info") => {
      const id = toastIdRef.current++;
      setToasts((prev) => [...prev.slice(-3), { id, message, tone }]);
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((item) => item.id !== id));
      }, 3600);
    },
    [],
  );

  const updateSettings = useCallback((patch: Partial<AppSettings>) => {
    // A second preference change or exchange-rate callback can arrive before
    // React commits the first. Merge into the latest snapshot and serialize IPC.
    const current = settingsRef.current;
    const next = { ...current, ...patch };
    settingsRef.current = next;
    setSettings(next);
    if (current.theme !== next.theme || current.themeStyle !== next.themeStyle) {
      applyDocumentTheme(next, true);
    }
    saveQueue.current = saveQueue.current
      .then(() => usageApi.saveAppSettings(next))
      .catch(() => {
        // A transient failure must not prevent subsequent saves.
      });
  }, []);

  // Load persisted settings on mount & apply theme
  useEffect(() => {
    let cancelled = false;
    applyDocumentTheme(DEFAULT_SETTINGS, false);

    usageApi
      .getAppSettings()
      .then((loaded) => {
        if (cancelled || !loaded) return;
        const normalized: AppSettings = {
          theme: loaded.theme === "light" ? "light" : "dark",
          themeStyle:
            THEME_STYLES.find((style) => style === loaded.themeStyle) ??
            DEFAULT_SETTINGS.themeStyle,
          currency: loaded.currency === "USD" ? "USD" : "CNY",
          cnyRate: isValidExchangeRate(loaded.cnyRate)
            ? loaded.cnyRate
            : DEFAULT_CNY_RATE,
          autoSyncIntervalSec:
            typeof loaded.autoSyncIntervalSec === "number" &&
            loaded.autoSyncIntervalSec > 0
              ? clampAutoSyncIntervalSec(loaded.autoSyncIntervalSec)
              : DEFAULT_SETTINGS.autoSyncIntervalSec,
          closeToTray:
            typeof loaded.closeToTray === "boolean"
              ? loaded.closeToTray
              : true,
          dailyBudgetEnabled: Boolean(loaded.dailyBudgetEnabled),
          dailyBudgetAmount:
            typeof loaded.dailyBudgetAmount === "number"
              ? sanitizeDailyBudgetAmount(loaded.dailyBudgetAmount)
              : DEFAULT_DAILY_BUDGET_AMOUNT,
          dailyBudgetCurrency:
            loaded.dailyBudgetCurrency === "USD" ? "USD" : "CNY",
        };
        settingsRef.current = normalized;
        setSettings(normalized);
        applyDocumentTheme(normalized, false);
      })
      .catch(() => {
        // Use defaults when running outside Tauri or before backend initializes
      })
      .finally(() => {
        if (!cancelled) setSettingsLoaded(true);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  // Auto-fetch live USD -> CNY exchange rate once settings are ready
  useEffect(() => {
    if (!settingsLoaded) return;
    let cancelled = false;

    usageApi
      .fetchExchangeRates()
      .then((result) => {
        if (cancelled || !result || !isValidExchangeRate(result.usdToCny)) {
          return;
        }
        setExchangeRateSource(result.source || null);
        const current = settingsRef.current;
        if (Math.abs(result.usdToCny - current.cnyRate) > 0.0001) {
          updateSettings({ cnyRate: result.usdToCny });
        }
      })
      .catch(() => {
        // Offline or network blocked: keep saved / fallback 7.25 rate quietly
      });

    return () => {
      cancelled = true;
    };
  }, [settingsLoaded, updateSettings]);

  const setTheme = useCallback(
    (theme: AppTheme) => updateSettings({ theme }),
    [updateSettings],
  );

  const setThemeStyle = useCallback(
    (themeStyle: ThemeStyle) => updateSettings({ themeStyle }),
    [updateSettings],
  );

  const toggleTheme = useCallback(() => {
    setTheme(settingsRef.current.theme === "dark" ? "light" : "dark");
  }, [setTheme]);

  const setCurrency = useCallback(
    (currency: DisplayCurrency) => updateSettings({ currency }),
    [updateSettings],
  );

  const toggleCurrency = useCallback(() => {
    setCurrency(settingsRef.current.currency === "CNY" ? "USD" : "CNY");
  }, [setCurrency]);

  const setAutoSyncIntervalSec = useCallback(
    (seconds: number) =>
      updateSettings({ autoSyncIntervalSec: clampAutoSyncIntervalSec(seconds) }),
    [updateSettings],
  );

  const setCloseToTray = useCallback(
    (closeToTray: boolean) => updateSettings({ closeToTray }),
    [updateSettings],
  );

  const setDailyBudget = useCallback(
    (patch: {
      enabled?: boolean;
      amount?: number;
      currency?: DisplayCurrency;
    }) => {
      const next: Partial<AppSettings> = {};
      if (patch.enabled !== undefined) next.dailyBudgetEnabled = patch.enabled;
      if (patch.amount !== undefined) {
        next.dailyBudgetAmount = sanitizeDailyBudgetAmount(patch.amount);
      }
      if (patch.currency !== undefined) {
        next.dailyBudgetCurrency = patch.currency;
      }
      updateSettings(next);
    },
    [updateSettings],
  );

  const display = useMemo<MoneyDisplay>(
    () =>
      settings.currency === "USD"
        ? { currency: "USD", rate: 1 }
        : {
            currency: "CNY",
            rate: isValidExchangeRate(settings.cnyRate)
              ? settings.cnyRate
              : DEFAULT_CNY_RATE,
          },
    [settings.currency, settings.cnyRate],
  );

  const money = useCallback(
    (usd: unknown, digits: number = 2) => formatMoney(usd, digits, display),
    [display],
  );

  const moneyTitle = useCallback(
    (usd: unknown, digits: number = 6) =>
      formatMoneyTitle(usd, digits, display),
    [display],
  );

  const moneyTick = useCallback(
    (value: unknown) => formatMoneyTick(value, display),
    [display],
  );

  const value = useMemo<AppSettingsContextValue>(
    () => ({
      settings,
      settingsLoaded,
      exchangeRateSource,
      display,
      rate: display.rate,
      money,
      moneyTitle,
      moneyTick,
      setTheme,
      setThemeStyle,
      toggleTheme,
      setCurrency,
      toggleCurrency,
      setAutoSyncIntervalSec,
      setCloseToTray,
      setDailyBudget,
      toasts,
      pushToast,
      dismissToast,
    }),
    [
      settings,
      settingsLoaded,
      exchangeRateSource,
      display,
      money,
      moneyTitle,
      moneyTick,
      setTheme,
      setThemeStyle,
      toggleTheme,
      setCurrency,
      toggleCurrency,
      setAutoSyncIntervalSec,
      setCloseToTray,
      setDailyBudget,
      toasts,
      pushToast,
      dismissToast,
    ],
  );

  return (
    <AppSettingsContext.Provider value={value}>
      {children}
    </AppSettingsContext.Provider>
  );
}

const FALLBACK_DISPLAY: MoneyDisplay = {
  currency: "CNY",
  rate: DEFAULT_CNY_RATE,
};

const FALLBACK_CONTEXT: AppSettingsContextValue = {
  settings: DEFAULT_SETTINGS,
  settingsLoaded: true,
  exchangeRateSource: null,
  display: FALLBACK_DISPLAY,
  rate: DEFAULT_CNY_RATE,
  money: (usd, digits = 2) => formatMoney(usd, digits, FALLBACK_DISPLAY),
  moneyTitle: (usd, digits = 6) =>
    formatMoneyTitle(usd, digits, FALLBACK_DISPLAY),
  moneyTick: (value) => formatMoneyTick(value, FALLBACK_DISPLAY),
  setTheme: () => {},
  setThemeStyle: () => {},
  toggleTheme: () => {},
  setCurrency: () => {},
  toggleCurrency: () => {},
  setAutoSyncIntervalSec: () => {},
  setCloseToTray: () => {},
  setDailyBudget: () => {},
  toasts: [],
  pushToast: () => {},
  dismissToast: () => {},
};

export function useAppSettings(): AppSettingsContextValue {
  return useContext(AppSettingsContext) ?? FALLBACK_CONTEXT;
}
