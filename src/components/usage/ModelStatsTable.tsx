import { useMemo, useState } from "react";
import { ArrowDown, ArrowUp, Check, Search, X } from "lucide-react";
import { HelpTip } from "@/components/ui/HelpTip";
import { useAppSettings } from "@/context/AppSettingsContext";
import { cn } from "@/lib/utils";
import type { ModelStats } from "@/types/usage";
import {
  fmtInt,
  formatHitRatePercent,
  formatSuccessRatePercent,
  formatTokensCompact,
  parseFiniteNumber,
} from "./format";

export type ModelSortKey =
  | "name"
  | "requests"
  | "cost"
  | "tokens"
  | "hitRate"
  | "successRate";

export type SortDirection = "asc" | "desc";

export interface ModelSortState {
  key: ModelSortKey;
  direction: SortDirection;
}

export interface ModelStatsTableProps {
  stats: ModelStats[];
  isLoading?: boolean;
  selectedModel?: string;
  onSelectModel?: (model: string | undefined) => void;
}

const FIRST_DIRECTION: Record<ModelSortKey, SortDirection> = {
  name: "asc",
  requests: "desc",
  cost: "desc",
  tokens: "desc",
  hitRate: "desc",
  successRate: "desc",
};

export function nextModelSort(
  current: ModelSortState,
  key: ModelSortKey,
): ModelSortState {
  if (current.key !== key) {
    return { key, direction: FIRST_DIRECTION[key] };
  }
  return {
    key,
    direction: current.direction === "asc" ? "desc" : "asc",
  };
}

function getSortValue(
  row: ModelStats,
  key: Exclude<ModelSortKey, "name">,
): number | null {
  switch (key) {
    case "requests":
      return row.requestCount;
    case "cost":
      return parseFiniteNumber(row.totalCost);
    case "tokens":
      return row.totalTokens;
    case "hitRate":
      return row.cacheableInputTokens > 0
        ? row.cacheReadTokens / row.cacheableInputTokens
        : null;
    case "successRate":
      return row.successRate;
  }
}

const nameCollator = new Intl.Collator(undefined, {
  numeric: true,
  sensitivity: "base",
});

export function sortModelStats(
  rows: readonly ModelStats[],
  sort: ModelSortState,
): ModelStats[] {
  const sign = sort.direction === "asc" ? 1 : -1;
  const byName = (a: ModelStats, b: ModelStats) =>
    nameCollator.compare(a.model, b.model);
  const tieBreak = (a: ModelStats, b: ModelStats) =>
    b.requestCount - a.requestCount || byName(a, b);

  return [...rows].sort((a, b) => {
    if (sort.key === "name") {
      return sign * byName(a, b) || b.requestCount - a.requestCount;
    }
    const va = getSortValue(a, sort.key);
    const vb = getSortValue(b, sort.key);
    if (va == null || vb == null) {
      if (va == null && vb == null) return tieBreak(a, b);
      return va == null ? 1 : -1;
    }
    return sign * (va - vb) || tieBreak(a, b);
  });
}

function SortableHeader({
  sortKey,
  sort,
  onSort,
  help,
  align = "left",
  children,
}: {
  sortKey: ModelSortKey;
  sort: ModelSortState;
  onSort: (key: ModelSortKey) => void;
  help?: React.ReactNode;
  align?: "left" | "right";
  children: React.ReactNode;
}) {
  const active = sort.key === sortKey;
  const Icon = sort.direction === "asc" ? ArrowUp : ArrowDown;

  return (
    <th
      aria-sort={
        active
          ? sort.direction === "asc"
            ? "ascending"
            : "descending"
          : undefined
      }
      className={cn(
        "whitespace-nowrap border-b border-border px-3.5 py-2.5 text-xs font-medium text-fg-2 first:pl-4 last:pr-4",
        align === "right" ? "text-right" : "text-left",
      )}
    >
      <span
        className={cn(
          "inline-flex items-center gap-1",
          align === "right" && "justify-end",
        )}
      >
        <button
          type="button"
          onClick={() => onSort(sortKey)}
          className="-mx-1 inline-flex cursor-pointer items-center gap-1 rounded px-1 font-medium transition-colors hover:text-fg-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <span>{children}</span>
          {active && (
            <Icon
              aria-hidden="true"
              className="h-3 w-3 text-action-text"
              strokeWidth={2.2}
            />
          )}
        </button>
        {help}
      </span>
    </th>
  );
}

export function ModelStatsTable({
  stats,
  isLoading = false,
  selectedModel,
  onSelectModel,
}: ModelStatsTableProps) {
  const { money, moneyTitle } = useAppSettings();
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<ModelSortState>({
    key: "requests",
    direction: "desc",
  });

  const handleSort = (key: ModelSortKey) => {
    setSort((current) => nextModelSort(current, key));
  };

  const filteredAndSorted = useMemo(() => {
    const q = search.trim().toLowerCase();
    const filtered = q
      ? stats.filter((row) => row.model.toLowerCase().includes(q))
      : stats;
    return sortModelStats(filtered, sort);
  }, [stats, search, sort]);

  const toggleModelRow = (modelName: string) => {
    if (!onSelectModel) return;
    onSelectModel(selectedModel === modelName ? undefined : modelName);
  };

  return (
    <section
      aria-label="模型用量排行"
      className="usage-panel model-panel overflow-hidden rounded-xl border border-border bg-surface shadow-surface-sm"
    >
      {/* Card Header */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-3">
        <div className="flex min-w-0 items-center gap-2">
          <h2 className="m-0 text-[13px] font-semibold text-fg-1">模型</h2>
          <span className="inline-flex h-5 min-w-[20px] items-center justify-center rounded-full bg-subtle px-1.5 text-[11px] font-medium tabular-nums text-fg-2">
            {filteredAndSorted.length}
          </span>
          {selectedModel && (
            <span className="inline-flex max-w-[260px] items-center gap-1 rounded-md border border-action/40 bg-action-soft px-2 py-0.5 text-[11px] font-medium text-action-text">
              <span className="truncate font-mono">{selectedModel}</span>
              {onSelectModel && (
                <button
                  type="button"
                  aria-label="取消模型筛选"
                  onClick={() => onSelectModel(undefined)}
                  className="rounded p-0.5 hover:bg-action/20"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </span>
          )}
        </div>

        {/* Search input */}
        <div className="relative w-[220px] max-w-full">
          <Search
            aria-hidden="true"
            className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-fg-3"
          />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="搜索模型..."
            aria-label="搜索模型"
            className="h-7 w-full rounded-md border border-border bg-subtle pl-7 pr-7 text-xs text-fg-1 placeholder:text-fg-3 transition-colors focus:border-action focus:outline-none"
          />
          {search && (
            <button
              type="button"
              aria-label="清空搜索"
              onClick={() => setSearch("")}
              className="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-fg-3 hover:text-fg-1"
            >
              <X className="h-3 w-3" />
            </button>
          )}
        </div>
      </div>

      {/* Table */}
      {isLoading ? (
        <div
          aria-label="正在加载模型统计"
          className="divide-y divide-border"
        >
          <div className="flex items-center gap-4 bg-subtle/75 px-4 py-2.5">
            <span className="skeleton-block h-3.5 w-24 rounded" />
            <span className="skeleton-block ml-auto h-3.5 w-12 rounded" />
            <span className="skeleton-block h-3.5 w-12 rounded" />
            <span className="skeleton-block h-3.5 w-14 rounded" />
            <span className="skeleton-block h-3.5 w-12 rounded" />
            <span className="skeleton-block h-3.5 w-12 rounded" />
          </div>
          {[68, 52, 60, 44, 56].map((widthPct, idx) => (
            <div
              key={idx}
              className="flex h-10 items-center gap-4 px-4"
            >
              <div className="min-w-0 flex-1">
                <span
                  className="skeleton-block h-3.5 rounded"
                  style={{ width: `${widthPct}%`, maxWidth: 220 }}
                />
              </div>
              <span className="skeleton-block h-3.5 w-12 rounded" />
              <span className="skeleton-block h-3.5 w-14 rounded" />
              <span className="skeleton-block h-3.5 w-14 rounded" />
              <span className="skeleton-block h-3.5 w-11 rounded" />
              <span className="skeleton-block h-3.5 w-11 rounded" />
            </div>
          ))}
        </div>
      ) : (
        <div className="w-full overflow-x-auto">
          <table
            aria-label="模型统计"
            className="w-full border-separate border-spacing-0 text-xs tabular-nums"
          >
            <thead>
              <tr className="bg-subtle/75">
                <SortableHeader sortKey="name" sort={sort} onSort={handleSort}>
                  模型
                </SortableHeader>
                <SortableHeader
                  sortKey="requests"
                  sort={sort}
                  onSort={handleSort}
                  align="right"
                >
                  请求数
                </SortableHeader>
                <SortableHeader
                  sortKey="cost"
                  sort={sort}
                  onSort={handleSort}
                  align="right"
                >
                  成本
                </SortableHeader>
                <SortableHeader
                  sortKey="tokens"
                  sort={sort}
                  onSort={handleSort}
                  align="right"
                >
                  Tokens
                </SortableHeader>
                <SortableHeader
                  sortKey="hitRate"
                  sort={sort}
                  onSort={handleSort}
                  align="right"
                  help={
                    <HelpTip title="缓存命中率" side="bottom" align="end">
                      缓存命中 ÷ (新增输入 + 缓存写入 + 缓存命中)
                    </HelpTip>
                  }
                >
                  命中率
                </SortableHeader>
                <SortableHeader
                  sortKey="successRate"
                  sort={sort}
                  onSort={handleSort}
                  align="right"
                >
                  成功率
                </SortableHeader>
              </tr>
            </thead>
            <tbody>
              {filteredAndSorted.length === 0 ? (
                <tr>
                  <td
                    colSpan={6}
                    className="py-10 text-center text-xs text-fg-3"
                  >
                    {search.trim() ? "没有匹配的模型记录" : "暂无模型统计数据"}
                  </td>
                </tr>
              ) : (
                filteredAndSorted.map((stat) => {
                  const isSelected = selectedModel === stat.model;
                  const hitRateKnown = stat.cacheableInputTokens > 0;
                  const hitRate = hitRateKnown
                    ? stat.cacheReadTokens / stat.cacheableInputTokens
                    : null;

                  return (
                    <tr
                      key={stat.model}
                      tabIndex={onSelectModel ? 0 : undefined}
                      aria-selected={isSelected}
                      onClick={() => toggleModelRow(stat.model)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter" || event.key === " ") {
                          event.preventDefault();
                          toggleModelRow(stat.model);
                        }
                      }}
                      className={cn(
                        "h-10 transition-colors [&:not(:last-child)>td]:border-b [&>td]:border-border",
                        onSelectModel && "cursor-pointer",
                        isSelected
                          ? "bg-action-soft"
                          : "hover:bg-subtle/70",
                      )}
                    >
                      <td className="whitespace-nowrap px-3.5 pl-4 font-mono text-xs text-fg-1">
                        <div className="flex items-center gap-2">
                          <span
                            title={stat.model}
                            className={cn(
                              "max-w-[360px] truncate",
                              isSelected && "font-semibold text-action-text",
                            )}
                          >
                            {stat.model}
                          </span>
                          {isSelected && (
                            <Check
                              aria-hidden="true"
                              className="h-3.5 w-3.5 shrink-0 text-action-text"
                            />
                          )}
                        </div>
                      </td>
                      <td className="whitespace-nowrap px-3.5 text-right text-fg-1">
                        {fmtInt(stat.requestCount)}
                      </td>
                      <td
                        className="whitespace-nowrap px-3.5 text-right font-medium text-fg-1"
                        title={`${moneyTitle(stat.totalCost, 6) ?? ""} · 均价 ${money(stat.avgCostPerRequest, 4)}/次`}
                      >
                        {money(stat.totalCost, 2)}
                      </td>
                      <td
                        className="whitespace-nowrap px-3.5 text-right text-fg-1"
                        title={`${fmtInt(stat.totalTokens)} Tokens`}
                      >
                        {formatTokensCompact(stat.totalTokens)}
                      </td>
                      <td
                        className={cn(
                          "whitespace-nowrap px-3.5 text-right",
                          hitRate == null ? "text-fg-3" : "text-fg-1",
                        )}
                        title={
                          hitRateKnown
                            ? `缓存命中 ${fmtInt(stat.cacheReadTokens)} / 可缓存输入 ${fmtInt(stat.cacheableInputTokens)}`
                            : undefined
                        }
                      >
                        {hitRate == null ? "—" : formatHitRatePercent(hitRate)}
                      </td>
                      <td className="whitespace-nowrap px-3.5 pr-4 text-right text-fg-1">
                        {formatSuccessRatePercent(stat.successRate)}
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
