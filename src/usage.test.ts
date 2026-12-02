import { describe, expect, it } from "vitest";
import { EMPTY_RUN_USAGE, addUsage, formatTokens, formatUsd, formatYen, runTotalText, usageLine } from "./usage";
import type { TokenUsage } from "./types";

function usage(over: Partial<TokenUsage> = {}): TokenUsage {
  return { model: "m", calls: 1, inputTokens: 1000, outputTokens: 100, cacheWriteTokens: 0, cacheReadTokens: 0, usd: 0.01, apiEquivalent: false, ...over };
}

describe("formatTokens", () => {
  it("桁区切りにする", () => {
    expect(formatTokens(0)).toBe("0");
    expect(formatTokens(12345)).toBe("12,345");
    expect(formatTokens(1234567)).toBe("1,234,567");
  });
});

describe("formatYen / formatUsd", () => {
  it("100 円未満は小数 2 桁、以上は整数", () => {
    expect(formatYen(1.2345)).toBe("¥1.23");
    expect(formatYen(99.994)).toBe("¥99.99");
    expect(formatYen(100)).toBe("¥100");
    expect(formatYen(1234.5)).toBe("¥1,235");
  });
  it("1 ドル未満は小数 4 桁、以上は 2 桁", () => {
    expect(formatUsd(0.0077)).toBe("$0.0077");
    expect(formatUsd(0.99999)).toBe("$1.0000");
    expect(formatUsd(1)).toBe("$1.00");
    expect(formatUsd(12.345)).toBe("$12.35");
  });
});

describe("usageLine", () => {
  it("金額つき", () => {
    expect(usageLine(usage({ inputTokens: 12345, outputTokens: 678, usd: 0.0077 }), 160)).toBe(
      "入力 12,345 / 出力 678（約 ¥1.23・$0.0077）",
    );
  });
  it("単価未設定", () => {
    expect(usageLine(usage({ inputTokens: 12345, outputTokens: 678, usd: null }), 160)).toBe(
      "入力 12,345 / 出力 678（単価未設定）",
    );
  });
});

describe("キャッシュと API 換算", () => {
  it("usageLine はキャッシュを付け、API 換算の金額に印を付ける", () => {
    const u = usage({ inputTokens: 100, outputTokens: 10, cacheReadTokens: 2000, cacheWriteTokens: 300, usd: 0.0077, apiEquivalent: true });
    expect(usageLine(u, 160)).toBe("入力 100 / 出力 10 / キャッシュ読込 2,000 / キャッシュ作成 300（API 換算 約 ¥1.23・$0.0077）");
  });
  it("キャッシュが 0 なら出さない", () => {
    expect(usageLine(usage({ inputTokens: 5, outputTokens: 1, usd: 0.0077 }), 160)).not.toContain("キャッシュ");
  });
  it("runTotalText は API 換算なら見出しを変える", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ cacheReadTokens: 50, apiEquivalent: true, usd: 0.5 }));
    t = addUsage(t, usage({ cacheReadTokens: 50, apiEquivalent: true, usd: 0.25 }));
    expect(t.cacheReadTokens).toBe(100);
    expect(runTotalText(t, 160)).toBe("API 換算: 入力 2,000 / 出力 200 / キャッシュ読込 100 トークン 約 ¥120・$0.7500");
  });
});

describe("addUsage / runTotalText", () => {
  it("合計に足す", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ calls: 2, inputTokens: 100, outputTokens: 10, usd: 0.5 }));
    t = addUsage(t, usage({ calls: 1, inputTokens: 50, outputTokens: 5, usd: 0.25 }));
    expect(t).toEqual({
      calls: 3,
      inputTokens: 150,
      outputTokens: 15,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      apiEquivalent: false,
      usd: 0.75,
      unpriced: false,
    });
    expect(runTotalText(t, 160)).toBe("Bedrock: 入力 150 / 出力 15 トークン 約 ¥120・$0.7500");
  });
  it("単価不明は金額に足さず、印を付ける", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ usd: 0.5 }));
    t = addUsage(t, usage({ usd: null }));
    expect(t.usd).toBe(0.5);
    expect(t.unpriced).toBe(true);
    expect(runTotalText(t, 160)).toContain("（単価未設定のモデルあり）");
  });
  it("すべて単価不明なら金額は出さない", () => {
    const t = addUsage(EMPTY_RUN_USAGE, usage({ usd: null }));
    expect(runTotalText(t, 160)).toBe("Bedrock: 入力 1,000 / 出力 100 トークン（単価未設定のモデルあり）");
  });
  it("元の合計は変えない", () => {
    addUsage(EMPTY_RUN_USAGE, usage());
    expect(EMPTY_RUN_USAGE.calls).toBe(0);
  });
});
