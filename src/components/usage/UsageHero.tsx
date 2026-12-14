import { useId, useState } from "react";
import { ChevronDown } from "lucide-react";
import { HelpTip } from "@/components/ui/HelpTip";
import { HoverTip } from "@/components/ui/HoverTip";
import { useAppSettings } from "@/context/AppSettingsContext";
import { useAnimatedNumber } from "@/hooks/useAnimatedNumber";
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
  /** Optional immediately preceding period summary for delta comparison */
  previousSummary?: UsageSummary;
  /** Prefix label for delta comparison, e.g. "较昨日同期" / "较上 7 天" */
  comparisonLabel?: string;
  apps: UsageSummaryByApp[];
  appType?: string;
  isLoading: boolean;
  metric: UsageMetric;
  onMetricChange: (metric: UsageMetric) => void;
}

interface MetricDelta {
  text: string;
  tone: "positive" | "negative" | "neutral";
  tooltip: string;
}

function formatRatioDelta(
  label: string,
  current: number,
  previous: number,
  previousFormatted: string,
  polarity: "lower-better" | "neutral",
): MetricDelta | null {
  if (!Number.isFinite(current) || !Number.isFinite(previous)) return null;
  if (previous <= 0) {
    if (current <= 0) return null;
    return {
      text: `${label} 新增`,
      tone: "neutral",
      tooltip: `${label}：${previousFormatted}`,
    };
  }
  const pct = ((current - previous) / previous) * 100;
  if (Math.abs(pct) < 0.05) {
    return {
      text: `${label} 持平`,
      tone: "neutral",
      tooltip: `${label}：${previousFormatted}`,
    };
  }
  const up = pct > 0;
  const absPct = Math.abs(pct);
  const formattedPct =
    absPct >= 999.5
      ? "999%+"
      : absPct >= 100
        ? `${Math.round(absPct)}%`
        : `${absPct.toFixed(1)}%`;
  const tone: MetricDelta["tone"] =
    polarity === "lower-better"
      ? up
        ? "negative"
        : "positive"
      : "neutral";
  return {
    text: `${label} ${up ? "↑" : "↓"}${formattedPct}`,
    tone,
    tooltip: `${label}：${previousFormatted}`,
  };
}

function formatHitRateDelta(
  label: string,
  current: number,
  previous: number,
  currentKnown: boolean,
  previousKnown: boolean,
): MetricDelta | null {
  if (!currentKnown || !previousKnown) return null;
  const diffPp = (current - previous) * 100;
  const previousFormatted = formatHitRatePercent(previous);
  if (Math.abs(diffPp) < 0.05) {
    return {
      text: `${label} 持平`,
      tone: "neutral",
      tooltip: `${label}：${previousFormatted}`,
    };
  }
  const up = diffPp > 0;
  return {
    text: `${label} ${up ? "↑" : "↓"}${Math.abs(diffPp).toFixed(1)}pp`,
    tone: up ? "positive" : "negative",
    tooltip: `${label}：${previousFormatted}`,
  };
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
  ariaValue,
  title,
  delta,
  loading,
  selected,
  onSelect,
}: {
  label: string;
  help?: { title: string; body: string };
  value: string;
  ariaValue?: string;
  title?: string;
  delta?: MetricDelta | null;
  loading?: boolean;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <div className="metric-cell group relative min-w-0 px-4 pb-3.5 pt-3">
      <button
        type="button"
        aria-pressed={selected}
        aria-label={`${label} ${ariaValue ?? value}`}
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

        {loading ? (
          <div className="flex h-7 items-center" aria-hidden="true">
            <span className="skeleton-block h-6 w-24 rounded-md" />
          </div>
        ) : (
          <HoverTip content={title} side="right">
            <span
              aria-hidden="true"
              onClick={onSelect}
              className={cn(
                "metric-value max-w-full self-start truncate text-2xl font-semibold leading-7 tracking-tight tabular-nums transition-colors duration-150",
                title && "pointer-events-auto cursor-pointer",
                selected ? "text-fg-1" : "text-fg-2 group-hover:text-fg-1",
              )}
            >
              {value}
            </span>
          </HoverTip>
        )}

        {!loading && delta && (
          <HoverTip content={delta.tooltip} side="bottom" align="start">
            <span
              className={cn(
                "pointer-events-auto self-start truncate text-[11px] font-medium leading-4 tabular-nums",
                delta.tone === "positive"
                  ? "text-success-text"
                  : delta.tone === "negative"
                    ? "text-warning-text"
                    : "text-fg-3",
              )}
            >
              {delta.text}
            </span>
          </HoverTip>
        )}
      </div>
    </div>
  );
}

function SubMetric({
  label,
  value,
  title,
  muted,
  loading,
  help,
}: {
  label: string;
  value: string;
  title?: string;
  muted?: boolean;
  loading?: boolean;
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
      {loading ? (
        <div className="flex h-[22px] items-center" aria-hidden="true">
          <span className="skeleton-block h-4 w-16 rounded" />
        </div>
      ) : (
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
      )}
    </div>
  );
}

export function UsageHero({
  summary,
  previousSummary,
  comparisonLabel,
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

  const showSkeleton = isLoading && summary == null;
  const isEmpty = !showSkeleton && requests === 0;
  const hitRateKnown = input + cacheWrite + cacheRead > 0;
  const exact = (text: string | undefined) =>
    showSkeleton || isEmpty ? undefined : text;

  const animatedCost = useAnimatedNumber(
    showSkeleton || isEmpty ? null : totalCost,
    280,
  );
  const animatedRequests = useAnimatedNumber(
    showSkeleton || isEmpty ? null : requests,
    280,
  );
  const animatedTokens = useAnimatedNumber(
    showSkeleton || isEmpty ? null : realTotal,
    280,
  );
  const animatedHitRate = useAnimatedNumber(
    showSkeleton || isEmpty || !hitRateKnown ? null : hitRate,
    280,
  );
  const animatedInput = useAnimatedNumber(
    showSkeleton || isEmpty ? null : input,
    240,
  );
  const animatedOutput = useAnimatedNumber(
    showSkeleton || isEmpty ? null : output,
    240,
  );
  const animatedCacheWrite = useAnimatedNumber(
    showSkeleton || isEmpty || cacheWriteState === "na" ? null : cacheWrite,
    240,
  );
  const animatedCacheRead = useAnimatedNumber(
    showSkeleton || isEmpty ? null : cacheRead,
    240,
  );

  const prevCost = parseFiniteNumber(previousSummary?.totalCost);
  const prevRequests = previousSummary?.totalRequests ?? 0;
  const prevTokens = previousSummary?.realTotalTokens ?? 0;
  const prevHitRate = previousSummary?.cacheHitRate ?? 0;
  const prevHitRateKnown =
    previousSummary != null &&
    previousSummary.totalInputTokens +
      previousSummary.totalCacheCreationTokens +
      previousSummary.totalCacheReadTokens >
      0;

  const hasComparison =
    !showSkeleton && Boolean(comparisonLabel) && previousSummary != null;

  const costDelta =
    hasComparison && totalCost != null && prevCost != null
      ? formatRatioDelta(
          comparisonLabel!,
          totalCost,
          prevCost,
          money(prevCost, 2),
          "lower-better",
        )
      : null;

  const requestsDelta = hasComparison
    ? formatRatioDelta(
        comparisonLabel!,
        requests,
        prevRequests,
        `${fmtInt(prevRequests)} 次`,
        "neutral",
      )
    : null;

  const tokensDelta = hasComparison
    ? formatRatioDelta(
        comparisonLabel!,
        realTotal,
        prevTokens,
        `${formatTokensCompact(prevTokens)} Tokens`,
        "neutral",
      )
    : null;

  const hitRateDelta = hasComparison
    ? formatHitRateDelta(
        comparisonLabel!,
        hitRate,
        prevHitRate,
        hitRateKnown,
        prevHitRateKnown,
      )
    : null;

  const cacheWriteHelp =
    cacheWriteState === "na"
      ? "当前所选工具的会话日志不记录缓存写入 Token"
      : cacheWriteState === "partial"
        ? "部分工具的会话日志不区分缓存写入 Token，此项仅含可识别的记录"
        : undefined;

  const costText = isEmpty || totalCost == null ? "—" : money(animatedCost ?? totalCost, 2);
  const costExactText = isEmpty || totalCost == null ? "—" : money(totalCost, 2);
  const requestsText = isEmpty ? "—" : fmtInt(Math.round(animatedRequests ?? requests));
  const requestsExactText = isEmpty ? "—" : fmtInt(requests);
  const tokensText = isEmpty ? "—" : formatTokensCompact(Math.round(animatedTokens ?? realTotal));
  const tokensExactText = isEmpty ? "—" : formatTokensCompact(realTotal);
  const hitRateText =
    isEmpty || !hitRateKnown
      ? "—"
      : formatHitRatePercent(animatedHitRate ?? hitRate);
  const hitRateExactText =
    isEmpty || !hitRateKnown ? "—" : formatHitRatePercent(hitRate);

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
          value={costText}
          ariaValue={costExactText}
          title={
            totalCost == null ? undefined : exact(moneyTitle(totalCost, 6))
          }
          delta={costDelta}
          loading={showSkeleton}
          selected={metric === "cost"}
          onSelect={() => onMetricChange("cost")}
        />
        <MetricCell
          label="总请求数"
          value={requestsText}
          ariaValue={requestsExactText}
          delta={requestsDelta}
          loading={showSkeleton}
          selected={metric === "requests"}
          onSelect={() => onMetricChange("requests")}
        />
        <MetricCell
          label="真实消耗 Tokens"
          help={{
            title: "真实消耗 Tokens",
            body: "新增输入 + 输出 + 缓存写入 + 缓存命中，反映模型实际处理的总 Token 规模。",
          }}
          value={tokensText}
          ariaValue={tokensExactText}
          title={exact(`${fmtInt(realTotal)} Tokens`)}
          delta={tokensDelta}
          loading={showSkeleton}
          selected={metric === "tokens"}
          onSelect={() => onMetricChange("tokens")}
        />
        <MetricCell
          label="缓存命中率"
          help={{
            title: "缓存命中率",
            body: "缓存命中 ÷ (新增输入 + 缓存写入 + 缓存命中)，越高表示上下文复用越充分。",
          }}
          value={hitRateText}
          ariaValue={hitRateExactText}
          title={
            hitRateKnown
              ? exact(
                  `缓存命中 ${fmtInt(cacheRead)} / 可缓存输入 ${fmtInt(input + cacheWrite + cacheRead)}`,
                )
              : undefined
          }
          delta={hitRateDelta}
          loading={showSkeleton}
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
              value={isEmpty ? "—" : formatTokensCompact(Math.round(animatedInput ?? input))}
              title={exact(fmtInt(input))}
              loading={showSkeleton}
            />
            <SubMetric
              label="输出 Tokens"
              value={isEmpty ? "—" : formatTokensCompact(Math.round(animatedOutput ?? output))}
              title={exact(fmtInt(output))}
              loading={showSkeleton}
            />
            <SubMetric
              label="缓存写入"
              value={
                cacheWriteState === "na"
                  ? "N/A"
                  : isEmpty
                    ? "—"
                    : formatTokensCompact(Math.round(animatedCacheWrite ?? cacheWrite))
              }
              title={
                cacheWriteState === "na" ? undefined : exact(fmtInt(cacheWrite))
              }
              muted={cacheWriteState === "na"}
              loading={showSkeleton && cacheWriteState !== "na"}
              help={
                cacheWriteHelp
                  ? { title: "缓存写入", body: cacheWriteHelp }
                  : undefined
              }
            />
            <SubMetric
              label="缓存命中"
              value={isEmpty ? "—" : formatTokensCompact(Math.round(animatedCacheRead ?? cacheRead))}
              title={exact(fmtInt(cacheRead))}
              loading={showSkeleton}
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
