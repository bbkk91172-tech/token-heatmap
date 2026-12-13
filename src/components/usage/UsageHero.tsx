import { useId, useState } from "react";
import { ChevronDown } from "lucide-react";
import { HelpTip } from "@/components/ui/HelpTip";
import { HoverTip } from "@/components/ui/HoverTip";
import { useAppSettings } from "@/context/AppSettingsContext";
import { cn } from "@/lib/utils";
import {
  getCacheWriteAvailability,
  type UsageMetric,
  type UsageSummary,
  type UsageSummaryByApp,
} from "@/types/usage";
import {
  fmtInt,
  formatHitRatePercent,
  formatTokensCompact,
  parseFiniteNumber,
} from "./format";

export interface UsageHeroProps {
  summary: UsageSummary | undefined;
  apps: UsageSummaryByApp[];
  appType?: string;
  isLoading: boolean;
  metric: UsageMetric;
  onMetricChange: (metric: UsageMetric) => void;
}

/** Combine per-app summaries when global rollups are aggregated client-side */
export function aggregateSummaries(items: UsageSummary[]): UsageSummary {
  let totalRequests = 0;
  let successCount = 0;
  let totalCostNum = 0;
  let input = 0;
  let output = 0;
  let cacheCreation = 0;
  let cacheRead = 0;

  for (const s of items) {
    totalRequests += s.totalRequests;
    successCount += Math.round((s.totalRequests * s.successRate) / 100);
    totalCostNum += parseFiniteNumber(s.totalCost) ?? 0;
    input += s.totalInputTokens;
    output += s.totalOutputTokens;
    cacheCreation += s.totalCacheCreationTokens;
    cacheRead += s.totalCacheReadTokens;
  }

  const cacheableInput = input + cacheCreation + cacheRead;
  return {
    totalRequests,
    totalCost: totalCostNum.toFixed(6),
    totalInputTokens: input,
    totalOutputTokens: output,
    totalCacheCreationTokens: cacheCreation,
    totalCacheReadTokens: cacheRead,
    successRate: totalRequests > 0 ? (successCount / totalRequests) * 100 : 0,
    realTotalTokens: input + output + cacheCreation + cacheRead,
    cacheHitRate: cacheableInput > 0 ? cacheRead / cacheableInput : 0,
  };
}

function MetricCell({
  label,
  help,
  value,
  title,
  selected,
  onSelect,
}: {
  label: string;
  help?: { title: string; body: string };
  value: string;
  title?: string;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <div className="metric-cell group relative min-w-0 px-4 pb-3.5 pt-3">
      <button
        type="button"
        aria-pressed={selected}
        aria-label={`${label} ${value}`}
        onClick={onSelect}
        className={cn(
          "absolute inset-0 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
          selected
            ? "bg-subtle/40 after:absolute after:bottom-0 after:left-0 after:right-0 after:h-[2px] after:bg-[var(--chart-usage)]"
            : "group-hover:bg-subtle/50",
        )}
      />
      <div className="pointer-events-none relative flex min-w-0 flex-col gap-1">
        <div className="flex h-[18px] min-w-0 items-center gap-1">
          <span
            className={cn(
              "truncate text-xs",
              selected ? "font-medium text-fg-1" : "text-fg-2",
            )}
          >
            {label}
          </span>
          {help && (
            <span className="pointer-events-auto flex items-center">
              <HelpTip title={help.title} side="bottom" align="end">
                {help.body}
              </HelpTip>
            </span>
          )}
        </div>

        <HoverTip content={title} side="right">
          <span
            aria-hidden="true"
            onClick={onSelect}
            className={cn(
              "metric-value max-w-full self-start truncate text-2xl font-semibold leading-7 tracking-tight tabular-nums",
              title && "pointer-events-auto cursor-pointer",
              selected ? "text-fg-1" : "text-fg-2 group-hover:text-fg-1",
            )}
          >
            {value}
          </span>
        </HoverTip>
      </div>
    </div>
  );
}

function SubMetric({
  label,
  value,
  title,
  muted,
  help,
}: {
  label: string;
  value: string;
  title?: string;
  muted?: boolean;
  help?: { title: string; body: string };
}) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5 px-4 py-2.5">
      <span className="flex h-[18px] items-center gap-1 whitespace-nowrap text-xs text-fg-3">
        {label}
        {help && (
          <HelpTip title={help.title} side="bottom" align="start">
            {help.body}
          </HelpTip>
        )}
      </span>
      <HoverTip content={title} side="right">
        <span
          className={cn(
            "self-start whitespace-nowrap text-[15px] font-semibold tabular-nums",
            muted ? "font-medium text-fg-3" : "text-fg-2",
          )}
        >
          {value}
        </span>
      </HoverTip>
    </div>
  );
}

export function UsageHero({
  summary,
  apps,
  appType,
  isLoading,
  metric,
  onMetricChange,
}: UsageHeroProps) {
  const { money, moneyTitle } = useAppSettings();
  const [moreOpen, setMoreOpen] = useState(false);
  const moreId = useId();

  const cacheWriteState = getCacheWriteAvailability(
    appType && appType !== "all" ? [appType] : apps.map((a) => a.appType),
  );

  const input = summary?.totalInputTokens ?? 0;
  const output = summary?.totalOutputTokens ?? 0;
  const cacheWrite = summary?.totalCacheCreationTokens ?? 0;
  const cacheRead = summary?.totalCacheReadTokens ?? 0;
  const realTotal = summary?.realTotalTokens ?? 0;
  const hitRate = summary?.cacheHitRate ?? 0;
  const totalCost = parseFiniteNumber(summary?.totalCost);
  const requests = summary?.totalRequests ?? 0;

  const placeholder = isLoading ? "…" : requests === 0 ? "—" : undefined;
  const hitRateKnown = input + cacheWrite + cacheRead > 0;
  const exact = (text: string | undefined) => (placeholder ? undefined : text);

  const cacheWriteHelp =
    cacheWriteState === "na"
      ? "当前所选工具的会话日志不记录缓存写入 Token"
      : cacheWriteState === "partial"
        ? "部分工具的会话日志不区分缓存写入 Token，此项仅含可识别的记录"
        : undefined;

  return (
    <section
      aria-label="核心用量指标"
      className="relative z-10 border-b border-border"
    >
      <div className="grid grid-cols-2 divide-x divide-border sm:grid-cols-4">
        <MetricCell
          label="总成本"
          help={{
            title: "官方 API 额度估算",
            body: "统一按照 LiteLLM 价格数据库中的各厂商官方 API 标准单价（新增输入 / 输出 / 缓存写入 / 缓存命中）进行额度估算。",
          }}
          value={placeholder ?? (totalCost == null ? "—" : money(totalCost, 2))}
          title={
            totalCost == null ? undefined : exact(moneyTitle(totalCost, 6))
          }
          selected={metric === "cost"}
          onSelect={() => onMetricChange("cost")}
        />
        <MetricCell
          label="总请求数"
          value={placeholder ?? fmtInt(requests)}
          selected={metric === "requests"}
          onSelect={() => onMetricChange("requests")}
        />
        <MetricCell
          label="真实消耗 Tokens"
          help={{
            title: "真实消耗 Tokens",
            body: "新增输入 + 输出 + 缓存写入 + 缓存命中，反映模型实际处理的总 Token 规模。",
          }}
          value={placeholder ?? formatTokensCompact(realTotal)}
          title={exact(`${fmtInt(realTotal)} Tokens`)}
          selected={metric === "tokens"}
          onSelect={() => onMetricChange("tokens")}
        />
        <MetricCell
          label="缓存命中率"
          help={{
            title: "缓存命中率",
            body: "缓存命中 ÷ (新增输入 + 缓存写入 + 缓存命中)，越高表示上下文复用越充分。",
          }}
          value={
            placeholder ?? (hitRateKnown ? formatHitRatePercent(hitRate) : "—")
          }
          title={
            hitRateKnown
              ? exact(
                  `缓存命中 ${fmtInt(cacheRead)} / 可缓存输入 ${fmtInt(input + cacheWrite + cacheRead)}`,
                )
              : undefined
          }
          selected={metric === "hitRate"}
          onSelect={() => onMetricChange("hitRate")}
        />
      </div>

      {/* Expandable 4-part token breakdown */}
      <div
        id={moreId}
        className={cn(
          "grid transition-[grid-template-rows] duration-200 ease-out",
          moreOpen ? "grid-rows-[1fr]" : "grid-rows-[0fr]",
        )}
        aria-hidden={!moreOpen}
      >
        <div className="min-h-0 overflow-hidden">
          <div className="grid grid-cols-2 divide-x divide-border border-t border-border sm:grid-cols-4">
            <SubMetric
              label="新增输入"
              value={placeholder ?? formatTokensCompact(input)}
              title={exact(fmtInt(input))}
            />
            <SubMetric
              label="输出 Tokens"
              value={placeholder ?? formatTokensCompact(output)}
              title={exact(fmtInt(output))}
            />
            <SubMetric
              label="缓存写入"
              value={
                cacheWriteState === "na"
                  ? "N/A"
                  : (placeholder ?? formatTokensCompact(cacheWrite))
              }
              title={
                cacheWriteState === "na" ? undefined : exact(fmtInt(cacheWrite))
              }
              muted={cacheWriteState === "na"}
              help={
                cacheWriteHelp
                  ? { title: "缓存写入", body: cacheWriteHelp }
                  : undefined
              }
            />
            <SubMetric
              label="缓存命中"
              value={placeholder ?? formatTokensCompact(cacheRead)}
              title={exact(fmtInt(cacheRead))}
            />
          </div>
        </div>
      </div>

      {/* Center expand button on divider */}
      <HoverTip content={moreOpen ? "收起 Token 构成" : "展开 Token 构成"}>
        <button
          type="button"
          aria-label={moreOpen ? "收起 Token 构成" : "展开 Token 构成"}
          aria-expanded={moreOpen}
          aria-controls={moreId}
          onClick={() => setMoreOpen((open) => !open)}
          className="absolute bottom-0 left-1/2 inline-flex h-5 w-5 -translate-x-1/2 translate-y-1/2 items-center justify-center rounded-full border border-strong bg-surface text-fg-3 transition-colors hover:bg-subtle hover:text-fg-1"
        >
          <ChevronDown
            aria-hidden="true"
            className={cn(
              "h-3 w-3 transition-transform duration-200",
              moreOpen && "rotate-180",
            )}
          />
        </button>
      </HoverTip>
    </section>
  );
}
