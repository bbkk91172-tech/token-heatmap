import { lazy, Suspense } from "react";
import { Loader2 } from "lucide-react";
import type { UsageTrendChartProps } from "./UsageTrendChart";

// The startup heatmap does not need Recharts. Both trend views share this chunk.
const Chart = lazy(async () => ({
  default: (await import("./UsageTrendChart")).UsageTrendChart,
}));

export function UsageTrendChart(props: UsageTrendChartProps) {
  return (
    <Suspense
      fallback={
        <div
          className="flex items-center justify-center"
          style={{ height: props.embedded ? 180 : 300 }}
          role="status"
          aria-label="加载趋势图"
        >
          <Loader2 className="h-4 w-4 animate-spin text-fg-3" />
        </div>
      }
    >
      <Chart {...props} />
    </Suspense>
  );
}
