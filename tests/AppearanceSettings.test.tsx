import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { ThemePicker } from "@/components/usage/ThemePicker";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppSettingsProvider, useAppSettings } from "@/context/AppSettingsContext";
import { usageApi } from "@/lib/api/usage";
import {
  THEME_STYLES,
  type AppSettings,
  type ExchangeRateResult,
} from "@/types/usage";

vi.mock("@/lib/api/usage", () => ({
  usageApi: {
    getAppSettings: vi.fn(),
    saveAppSettings: vi.fn(),
    fetchExchangeRates: vi.fn(),
  },
}));

const saved: AppSettings = {
  theme: "light",
  themeStyle: "apple",
  currency: "USD",
  cnyRate: 7.25,
  autoSyncIntervalSec: 3600,
  closeToTray: true,
  dailyBudgetEnabled: false,
  dailyBudgetAmount: 50,
  dailyBudgetCurrency: "CNY",
};

async function load(settings: AppSettings) {
  vi.mocked(usageApi.getAppSettings).mockResolvedValue(settings);
  const { result } = renderHook(useAppSettings, { wrapper: AppSettingsProvider });
  await waitFor(() => expect(result.current.settingsLoaded).toBe(true));
  return result;
}

describe("appearance settings", () => {
  const root = document.documentElement;

  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(usageApi.saveAppSettings).mockResolvedValue(undefined);
    vi.mocked(usageApi.fetchExchangeRates).mockRejectedValue(new Error("offline"));
  });

  afterEach(() => {
    root.classList.remove("dark", "theme-switching");
    delete root.dataset.themeStyle;
  });

  it("previews all five palettes and keeps the picker open for mode changes", async () => {
    vi.mocked(usageApi.getAppSettings).mockResolvedValue({ ...saved, themeStyle: "github" });
    render(<AppSettingsProvider><ThemePicker /></AppSettingsProvider>);
    fireEvent.click(await screen.findByRole("button", { name: /当前为 GitHub/ }));
    expect(screen.getAllByRole("radio")).toHaveLength(5);
    expect(screen.getByRole("radio", { name: "GitHub" })).toBeChecked();
    fireEvent.click(screen.getByRole("radio", { name: "Claude" }));
    expect(root.dataset.themeStyle).toBe("claude");
    expect(root).not.toHaveClass("dark");
    fireEvent.click(screen.getByRole("button", { name: "深色" }));
    expect(root).toHaveClass("dark");
    expect(screen.getByRole("radio", { name: "Claude" })).toBeChecked();
    await waitFor(() => expect(usageApi.saveAppSettings).toHaveBeenLastCalledWith({
      ...saved, theme: "dark", themeStyle: "claude",
    }));
  });

  it.each(THEME_STYLES)("restores %s and toggles both modes independently", async (themeStyle) => {
    const result = await load({ ...saved, themeStyle });
    expect(root.dataset.themeStyle).toBe(themeStyle);
    expect(root).not.toHaveClass("dark");
    act(() => result.current.toggleTheme());
    expect(root).toHaveClass("dark");
    expect(root.dataset.themeStyle).toBe(themeStyle);
    act(() => result.current.setTheme("light"));
    expect(root).not.toHaveClass("dark");
    await waitFor(() => expect(usageApi.saveAppSettings).toHaveBeenLastCalledWith({
      ...saved,
      themeStyle,
    }));
  });

  it.each([undefined, "unknown"])("falls back to Apple for %s with all other settings intact", async (themeStyle) => {
    const result = await load({ ...saved, themeStyle } as AppSettings);
    expect(result.current.settings).toEqual(saved);
    expect(root.dataset.themeStyle).toBe("apple");
    expect(usageApi.saveAppSettings).not.toHaveBeenCalled();
  });

  it("hydrates legacy settings without tray/budget fields using safe defaults", async () => {
    const legacy = {
      theme: "light",
      themeStyle: "github",
      currency: "USD",
      cnyRate: 7.1,
      autoSyncIntervalSec: 1800,
    } as AppSettings;
    const result = await load(legacy);
    expect(result.current.settings).toEqual({
      ...legacy,
      closeToTray: true,
      dailyBudgetEnabled: false,
      dailyBudgetAmount: 50,
      dailyBudgetCurrency: "CNY",
    });
  });

  it("serializes rapid changes with the latest exchange rate", async () => {
    let refresh!: (rate: ExchangeRateResult) => void;
    let finishFirstSave!: () => void;
    vi.mocked(usageApi.fetchExchangeRates).mockReturnValue(
      new Promise((resolve) => { refresh = resolve; }),
    );
    vi.mocked(usageApi.saveAppSettings).mockReturnValueOnce(
      new Promise((resolve) => { finishFirstSave = resolve; }),
    );
    const result = await load(saved);
    await act(async () => {
      result.current.setThemeStyle("claude");
      result.current.toggleTheme();
      result.current.setThemeStyle("linear");
      refresh({ usdToCny: 7.12, source: "test", updatedAt: Date.now() });
    });
    expect(root).toHaveClass("dark");
    expect(root.dataset.themeStyle).toBe("linear");
    expect(usageApi.saveAppSettings).toHaveBeenCalledTimes(1);
    finishFirstSave();
    await waitFor(() => expect(usageApi.saveAppSettings).toHaveBeenLastCalledWith({
      ...saved,
      theme: "dark",
      themeStyle: "linear",
      cnyRate: 7.12,
    }));
  });
});
