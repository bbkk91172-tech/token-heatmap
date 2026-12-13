import { useAppSettings } from "@/context/AppSettingsContext";
import { fmtInt, formatHitRatePercent, formatTokensShortZh } from "./format";

export interface UsageTooltipCardProps {
  heading: string;
  tokens: number;
  requests: number;
  /** USD cost; null if unavailable */
  cost: number | null;
  /** Optional cache hit rate (0–1); null means no cacheable input */
  hitRate?: number | null;
}

/** Hover tooltip card for heatmap cells */
export function UsageTooltipCard({
  heading,
  tokens,
  requests,
  cost,
  hitRate,
}: UsageTooltipCardProps) {
  const { money } = useAppSettings();
  const costDigits = cost != null && cost > 0 && cost < 0.01 ? 4 : 2;

  const rows: Array<{ label: string; value: string }> = [
    { label: "Tokens", value: formatTokensShortZh(tokens) },
    { label: "请求数", value: fmtInt(requests) },
    { label: "成本", value: cost == null ? "—" : money(cost, costDigits) },
  ];

  if (hitRate !== undefined) {
    rows.push({
      label: "缓存命中率",
      value: hitRate == null ? "—" : formatHitRatePercent(hitRate),
    });
  }

  return (
    <div className="min-w-[186px] rounded-xl border border-strong bg-surface px-3.5 py-2.5 shadow-surface-lg">
      <p className="m-0 mb-2 whitespace-nowrap text-xs font-semibold text-fg-1">
        {heading}
      </p>
      <div className="grid grid-cols-[auto_1fr] gap-x-5 gap-y-1 text-xs">
        {rows.map((row) => (
          <div key={row.label} className="contents">
            <span className="whitespace-nowrap text-fg-2">{row.label}</span>
            <span className="whitespace-nowrap text-right font-medium tabular-nums text-fg-1">
              {row.value}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
