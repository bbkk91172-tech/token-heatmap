import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Moon, RefreshCw, Square, Sun, X } from "lucide-react";
import appIconUrl from "@/assets/app-icon.png";
import { useAppSettings } from "@/context/AppSettingsContext";
import { HelpTip } from "@/components/ui/HelpTip";
import { HoverTip } from "@/components/ui/HoverTip";
import { ThemePicker } from "./ThemePicker";
import { cn } from "@/lib/utils";
import { formatRelativeSyncTime } from "./format";

export type Page = "usage" | "subscriptions" | "settings";

export interface UsageHeaderProps {
  syncing: boolean;
  lastSyncAt: number | null;
  nowMs: number;
  onSync: () => void;
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function formatPricingSourceZh(source: string | undefined): string {
  if (!source || source === "builtin-fallback") return "离线内置保底";
  if (source === "litellm-github") return "LiteLLM (GitHub)";
  if (source === "litellm-jsdelivr") return "LiteLLM (jsDelivr)";
  return source;
}

export function UsageHeader({
  syncing,
  lastSyncAt,
  nowMs,
  onSync,
}: UsageHeaderProps) {
  const { settings, rate, exchangeRateSource, toggleCurrency, toggleTheme } =
    useAppSettings();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | undefined;

    try {
      const appWindow = getCurrentWindow();
      const refreshMax = () => {
        void appWindow
          .isMaximized()
          .then((state) => {
            if (active) setMaximized(state);
          })
          .catch(() => {});
      };
      refreshMax();
      void appWindow
        .onResized(() => {
          refreshMax();
        })
        .then((stop) => {
          if (!active) {
            stop();
          } else {
            unlisten = stop;
          }
        })
        .catch(() => {});
    } catch {
      // Safe fallback outside Tauri
    }

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const handleMinimize = () => {
    if (!isTauriRuntime()) return;
    try {
      void getCurrentWindow().minimize();
    } catch {
      // ignore
    }
  };

  const handleToggleMaximize = () => {
    if (!isTauriRuntime()) return;
    try {
      const win = getCurrentWindow();
      void win.toggleMaximize().then(() => {
        void win
          .isMaximized()
          .then(setMaximized)
          .catch(() => {});
      });
    } catch {
      // ignore
    }
  };

  const handleClose = () => {
    if (!isTauriRuntime()) return;
    try {
      void getCurrentWindow().close();
    } catch {
      // ignore
    }
  };

  const syncLabel = syncing
    ? "同步中..."
    : lastSyncAt != null
      ? formatRelativeSyncTime(lastSyncAt, nowMs)
      : "立即同步";

  const currencyTip =
    settings.currency === "CNY"
      ? `当前显示人民币（1 USD ≈ ${rate.toFixed(2)} CNY${exchangeRateSource ? ` · ${exchangeRateSource}` : ""}），点击切换为美元`
      : `当前显示美元，点击切换为人民币（1 USD ≈ ${settings.cnyRate.toFixed(2)} CNY）`;

  return (
    <header
      data-tauri-drag-region
      className="flex h-[44px] shrink-0 select-none items-center border-b border-border bg-titlebar pl-3.5 pr-0"
    >
      {/* Brand + Title + Formula Info */}
      <div data-tauri-drag-region className="flex shrink-0 items-center gap-2">
        <img
          src={appIconUrl}
          alt=""
          aria-hidden="true"
          draggable={false}
          data-tauri-drag-region
          className="h-6 w-6 shrink-0 select-none"
        />
        <h1
          data-tauri-drag-region
          className="m-0 text-sm font-semibold tracking-tight text-fg-1"
        >
          Token Heatmap
        </h1>
        <HelpTip title="统计口径说明" side="bottom" align="start">
          <div className="space-y-1.5">
            <p className="m-0">
              <span className="font-medium text-fg-1">真实消耗 Tokens</span>
              <br />
              新增输入 + 输出 + 缓存写入 + 缓存命中
            </p>
            <p className="m-0">
              <span className="font-medium text-fg-1">缓存命中率</span>
              <br />
              缓存命中 ÷ (新增输入 + 缓存写入 + 缓存命中)
            </p>
            <p className="m-0">
              <span className="font-medium text-fg-1">官方 API 额度估算</span>
              <br />
              统一依据 LiteLLM 价格数据库中的各厂商官方 API 标准单价计算
            </p>
          </div>
        </HelpTip>
      </div>

      {/* Draggable empty titlebar region */}
      <div
        data-tauri-drag-region
        onDoubleClick={handleToggleMaximize}
        className="h-full min-w-[32px] flex-1"
      />

      {/* Streamlined Global Quick Actions */}
      <div className="title-actions flex shrink-0 items-center gap-1.5 pr-2">
        {/* Sync status & trigger */}
        <HoverTip content="立即扫描各 AI 工具的本地会话日志并刷新统计">
          <button
            type="button"
            disabled={syncing}
            aria-label={`立即同步，${syncLabel}`}
            onClick={onSync}
            className="inline-flex h-7 items-center gap-1.5 rounded-md border border-strong bg-surface px-2.5 text-xs font-medium tabular-nums text-fg-1 transition-colors hover:bg-subtle disabled:cursor-wait disabled:opacity-70"
          >
            <RefreshCw
              aria-hidden="true"
              className={cn(
                "h-3.5 w-3.5 text-fg-2",
                syncing && "animate-spin text-action-text",
              )}
            />
            <span className="title-label">{syncLabel}</span>
          </button>
        </HoverTip>

        {/* Currency Pill Toggle */}
        <HoverTip content={currencyTip}>
          <button
            type="button"
            onClick={toggleCurrency}
            aria-label={`切换币种，当前为 ${settings.currency}`}
            className="inline-flex h-7 items-center rounded-md border border-strong bg-surface px-2 text-xs font-medium tabular-nums text-fg-1 transition-colors hover:bg-subtle"
          >
            {settings.currency === "CNY" ? "¥ CNY" : "$ USD"}
          </button>
        </HoverTip>

        <ThemePicker />

        {/* One-click light/dark shortcut */}
        <HoverTip
          content={
            settings.theme === "dark" ? "切换到浅色主题" : "切换到深色主题"
          }
        >
          <button
            type="button"
            onClick={toggleTheme}
            aria-label={
              settings.theme === "dark" ? "切换到浅色主题" : "切换到深色主题"
            }
            className="inline-flex h-7 w-7 items-center justify-center rounded-md border border-strong bg-surface text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
          >
            {settings.theme === "dark" ? (
              <Sun className="h-3.5 w-3.5" />
            ) : (
              <Moon className="h-3.5 w-3.5" />
            )}
          </button>
        </HoverTip>
      </div>

      {/* Native Windows Frameless Window Controls */}
      <div
        role="group"
        aria-label="窗口控制"
        className="flex h-full shrink-0 items-stretch border-l border-border"
      >
        <button
          type="button"
          aria-label="最小化"
          onClick={handleMinimize}
          className="inline-flex w-11 items-center justify-center text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
        >
          <Minus className="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          aria-label={maximized ? "还原窗口" : "最大化"}
          onClick={handleToggleMaximize}
          className="inline-flex w-11 items-center justify-center text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
        >
          {maximized ? (
            <Copy className="h-3 w-3" />
          ) : (
            <Square className="h-3 w-3" />
          )}
        </button>
        <button
          type="button"
          aria-label="关闭窗口"
          onClick={handleClose}
          className="inline-flex w-11 items-center justify-center text-fg-2 transition-colors hover:bg-red-500 hover:text-white"
        >
          <X className="h-4 w-4" />
        </button>
      </div>
    </header>
  );
}
