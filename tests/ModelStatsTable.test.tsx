import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ModelStatsTable } from "@/components/usage/ModelStatsTable";
import type { ModelStats } from "@/types/usage";

const SAMPLE_MODELS: ModelStats[] = [
  {
    model: "claude-sonnet-4-5",
    requestCount: 420,
    totalTokens: 52_000_000,
    totalCost: "18.50",
    avgCostPerRequest: "0.0440",
    successRate: 99.5,
    cacheReadTokens: 42_000_000,
    cacheableInputTokens: 45_000_000,
  },
  {
    model: "gpt-5.3-codex",
    requestCount: 1_200,
    totalTokens: 128_000_000,
    totalCost: "32.10",
    avgCostPerRequest: "0.0268",
    successRate: 98.2,
    cacheReadTokens: 90_000_000,
    cacheableInputTokens: 110_000_000,
  },
  {
    model: "gemini-2.5-pro",
    requestCount: 150,
    totalTokens: 14_500_000,
    totalCost: "4.20",
    avgCostPerRequest: "0.0280",
    successRate: 100,
    cacheReadTokens: 0,
    cacheableInputTokens: 0,
  },
];

describe("ModelStatsTable", () => {
  it("defaults to sorting by request count descending and re-sorts on column click", () => {
    render(<ModelStatsTable stats={SAMPLE_MODELS} />);

    const getRowModels = () =>
      screen
        .getAllByRole("row")
        .slice(1)
        .map((row) => row.querySelector("td")?.textContent?.trim());

    // Default sort: requests descending (1200 -> 420 -> 150)
    expect(getRowModels()).toEqual([
      "gpt-5.3-codex",
      "claude-sonnet-4-5",
      "gemini-2.5-pro",
    ]);

    // Click '请求数' again -> flips to ascending
    fireEvent.click(screen.getByRole("button", { name: "请求数" }));
    expect(getRowModels()).toEqual([
      "gemini-2.5-pro",
      "claude-sonnet-4-5",
      "gpt-5.3-codex",
    ]);

    // Click '命中率' -> descending, null/unknown ("—") always stays last
    fireEvent.click(screen.getByRole("button", { name: "命中率" }));
    expect(getRowModels()).toEqual([
      "claude-sonnet-4-5", // 93.3%
      "gpt-5.3-codex", // 81.8%
      "gemini-2.5-pro", // —
    ]);

    // Click '模型' -> alphabetical ascending
    fireEvent.click(screen.getByRole("button", { name: "模型" }));
    expect(getRowModels()).toEqual([
      "claude-sonnet-4-5",
      "gemini-2.5-pro",
      "gpt-5.3-codex",
    ]);
  });

  it("filters rows via quick search input", () => {
    render(<ModelStatsTable stats={SAMPLE_MODELS} />);

    const input = screen.getByLabelText("搜索模型");
    fireEvent.change(input, { target: { value: "claude" } });

    expect(screen.getByText("claude-sonnet-4-5")).toBeInTheDocument();
    expect(screen.queryByText("gpt-5.3-codex")).not.toBeInTheDocument();
    expect(screen.queryByText("gemini-2.5-pro")).not.toBeInTheDocument();

    fireEvent.change(input, { target: { value: "nonexistent-model" } });
    expect(screen.getByText("没有匹配的模型记录")).toBeInTheDocument();
  });

  it("toggles model selection filter when clicking a model row", () => {
    const onSelectModel = vi.fn();
    const { rerender } = render(
      <ModelStatsTable
        stats={SAMPLE_MODELS}
        selectedModel={undefined}
        onSelectModel={onSelectModel}
      />,
    );

    fireEvent.click(screen.getByText("gpt-5.3-codex"));
    expect(onSelectModel).toHaveBeenCalledWith("gpt-5.3-codex");

    // Clicking the already selected row clears the filter
    rerender(
      <ModelStatsTable
        stats={SAMPLE_MODELS}
        selectedModel="gpt-5.3-codex"
        onSelectModel={onSelectModel}
      />,
    );

    const rows = screen.getAllByRole("row");
    const activeRow = rows.find((r) => r.getAttribute("aria-selected") === "true");
    expect(activeRow).toBeDefined();
    fireEvent.click(activeRow!);
    expect(onSelectModel).toHaveBeenLastCalledWith(undefined);
  });
});
