import { useMemo, useState } from "react";
import * as PopoverPrimitive from "@radix-ui/react-popover";
import { Check, ChevronDown, Cpu, RotateCcw, Search, X } from "lucide-react";
import { HoverTip } from "@/components/ui/HoverTip";
import { useAppSettings } from "@/context/AppSettingsContext";
import { cn } from "@/lib/utils";
import type {
  AppTypeFilter,
  ModelStats,
  UsageRangeSelection,
  UsageSummaryByApp,
} from "@/types/usage";
import { AgentGlyph, getAgentMeta } from "./agentMeta";
import { fmtInt, formatTokensCompact } from "./format";
import { UsageDateRangePicker } from "./UsageDateRangePicker";

export interface AgentFilterBarProps {
  range: UsageRangeSelection;
  rangeLabel: string;
  onRangeChange: (next: UsageRangeSelection) => void;
  appType: AppTypeFilter;
  onAppTypeChange: (next: AppTypeFilter) => void;
  apps: UsageSummaryByApp[];
  model: string | undefined;
  onModelChange: (next: string | undefined) => void;
  models: ModelStats[];
  onClearFilters: () => void;
}

export function AgentFilterBar({
  range,
  rangeLabel,
  onRangeChange,
  appType,
  onAppTypeChange,
  apps,
  model,
  onModelChange,
  models,
  onClearFilters,
}: AgentFilterBarProps) {
  const { money } = useAppSettings();
  const [modelOpen, setModelOpen] = useState(false);
  const [modelSearch, setModelSearch] = useState("");

  // Detected agents sorted by realTotalTokens descending, keeping active selection visible
  const visibleApps = useMemo(() => {
    const byId = new Map<string, UsageSummaryByApp>();
    for (const item of apps) {
      if (item.summary.totalRequests > 0 || item.appType === appType) {
        byId.set(item.appType, item);
      }
    }
    if (appType !== "all" && !byId.has(appType)) {
      byId.set(appType, {
        appType,
        summary: {
          totalRequests: 0,
          totalCost: "0",
          totalInputTokens: 0,
          totalOutputTokens: 0,
          totalCacheCreationTokens: 0,
          totalCacheReadTokens: 0,
          successRate: 0,
          realTotalTokens: 0,
          cacheHitRate: 0,
        },
      });
    }
    return Array.from(byId.values()).sort(
      (a, b) =>
        b.summary.realTotalTokens - a.summary.realTotalTokens ||
        b.summary.totalRequests - a.summary.totalRequests,
    );
  }, [apps, appType]);

  const modelOptions = useMemo(() => {
    const map = new Map<string, number>();
    for (const item of models) {
      map.set(item.model, (map.get(item.model) ?? 0) + item.requestCount);
    }
    if (model && !map.has(model)) {
      map.set(model, 0);
    }
    const all = Array.from(map, ([name, count]) => ({ name, count })).sort(
      (a, b) => b.count - a.count || a.name.localeCompare(b.name),
    );
    const q = modelSearch.trim().toLowerCase();
    if (!q) return all;
    return all.filter((opt) => opt.name.toLowerCase().includes(q));
  }, [models, model, modelSearch]);

  const totalModelRequests = useMemo(
    () => models.reduce((sum, m) => sum + m.requestCount, 0),
    [models],
  );

  const hasActiveFilters =
    range.preset !== "all" || appType !== "all" || model != null;

  return (
    <div className="flex flex-wrap items-center gap-2">
      {/* Date Range Picker */}
      <UsageDateRangePicker
        selection={range}
        triggerLabel={rangeLabel}
        onApply={onRangeChange}
      />

      <span aria-hidden="true" className="mx-0.5 h-4 w-px bg-border" />

      {/* Agent Filter Pills */}
      <div
        role="group"
        aria-label="按 AI 工具筛选"
        className="agent-filter flex max-w-full flex-wrap items-center gap-0.5 rounded-lg border border-strong bg-surface p-0.5"
      >
        <button
          type="button"
          aria-pressed={appType === "all"}
          onClick={() => onAppTypeChange("all")}
          className={cn(
            "inline-flex h-[26px] items-center rounded-md px-2.5 text-xs font-medium transition-colors",
            appType === "all"
              ? "bg-selected font-semibold text-fg-1"
              : "text-fg-2 hover:bg-subtle hover:text-fg-1",
          )}
        >
          全部
        </button>

        {visibleApps.map((entry) => {
          const meta = getAgentMeta(entry.appType);
          const active = appType === entry.appType;
          return (
            <HoverTip
              key={entry.appType}
              content={
                <div className="space-y-0.5">
                  <div className="font-semibold text-fg-1">{meta.label}</div>
                  <div className="text-[11px] tabular-nums text-fg-2">
                    {fmtInt(entry.summary.totalRequests)} 次请求 ·{" "}
                    {formatTokensCompact(entry.summary.realTotalTokens)} Tokens
                    · {money(entry.summary.totalCost, 2)}
                  </div>
                </div>
              }
            >
              <button
                type="button"
                aria-pressed={active}
                aria-label={meta.label}
                onClick={() =>
                  onAppTypeChange(active ? "all" : entry.appType)
                }
                className={cn(
                  "inline-flex h-[26px] items-center gap-1.5 rounded-md px-2 text-xs transition-colors",
                  active
                    ? "bg-selected font-semibold text-fg-1"
                    : "text-fg-2 hover:bg-subtle hover:text-fg-1",
                )}
              >
                <AgentGlyph appType={entry.appType} size={15} />
                <span className="max-w-[90px] truncate">{meta.shortLabel}</span>
              </button>
            </HoverTip>
          );
        })}
      </div>

      {/* Model Filter Dropdown */}
      <PopoverPrimitive.Root
        open={modelOpen}
        onOpenChange={(next) => {
          setModelOpen(next);
          if (!next) setModelSearch("");
        }}
      >
        <PopoverPrimitive.Trigger asChild>
          <button
            type="button"
            title={model ? `当前模型：${model}` : "全部模型"}
            className={cn(
              "inline-flex h-8 max-w-[240px] shrink items-center gap-1.5 rounded-lg border border-strong bg-surface pl-2.5 pr-2 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle",
              model != null && "border-action/60",
            )}
          >
            <Cpu aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-fg-3" />
            <span
              className={cn(
                "min-w-0 truncate",
                model && "font-mono text-[11.5px]",
              )}
            >
              {model ?? "全部模型"}
            </span>
            <ChevronDown
              aria-hidden="true"
              className="h-3.5 w-3.5 shrink-0 text-fg-3"
            />
          </button>
        </PopoverPrimitive.Trigger>

        <PopoverPrimitive.Portal>
          <PopoverPrimitive.Content
            align="start"
            sideOffset={6}
            collisionPadding={12}
            className="animate-surface-in z-[110] w-[290px] rounded-xl border border-strong bg-surface p-1.5 shadow-surface-lg outline-none"
          >
            <div className="relative mb-1.5">
              <Search
                aria-hidden="true"
                className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-3"
              />
              <input
                type="text"
                value={modelSearch}
                onChange={(e) => setModelSearch(e.target.value)}
                placeholder="搜索模型名称..."
                aria-label="搜索模型名称"
                className="h-7 w-full rounded-md border border-border bg-subtle pl-7 pr-7 text-xs text-fg-1 placeholder:text-fg-3 focus:border-action focus:outline-none"
              />
              {modelSearch && (
                <button
                  type="button"
                  aria-label="清空模型搜索"
                  onClick={() => setModelSearch("")}
                  className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-fg-3 hover:text-fg-1"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>

            <div className="max-h-[280px] overflow-y-auto py-0.5">
              {!modelSearch.trim() && (
                <button
                  type="button"
                  onClick={() => {
                    onModelChange(undefined);
                    setModelOpen(false);
                  }}
                  className={cn(
                    "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left text-xs transition-colors hover:bg-subtle",
                    model == null
                      ? "bg-selected font-semibold text-fg-1"
                      : "text-fg-2",
                  )}
                >
                  <Check
                    aria-hidden="true"
                    className={cn(
                      "h-3.5 w-3.5 shrink-0 text-action-text",
                      model != null && "invisible",
                    )}
                  />
                  <span className="flex-1 truncate">全部模型</span>
                  <span className="text-[11px] tabular-nums text-fg-3">
                    {fmtInt(totalModelRequests)}
                  </span>
                </button>
              )}

              {modelOptions.length === 0 ? (
                <div className="py-5 text-center text-xs text-fg-3">
                  无匹配模型
                </div>
              ) : (
                modelOptions.map((option) => {
                  const active = model === option.name;
                  return (
                    <button
                      key={option.name}
                      type="button"
                      title={option.name}
                      onClick={() => {
                        onModelChange(active ? undefined : option.name);
                        setModelOpen(false);
                      }}
                      className={cn(
                        "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left text-xs transition-colors hover:bg-subtle",
                        active
                          ? "bg-selected font-semibold text-fg-1"
                          : "text-fg-2",
                      )}
                    >
                      <Check
                        aria-hidden="true"
                        className={cn(
                          "h-3.5 w-3.5 shrink-0 text-action-text",
                          !active && "invisible",
                        )}
                      />
                      <span className="min-w-0 flex-1 truncate font-mono text-[11.5px]">
                        {option.name}
                      </span>
                      <span className="shrink-0 text-[11px] tabular-nums text-fg-3">
                        {fmtInt(option.count)}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </PopoverPrimitive.Content>
        </PopoverPrimitive.Portal>
      </PopoverPrimitive.Root>

      {/* Clear Filters */}
      {hasActiveFilters && (
        <button
          type="button"
          onClick={onClearFilters}
          className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
        >
          <RotateCcw aria-hidden="true" className="h-3 w-3" />
          <span>清除筛选</span>
        </button>
      )}
    </div>
  );
}
