// Bedrock のトークン使用量と概算料金の表示用の純関数（画面から独立させてテストできるようにする）

import type { TokenUsage } from "./types";

/** 1 回の命名案作成（実行）の合計 */
export interface RunUsage {
  calls: number;
  inputTokens: number;
  outputTokens: number;
  /** 単価が分かるモデルの概算ドル額の合計 */
  usd: number;
  /** 単価が分からないモデルの使用が 1 件でもあったか */
  unpriced: boolean;
}

export const EMPTY_RUN_USAGE: RunUsage = { calls: 0, inputTokens: 0, outputTokens: 0, usd: 0, unpriced: false };

/** 1 ファイル分の使用量を合計に足す。 */
export function addUsage(total: RunUsage, u: TokenUsage): RunUsage {
  return {
    calls: total.calls + u.calls,
    inputTokens: total.inputTokens + u.inputTokens,
    outputTokens: total.outputTokens + u.outputTokens,
    usd: total.usd + (u.usd ?? 0),
    unpriced: total.unpriced || u.usd === null,
  };
}

/** トークン数を桁区切りで表す。 */
export function formatTokens(n: number): string {
  return Math.round(n).toLocaleString("en-US");
}

/** 円: 100 円未満は小数 2 桁、それ以上は整数（桁区切り）。 */
export function formatYen(yen: number): string {
  if (yen < 100) return `¥${yen.toFixed(2)}`;
  return `¥${Math.round(yen).toLocaleString("en-US")}`;
}

/** ドル: 1 ドル未満は小数 4 桁、それ以上は 2 桁。 */
export function formatUsd(usd: number): string {
  return usd < 1 ? `$${usd.toFixed(4)}` : `$${usd.toFixed(2)}`;
}

/** 「約 ¥1.23・$0.0077」の形。 */
export function formatCost(usd: number, usdJpy: number): string {
  return `約 ${formatYen(usd * usdJpy)}・${formatUsd(usd)}`;
}

/** 詳細ペインの 1 行（ファイルごとの使用量）。 */
export function usageLine(u: TokenUsage, usdJpy: number): string {
  const base = `入力 ${formatTokens(u.inputTokens)} / 出力 ${formatTokens(u.outputTokens)}`;
  return u.usd === null ? `${base}（単価未設定）` : `${base}（${formatCost(u.usd, usdJpy)}）`;
}

/** ステータスバーの合計表示。金額は単価が分かるモデルの分だけ。 */
export function runTotalText(t: RunUsage, usdJpy: number): string {
  const base = `Bedrock: 入力 ${formatTokens(t.inputTokens)} / 出力 ${formatTokens(t.outputTokens)} トークン`;
  const cost = t.usd > 0 || !t.unpriced ? ` ${formatCost(t.usd, usdJpy)}` : "";
  return `${base}${cost}${t.unpriced ? "（単価未設定のモデルあり）" : ""}`;
}
