// トークン使用量と概算料金（Bedrock の概算・サブスクの API 換算）の表示用の純関数（画面から独立させてテストできるようにする）

import type { Provider, TokenUsage } from "./types";

/** モデル名ごとの集計（1 ファイルで複数のモデルを使うと、名前が「a+b」の形で届く。そのまま 1 件として数える） */
export interface ModelUsage {
  model: string;
  /** ファイル数 */
  files: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  usd: number;
  /** 単価が分からないファイルの数 */
  unpricedFiles: number;
}

/** 1 回の命名案作成（実行）の合計 */
export interface RunUsage {
  calls: number;
  /** 使用量を報告したファイル数 */
  files: number;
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
  /** 単価が分からないファイルの数 */
  unpricedFiles: number;
  /** モデル名ごとの集計（登場順） */
  byModel: Map<string, ModelUsage>;
  /** 今回の実行に使った接続先（実行の開始時に決める。途中で設定を変えても変わらない） */
  provider: Provider | null;
}

export const EMPTY_RUN_USAGE: RunUsage = {
  calls: 0,
  files: 0,
  inputTokens: 0,
  outputTokens: 0,
  cacheReadTokens: 0,
  cacheWriteTokens: 0,
  apiEquivalent: false,
  usd: 0,
  unpriced: false,
  unpricedFiles: 0,
  byModel: new Map(),
  provider: null,
};

/** 1 ファイル分の使用量を合計に足す（元の合計は変えない）。 */
export function addUsage(total: RunUsage, u: TokenUsage): RunUsage {
  const unpriced = u.usd === null;
  const prev = total.byModel.get(u.model);
  const row: ModelUsage = {
    model: u.model,
    files: (prev?.files ?? 0) + 1,
    inputTokens: (prev?.inputTokens ?? 0) + u.inputTokens,
    outputTokens: (prev?.outputTokens ?? 0) + u.outputTokens,
    cacheReadTokens: (prev?.cacheReadTokens ?? 0) + u.cacheReadTokens,
    cacheWriteTokens: (prev?.cacheWriteTokens ?? 0) + u.cacheWriteTokens,
    usd: (prev?.usd ?? 0) + (u.usd ?? 0),
    unpricedFiles: (prev?.unpricedFiles ?? 0) + (unpriced ? 1 : 0),
  };
  const byModel = new Map(total.byModel);
  byModel.set(u.model, row);
  return {
    calls: total.calls + u.calls,
    files: total.files + 1,
    inputTokens: total.inputTokens + u.inputTokens,
    outputTokens: total.outputTokens + u.outputTokens,
    cacheReadTokens: total.cacheReadTokens + u.cacheReadTokens,
    cacheWriteTokens: total.cacheWriteTokens + u.cacheWriteTokens,
    apiEquivalent: total.apiEquivalent || u.apiEquivalent,
    usd: total.usd + (u.usd ?? 0),
    unpriced: total.unpriced || unpriced,
    unpricedFiles: total.unpricedFiles + (unpriced ? 1 : 0),
    byModel,
    provider: total.provider,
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

/** 詳細ペインの使用量の行（見出しと値）。キャッシュは 0 のものを出さない。 */
export function usageRows(u: TokenUsage, usdJpy: number): Array<[string, string]> {
  const rows: Array<[string, string]> = [["入力 / 出力", `${formatTokens(u.inputTokens)} / ${formatTokens(u.outputTokens)}`]];
  const cache: string[] = [];
  if (u.cacheReadTokens > 0) cache.push(`読込 ${formatTokens(u.cacheReadTokens)}`);
  if (u.cacheWriteTokens > 0) cache.push(`作成 ${formatTokens(u.cacheWriteTokens)}`);
  if (cache.length > 0) rows.push(["キャッシュ", cache.join(" / ")]);
  rows.push([
    u.apiEquivalent ? "料金（API 換算）" : "料金（概算）",
    u.usd === null ? "単価未設定" : `約 ${formatYen(u.usd * usdJpy)}・${formatUsd(u.usd)}`,
  ]);
  return rows;
}

/** ステータスバーの合計表示（金額だけ）。金額は単価が分かるモデルの分だけ。 */
export function runTotalText(t: RunUsage, usdJpy: number): string {
  const label = t.apiEquivalent ? "API 換算" : "Bedrock";
  if (t.files > 0 && t.unpricedFiles >= t.files) return `${label} 単価未設定`;
  return `${label} 約 ${formatYen(t.usd * usdJpy)}${t.unpriced ? "（未設定あり）" : ""}`;
}

/** 内訳ダイアログの金額の欄（モデルの行・合計の行で共通）。全部が単価未設定なら金額を出さず、
 * 一部だけ未設定なら分かる分の金額に「（未設定あり）」を付ける。 */
export function costCell(usd: number, unpricedFiles: number, files: number, usdJpy: number): string {
  if (files > 0 && unpricedFiles >= files) return "単価未設定";
  return `${formatYen(usd * usdJpy)}${unpricedFiles > 0 ? "（未設定あり）" : ""}`;
}

/** 内訳ダイアログの表の下の注記。単価未設定のファイルがあるときは、合計ではなく分かる分の小計と書く。 */
export function usageNote(t: RunUsage, usdJpy: number): string {
  const money = `約 ${formatYen(t.usd * usdJpy)}・${formatUsd(t.usd)}`;
  const total =
    t.files > 0 && t.unpricedFiles >= t.files
      ? "単価未設定のため、金額は出せません。"
      : t.unpricedFiles > 0
        ? `単価が分かる分の小計 ${money}（単価未設定の ${t.unpricedFiles} 件を除く）。`
        : `合計 ${money}。`;
  return t.apiEquivalent
    ? `${total}API 換算は、同じ量を API で使った場合の参考額で、実際の請求ではありません。`
    : `${total}概算で、実際の請求は AWS の価格と為替で決まります。`;
}
