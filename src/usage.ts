// トークン使用量と概算料金（Bedrock の概算・サブスクの API 換算）の表示用の純関数（画面から独立させてテストできるようにする）

import type { TokenUsage } from "./types";

/** 1 回の命名案作成（実行）の合計 */
export interface RunUsage {
  calls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  /** サブスクの API 換算が 1 件でもあったか（実際の請求ではない） */
  apiEquivalent: boolean;
  /** 単価が分かるモデルの概算ドル額の合計 */
  usd: number;
  /** 単価が分からないモデルの使用が 1 件でもあったか */
  unpriced: boolean;
}

export const EMPTY_RUN_USAGE: RunUsage = { calls: 0, inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0, apiEquivalent: false, usd: 0, unpriced: false };

/** 1 ファイル分の使用量を合計に足す。 */
export function addUsage(total: RunUsage, u: TokenUsage): RunUsage {
  return {
    calls: total.calls + u.calls,
    inputTokens: total.inputTokens + u.inputTokens,
    outputTokens: total.outputTokens + u.outputTokens,
    cacheReadTokens: total.cacheReadTokens + u.cacheReadTokens,
    cacheWriteTokens: total.cacheWriteTokens + u.cacheWriteTokens,
    apiEquivalent: total.apiEquivalent || u.apiEquivalent,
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

/** 「約 ¥1.23・$0.0077」の形（API 換算のときは先頭に「API 換算 」を付ける）。 */
export function formatCost(usd: number, usdJpy: number, apiEquivalent = false): string {
  return `${apiEquivalent ? "API 換算 " : ""}約 ${formatYen(usd * usdJpy)}・${formatUsd(usd)}`;
}

/** 「入力 X / 出力 Y」にキャッシュ読込・キャッシュ作成を付ける（0 のときは出さない）。 */
function tokensText(input: number, output: number, cacheRead: number, cacheWrite: number): string {
  let t = `入力 ${formatTokens(input)} / 出力 ${formatTokens(output)}`;
  if (cacheRead > 0) t += ` / キャッシュ読込 ${formatTokens(cacheRead)}`;
  if (cacheWrite > 0) t += ` / キャッシュ作成 ${formatTokens(cacheWrite)}`;
  return t;
}

/** 詳細ペインの 1 行（ファイルごとの使用量）。 */
export function usageLine(u: TokenUsage, usdJpy: number): string {
  const base = tokensText(u.inputTokens, u.outputTokens, u.cacheReadTokens, u.cacheWriteTokens);
  return u.usd === null ? `${base}（単価未設定）` : `${base}（${formatCost(u.usd, usdJpy, u.apiEquivalent)}）`;
}

/** ステータスバーの合計表示。金額は単価が分かるモデルの分だけ。 */
export function runTotalText(t: RunUsage, usdJpy: number): string {
  const label = t.apiEquivalent ? "API 換算" : "Bedrock";
  const base = `${label}: ${tokensText(t.inputTokens, t.outputTokens, t.cacheReadTokens, t.cacheWriteTokens)} トークン`;
  // 見出しに「API 換算」と付くので、金額には付けない
  const cost = t.usd > 0 || !t.unpriced ? ` ${formatCost(t.usd, usdJpy)}` : "";
  return `${base}${cost}${t.unpriced ? "（単価未設定のモデルあり）" : ""}`;
}
