import type { Provider } from "../types";

export const PROVIDER_LABELS: Record<Provider, string> = {
  claudeSubscription: "Claude（サブスクリプション）",
  claudeBedrock: "Claude（Amazon Bedrock）",
  chatGptSubscription: "ChatGPT（サブスクリプション）",
};

/** ファイルのフルパスからファイル名を取り出す。 */
export function baseName(path: string): string {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i < 0 ? path : path.slice(i + 1);
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export function formatDateTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("ja-JP");
}

export function newId(): string {
  try {
    return crypto.randomUUID();
  } catch {
    return `p-${Date.now()}-${Math.random().toString(16).slice(2)}`;
  }
}

/** そのモデルで選べる推論強度。モデル未選択・一覧未取得なら空（「既定」のみ）。 */
export function effortsFor(catalog: { models: { id: string; efforts: string[] }[] } | null, model: string | null): string[] {
  if (!model || !catalog) return [];
  return catalog.models.find((m) => m.id === model)?.efforts ?? [];
}
