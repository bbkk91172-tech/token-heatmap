import { describe, expect, it } from "vitest";
import {
  DEFAULT_CNY_RATE,
  USD_DISPLAY,
  fmtInt,
  formatHitRatePercent,
  formatMoney,
  formatMoneyTick,
  formatMoneyTitle,
  formatRelativeSyncTime,
  formatSuccessRatePercent,
  formatTokensCompact,
  formatTokensShortZh,
  parseTrendDate,
} from "@/components/usage/format";

describe("format utilities", () => {
  it("formats compact tokens with K/M/B above 10,000 and full integers below", () => {
    expect(formatTokensCompact(0)).toBe("0");
    expect(formatTokensCompact(9_850)).toBe("9,850");
    expect(formatTokensCompact(48_210)).toBe("48.2K");
    expect(formatTokensCompact(601_200_000)).toBe("601M");
    expect(formatTokensCompact(3_760_000_000)).toBe("3.76B");
    expect(formatTokensCompact(999_960)).toBe("1M");
    expect(formatTokensCompact(null)).toBe("—");
  });

  it("formats Chinese short counts in 万 / 亿", () => {
    expect(formatTokensShortZh(0)).toBe("0");
    expect(formatTokensShortZh(8_500)).toBe("8,500");
    expect(formatTokensShortZh(24_500)).toBe("2.5 万");
    expect(formatTokensShortZh(376_000_000)).toBe("3.76 亿");
  });

  it("formats CNY and USD currencies accurately with fallback and precision rules", () => {
    const cny = { currency: "CNY" as const, rate: DEFAULT_CNY_RATE };
    expect(formatMoney("10", 2, USD_DISPLAY)).toBe("$10.00");
    expect(formatMoney("10", 2, cny)).toBe("¥72.50");
    expect(formatMoney("1000", 2, cny)).toBe("¥7,250.00");
    expect(formatMoney("0.0005", 4, USD_DISPLAY)).toBe("$0.0005");
    // Very small non-zero amount in CNY retains 2 significant digits instead of rounding to ¥0.00
    expect(formatMoney("0.0001", 4, cny)).toBe("¥0.00073");
    expect(formatMoney(undefined, 2, cny)).toBe("—");

    expect(formatMoneyTick(1250, cny)).toBe("¥1,250");
    expect(formatMoneyTitle(10, 4, cny)).toContain("¥72.50");
    expect(formatMoneyTitle(10, 4, cny)).toContain("$10.0000");
  });

  it("formats cache hit rate and success rate percentages", () => {
    expect(formatHitRatePercent(0.9374)).toBe("93.7%");
    expect(formatHitRatePercent(0.9996)).toBe("100%");
    expect(formatHitRatePercent(0)).toBe("0.0%");
    expect(formatHitRatePercent(-0.2)).toBe("0.0%");
    expect(formatHitRatePercent(1.5)).toBe("100%");

    expect(formatSuccessRatePercent(99.5)).toBe("99.5%");
    expect(formatSuccessRatePercent(100)).toBe("100%");
  });

  it("formats relative sync time labels in Chinese", () => {
    const now = 1_750_000_000_000;
    expect(formatRelativeSyncTime(now - 10_000, now)).toBe("刚刚同步");
    expect(formatRelativeSyncTime(now - 5 * 60_000, now)).toBe("5 分钟前");
    expect(formatRelativeSyncTime(now - 3 * 3600_000, now)).toBe("3 小时前");
    expect(formatRelativeSyncTime(now - 2 * 86400_000, now)).toBe("2 天前");
  });

  it("formats integers and parses both RFC3339 and bare YYYY-MM-DD local dates", () => {
    expect(fmtInt(12345.9)).toBe("12,345");
    expect(fmtInt(NaN)).toBe("—");

    const bare = parseTrendDate("2026-04-17");
    expect(bare.getFullYear()).toBe(2026);
    expect(bare.getMonth()).toBe(3);
    expect(bare.getDate()).toBe(17);
    expect(bare.getHours()).toBe(0);

    const rfc = parseTrendDate("2026-04-17T08:00:00+08:00");
    expect(Number.isNaN(rfc.getTime())).toBe(false);
  });
});
