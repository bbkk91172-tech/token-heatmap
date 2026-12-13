import { useEffect, useState } from "react";
import * as PopoverPrimitive from "@radix-ui/react-popover";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  BadgeDollarSign,
  Clock,
  Copy,
  Database,
  Loader2,
  Minus,
  Moon,
  RefreshCw,
  Square,
  Sun,
  X,
} from "lucide-react";
import appIconUrl from "@/assets/app-icon.png";
import {
  DEFAULT_AUTO_SYNC_MINUTES,
  MAX_AUTO_SYNC_MINUTES,
  MIN_AUTO_SYNC_MINUTES,
  useAppSettings,
} from "@/context/AppSettingsContext";
import { HelpTip } from "@/components/ui/HelpTip";
import { HoverTip } from "@/components/ui/HoverTip";
import { ThemePicker } from "./ThemePicker";
import { cn } from "@/lib/utils";
import type { LiteLlmPricingStatus } from "@/types/usage";
import { fmtInt, formatRelativeSyncTime } from "./format";

export interface UsageHeaderProps {
  syncing: boolean;
  lastSyncAt: number | null;
  nowMs: number;
  onSync: () => void;
  pricingStatus: LiteLlmPricingStatus | undefined;
  syncingPricing: boolean;
  onSyncPricing: () => void;
  onOpenImport: () => void;
  showImportDot: boolean;
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const SYNC_INTERVAL_PRESET_MINUTES = [5, 15, 30, 60, 120] as const;

function formatSyncIntervalZh(minutes: number): string {
  if (minutes < 60) return `${minutes} 分钟`;
  const hours = Math.floor(minutes / 60);
  const rem = minutes % 60;
  return rem === 0 ? `${hours} 小时` : `${hours} 小时 ${rem} 分`;
}

function formatPricingSourceZh(source: string | undefined): string {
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
  pricingStatus,
  syncingPricing,
  onSyncPricing,
  onOpenImport,
  showImportDot,
}: UsageHeaderProps) {
  const {
    settings,
    rate,
    exchangeRateSource,
    toggleCurrency,
    toggleTheme,
    setAutoSyncIntervalSec,
    pushToast,
  } = useAppSettings();
  const [maximized, setMaximized] = useState(false);
  const [intervalOpen, setIntervalOpen] = useState(false);
  const [pricingOpen, setPricingOpen] = useState(false);
  const currentIntervalMinutes = Math.min(
    MAX_AUTO_SYNC_MINUTES,
    Math.max(
      MIN_AUTO_SYNC_MINUTES,
      Math.round(settings.autoSyncIntervalSec / 60),
    ),
  );
  const [draftMinutes, setDraftMinutes] = useState(currentIntervalMinutes);

  useEffect(() => {
    if (intervalOpen) {
      setDraftMinutes(currentIntervalMinutes);
    }
  }, [intervalOpen, currentIntervalMinutes]);

  const applySyncMinutes = (minutes: number, closeAfter: boolean) => {
    const clamped = Math.min(
      MAX_AUTO_SYNC_MINUTES,
      Math.max(MIN_AUTO_SYNC_MINUTES, Math.round(minutes)),
    );
    setDraftMinutes(clamped);
    setAutoSyncIntervalSec(clamped * 60);
    pushToast(`已将自动更新周期调整为每 ${formatSyncIntervalZh(clamped)}`, "info");
    if (closeAfter) {
      setIntervalOpen(false);
    }
  };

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
      className="flex h-[46px] shrink-0 select-none items-center border-b border-border bg-titlebar pl-4 pr-0"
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

      {/* Action Controls */}
      <div className="title-actions flex shrink-0 items-center gap-1.5 pr-2">
        {/* Sync button */}
        <HoverTip content="立即扫描各 AI 工具的本地会话日志并刷新统计">
          <button
            type="button"
            disabled={syncing}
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
            <span>{syncLabel}</span>
          </button>
        </HoverTip>

        {/* Auto-sync interval popover (5 min – 2 h, default 30 min) */}
        <PopoverPrimitive.Root
          open={intervalOpen}
          onOpenChange={setIntervalOpen}
        >
          <HoverTip
            content={`后台自动更新周期：每 ${formatSyncIntervalZh(currentIntervalMinutes)}（点击调整，支持 5 分钟～2 小时）`}
          >
            <PopoverPrimitive.Trigger asChild>
              <button
                type="button"
                aria-label={`调整自动更新周期，当前每 ${formatSyncIntervalZh(currentIntervalMinutes)}`}
                className="inline-flex h-7 items-center gap-1 rounded-md border border-strong bg-surface px-2 text-xs font-medium tabular-nums text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
              >
                <Clock aria-hidden="true" className="h-3.5 w-3.5 text-fg-3" />
                <span>每 {formatSyncIntervalZh(currentIntervalMinutes)}</span>
              </button>
            </PopoverPrimitive.Trigger>
          </HoverTip>

          <PopoverPrimitive.Portal>
            <PopoverPrimitive.Content
              align="end"
              sideOffset={6}
              collisionPadding={12}
              className="animate-surface-in z-[110] w-[280px] rounded-xl border border-strong bg-surface p-3 text-xs text-fg-1 shadow-surface-lg outline-none"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-fg-1">自动更新周期</span>
                <span className="rounded bg-subtle px-1.5 py-0.5 text-[11px] font-medium tabular-nums text-action-text">
                  每 {formatSyncIntervalZh(draftMinutes)}
                </span>
              </div>

              <div className="mt-2.5 flex flex-wrap gap-1.5">
                {SYNC_INTERVAL_PRESET_MINUTES.map((mins) => {
                  const active = draftMinutes === mins;
                  return (
                    <button
                      key={mins}
                      type="button"
                      aria-pressed={active}
                      onClick={() => applySyncMinutes(mins, true)}
                      className={cn(
                        "h-6 rounded-md border px-2 text-[11px] font-medium tabular-nums transition-colors",
                        active
                          ? "border-action bg-action-soft text-action-text"
                          : "border-border bg-surface text-fg-2 hover:bg-subtle hover:text-fg-1",
                      )}
                    >
                      {formatSyncIntervalZh(mins)}
                      {mins === DEFAULT_AUTO_SYNC_MINUTES ? " (默认)" : ""}
                    </button>
                  );
                })}
              </div>

              <div className="mt-3 space-y-1.5 border-t border-border pt-2.5">
                <div className="flex items-center justify-between gap-2">
                  <label
                    htmlFor="sync-interval-range"
                    className="text-[11px] text-fg-2"
                  >
                    自定义时长（5 分钟 ～ 2 小时）
                  </label>
                  <div className="flex items-center gap-1">
                    <input
                      type="number"
                      aria-label="自定义更新分钟数"
                      min={MIN_AUTO_SYNC_MINUTES}
                      max={MAX_AUTO_SYNC_MINUTES}
                      value={draftMinutes}
                      onChange={(e) => {
                        const raw = Number(e.target.value);
                        if (Number.isFinite(raw)) {
                          setDraftMinutes(
                            Math.min(
                              MAX_AUTO_SYNC_MINUTES,
                              Math.max(1, Math.round(raw)),
                            ),
                          );
                        }
                      }}
                      className="h-6 w-14 rounded border border-strong bg-subtle px-1.5 text-right text-xs tabular-nums text-fg-1 focus:border-action focus:outline-none"
                    />
                    <span className="text-[11px] text-fg-3">分钟</span>
                  </div>
                </div>

                <input
                  id="sync-interval-range"
                  type="range"
                  min={MIN_AUTO_SYNC_MINUTES}
                  max={MAX_AUTO_SYNC_MINUTES}
                  step={5}
                  value={Math.min(
                    MAX_AUTO_SYNC_MINUTES,
                    Math.max(MIN_AUTO_SYNC_MINUTES, draftMinutes),
                  )}
                  onChange={(e) => setDraftMinutes(Number(e.target.value))}
                  className="h-1.5 w-full cursor-pointer accent-[var(--action-bg)]"
                />
                <div className="flex justify-between text-[10px] tabular-nums text-fg-3">
                  <span>5 分钟</span>
                  <span>30 分钟</span>
                  <span>1 小时</span>
                  <span>2 小时</span>
                </div>

                <div className="flex justify-end gap-1.5 pt-1">
                  <button
                    type="button"
                    onClick={() => setIntervalOpen(false)}
                    className="h-6 rounded-md border border-border bg-surface px-2.5 text-[11px] font-medium text-fg-2 hover:bg-subtle hover:text-fg-1"
                  >
                    取消
                  </button>
                  <button
                    type="button"
                    onClick={() => applySyncMinutes(draftMinutes, true)}
                    className="h-6 rounded-md bg-action px-2.5 text-[11px] font-semibold text-action-fg hover:opacity-90"
                  >
                    保存
                  </button>
                </div>
              </div>
            </PopoverPrimitive.Content>
          </PopoverPrimitive.Portal>
        </PopoverPrimitive.Root>

        {/* LiteLLM official API pricing status & refresh popover */}
        <PopoverPrimitive.Root
          open={pricingOpen}
          onOpenChange={setPricingOpen}
        >
          <HoverTip
            content={
              pricingStatus?.updatedAt != null
                ? `官方 API 单价库：${formatPricingSourceZh(pricingStatus.source)}（已收录 ${fmtInt(pricingStatus.totalPricingCount)} 个模型，${formatRelativeSyncTime(pricingStatus.updatedAt * 1000, nowMs)}）`
                : "官方 API 单价库（LiteLLM），点击查看或立即同步最新官方价格"
            }
          >
            <PopoverPrimitive.Trigger asChild>
              <button
                type="button"
                aria-label="查看或更新 LiteLLM 官方 API 价格库"
                className="inline-flex h-7 items-center gap-1 rounded-md border border-strong bg-surface px-2 text-xs font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
              >
                <BadgeDollarSign
                  aria-hidden="true"
                  className={cn(
                    "h-3.5 w-3.5 text-fg-3",
                    syncingPricing && "animate-pulse text-action-text",
                  )}
                />
                <span>官方单价</span>
              </button>
            </PopoverPrimitive.Trigger>
          </HoverTip>

          <PopoverPrimitive.Portal>
            <PopoverPrimitive.Content
              align="end"
              sideOffset={6}
              collisionPadding={12}
              className="animate-surface-in z-[110] w-[300px] rounded-xl border border-strong bg-surface p-3 text-xs text-fg-1 shadow-surface-lg outline-none"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-fg-1">
                  LiteLLM 官方价格库
                </span>
                <span className="rounded bg-subtle px-1.5 py-0.5 text-[11px] font-medium text-action-text">
                  {formatPricingSourceZh(pricingStatus?.source)}
                </span>
              </div>

              <p className="m-0 mt-1.5 leading-relaxed text-[11px] text-fg-3">
                统一按照 LiteLLM 价格数据库中的各厂商官方 API 标准单价（输入 /
                输出 / 缓存读写）进行额度估算，每 24 小时自动检查更新。
              </p>

              <dl className="m-0 mt-2.5 grid grid-cols-2 gap-1.5 rounded-lg border border-border bg-subtle/60 p-2 text-[11px]">
                <div>
                  <dt className="text-fg-3">已收录官方模型</dt>
                  <dd className="m-0 mt-0.5 font-semibold tabular-nums text-fg-1">
                    {pricingStatus
                      ? `${fmtInt(pricingStatus.totalPricingCount)} 个`
                      : "—"}
                  </dd>
                </div>
                <div>
                  <dt className="text-fg-3">上次在线同步</dt>
                  <dd className="m-0 mt-0.5 font-medium tabular-nums text-fg-1">
                    {pricingStatus?.updatedAt != null
                      ? formatRelativeSyncTime(
                          pricingStatus.updatedAt * 1000,
                          nowMs,
                        )
                      : "尚未在线同步"}
                  </dd>
                </div>
              </dl>

              {pricingStatus?.lastError && (
                <p className="m-0 mt-2 rounded-md border border-red-500/30 bg-danger-soft px-2 py-1.5 text-[11px] text-danger-text">
                  上次同步异常：{pricingStatus.lastError}
                </p>
              )}

              <div className="mt-3 flex justify-end">
                <button
                  type="button"
                  disabled={syncingPricing}
                  onClick={onSyncPricing}
                  className="inline-flex h-7 items-center gap-1.5 rounded-md bg-action px-3 text-[11px] font-semibold text-action-fg transition-opacity hover:opacity-90 disabled:cursor-wait disabled:opacity-60"
                >
                  {syncingPricing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <RefreshCw className="h-3.5 w-3.5" />
                  )}
                  <span>
                    {syncingPricing
                      ? "同步中..."
                      : "同步 LiteLLM 价格并重算额度"}
                  </span>
                </button>
              </div>
            </PopoverPrimitive.Content>
          </PopoverPrimitive.Portal>
        </PopoverPrimitive.Root>

        {/* Import cc-switch history */}
        <HoverTip content="从 cc-switch 数据库只读导入历史用量记录">
          <button
            type="button"
            onClick={onOpenImport}
            className="relative inline-flex h-7 items-center gap-1.5 rounded-md border border-strong bg-surface px-2.5 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle"
          >
            <Database aria-hidden="true" className="h-3.5 w-3.5 text-fg-2" />
            <span>导入历史</span>
            {showImportDot && (
              <span
                aria-label="检测到可导入的 cc-switch 数据库"
                className="absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-action ring-2 ring-[var(--bg-titlebar)]"
              />
            )}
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
        {/* Keep the existing one-click light/dark shortcut. */}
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
