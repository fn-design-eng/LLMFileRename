import { describe, expect, it } from "vitest";
import { EMPTY_RUN_USAGE, addUsage, costCell, formatTokens, formatUsd, formatYen, runTotalText, usageNote, usageRows } from "./usage";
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

describe("usageRows", () => {
  it("入力 / 出力と料金（キャッシュが 0 なら行ごと出さない）", () => {
    expect(usageRows(usage({ inputTokens: 25941, outputTokens: 154, usd: 0.0027 }), 160)).toEqual([
      ["入力 / 出力", "25,941 / 154"],
      ["料金（概算）", "約 ¥0.43・$0.0027"],
    ]);
  });
  it("キャッシュは 0 でない方だけ出し、API 換算なら見出しを変える", () => {
    const both = usageRows(usage({ cacheReadTokens: 12416, cacheWriteTokens: 3608, apiEquivalent: true }), 160);
    expect(both[1]).toEqual(["キャッシュ", "読込 12,416 / 作成 3,608"]);
    expect(both[2][0]).toBe("料金（API 換算）");
    expect(usageRows(usage({ cacheReadTokens: 5 }), 160)[1]).toEqual(["キャッシュ", "読込 5"]);
    expect(usageRows(usage({ cacheWriteTokens: 7 }), 160)[1]).toEqual(["キャッシュ", "作成 7"]);
  });
  it("単価未設定", () => {
    expect(usageRows(usage({ usd: null }), 160).at(-1)).toEqual(["料金（概算）", "単価未設定"]);
  });
});

describe("runTotalText（ステータスバー）", () => {
  it("API 換算は金額だけ", () => {
    const t = addUsage(EMPTY_RUN_USAGE, usage({ apiEquivalent: true, usd: 0.0996 }));
    expect(runTotalText(t, 160)).toBe("API 換算 約 ¥15.94");
  });
  it("Bedrock", () => {
    const t = addUsage(EMPTY_RUN_USAGE, usage({ usd: 0.075 }));
    expect(runTotalText(t, 160)).toBe("Bedrock 約 ¥12.00");
  });
  it("単価未設定が混じる", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ apiEquivalent: true, usd: 0.0996 }));
    t = addUsage(t, usage({ apiEquivalent: true, usd: null }));
    expect(runTotalText(t, 160)).toBe("API 換算 約 ¥15.94（未設定あり）");
  });
  it("すべて単価未設定", () => {
    const t = addUsage(EMPTY_RUN_USAGE, usage({ apiEquivalent: true, usd: null }));
    expect(runTotalText(t, 160)).toBe("API 換算 単価未設定");
  });
});

describe("costCell / usageNote（単価未設定の扱い）", () => {
  it("全部が未設定なら金額を出さず、一部なら印を付ける", () => {
    expect(costCell(0, 2, 2, 160)).toBe("単価未設定");
    expect(costCell(0.5, 1, 2, 160)).toBe("¥80.00（未設定あり）");
    expect(costCell(0.5, 0, 2, 160)).toBe("¥80.00");
  });
  it("注記は、未設定があれば小計と書き、全部なら金額を出さない", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ usd: 0.5, apiEquivalent: true }));
    t = addUsage(t, usage({ usd: null, apiEquivalent: true }));
    expect(usageNote(t, 160)).toContain("単価が分かる分の小計 約 ¥80.00・$0.5000（単価未設定の 1 件を除く）");
    const none = addUsage(EMPTY_RUN_USAGE, usage({ usd: null }));
    expect(usageNote(none, 160)).toContain("単価未設定のため、金額は出せません。");
    expect(usageNote(none, 160)).not.toContain("¥");
  });
});

describe("usageNote", () => {
  it("API 換算と Bedrock で注記を変える", () => {
    const a = addUsage(EMPTY_RUN_USAGE, usage({ apiEquivalent: true, usd: 0.0996 }));
    expect(usageNote(a, 160)).toBe("合計 約 ¥15.94・$0.0996。API 換算は、同じ量を API で使った場合の参考額で、実際の請求ではありません。");
    const b = addUsage(EMPTY_RUN_USAGE, usage({ usd: 0.0996 }));
    expect(usageNote(b, 160)).toContain("概算で、実際の請求は AWS の価格と為替で決まります。");
  });
});

describe("addUsage", () => {
  it("合計に足す", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ calls: 2, inputTokens: 100, outputTokens: 10, cacheReadTokens: 50, usd: 0.5 }));
    t = addUsage(t, usage({ calls: 1, inputTokens: 50, outputTokens: 5, usd: 0.25 }));
    expect(t.calls).toBe(3);
    expect(t.files).toBe(2);
    expect(t.inputTokens).toBe(150);
    expect(t.outputTokens).toBe(15);
    expect(t.cacheReadTokens).toBe(50);
    expect(t.usd).toBe(0.75);
    expect(t.unpriced).toBe(false);
    expect(t.unpricedFiles).toBe(0);
  });
  it("モデル名ごとに集計する（a+b は 1 つの名前）", () => {
    let t = addUsage(EMPTY_RUN_USAGE, usage({ model: "opus", inputTokens: 100, usd: 0.5 }));
    t = addUsage(t, usage({ model: "opus+haiku", inputTokens: 10, usd: 0.1 }));
    t = addUsage(t, usage({ model: "opus", inputTokens: 200, usd: null }));
    expect([...t.byModel.keys()]).toEqual(["opus", "opus+haiku"]);
    const opus = t.byModel.get("opus");
    expect(opus).toMatchObject({ files: 2, inputTokens: 300, usd: 0.5, unpricedFiles: 1 });
    expect(t.byModel.get("opus+haiku")).toMatchObject({ files: 1, unpricedFiles: 0 });
    expect(t.unpricedFiles).toBe(1);
    expect(t.unpriced).toBe(true);
  });
  it("元の合計は変えない", () => {
    addUsage(EMPTY_RUN_USAGE, usage());
    expect(EMPTY_RUN_USAGE.calls).toBe(0);
    expect(EMPTY_RUN_USAGE.byModel.size).toBe(0);
  });
});
