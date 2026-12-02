// 一覧の行モデルと、並べ替え・選択に関する純関数（画面から独立させてテストできるようにする）

import { dirOf } from "./filename";
import type { ExtractedContent, FileEntry, Proposal, TokenUsage } from "./types";

export type RowStatus =
  | "idle"
  | "queued"
  | "extracting"
  | "waiting"
  | "proposed"
  | "failed"
  | "cancelled"
  | "unsupported"
  | "done"
  | "error";

export interface Row {
  file: FileEntry;
  status: RowStatus;
  newName: string;
  /** リネーム対象としてチェックされているか */
  checked: boolean;
  proposal?: Proposal;
  content?: ExtractedContent;
  message?: string;
  /** Bedrock のトークン使用量（Bedrock 以外では無し） */
  usage?: TokenUsage | null;
}

export const STATUS_LABEL: Record<RowStatus, string> = {
  idle: "未処理",
  queued: "待機中",
  extracting: "読み取り中",
  waiting: "LLM 応答待ち",
  proposed: "命名案あり",
  failed: "失敗",
  cancelled: "中止",
  unsupported: "対象外",
  done: "リネーム済み",
  error: "リネーム失敗",
};

export const STATUS_ORDER: RowStatus[] = [
  "idle",
  "queued",
  "extracting",
  "waiting",
  "proposed",
  "failed",
  "cancelled",
  "unsupported",
  "done",
  "error",
];

export const KIND_LABEL: Record<string, string> = {
  pdf: "PDF",
  word: "Word",
  excel: "Excel",
  powerPoint: "PowerPoint",
  text: "テキスト",
  dxf: "DXF",
  dwg: "DWG",
  image: "画像",
  unsupported: "対応外",
};

export const BUSY: RowStatus[] = ["queued", "extracting", "waiting"];

/** 新しい名前を編集・リネーム対象にできる状態か。 */
export function isNameEditableStatus(s: RowStatus): boolean {
  return s === "proposed" || s === "error";
}

/** チェックを付けてリネーム対象にできる行か。 */
export function isSelectable(r: Row): boolean {
  return r.newName.trim() !== "" && isNameEditableStatus(r.status);
}

export type SortKey = "name" | "newName" | "status" | "confidence" | "kind" | "folder";
export type SortDir = "asc" | "desc";
export interface SortState {
  key: SortKey;
  dir: SortDir;
}

/** 見出しクリックで並べ替えを切り替える。同じ列なら昇順と降順の入れ替え、別の列なら昇順から。 */
export function nextSort(cur: SortState | null, key: SortKey): SortState {
  if (cur && cur.key === key) return { key, dir: cur.dir === "asc" ? "desc" : "asc" };
  return { key, dir: "asc" };
}

function compareText(a: string, b: string): number {
  return a.localeCompare(b, "ja", { numeric: true, sensitivity: "base" });
}

function compareBy(a: Row, b: Row, key: SortKey): number {
  switch (key) {
    case "name":
      return compareText(a.file.name, b.file.name);
    case "newName":
      return compareText(a.newName, b.newName);
    case "status":
      return STATUS_ORDER.indexOf(a.status) - STATUS_ORDER.indexOf(b.status);
    case "confidence":
      return (a.proposal?.confidence ?? -1) - (b.proposal?.confidence ?? -1);
    case "kind":
      return compareText(KIND_LABEL[a.file.kind] ?? a.file.kind, KIND_LABEL[b.file.kind] ?? b.file.kind);
    case "folder":
      return compareText(dirOf(a.file.path), dirOf(b.file.path));
  }
}

/** 並べ替えた新しい配列を返す（元の配列は変えない。同順位は元の並びを保つ）。 */
export function sortRows(rows: Row[], sort: SortState | null): Row[] {
  if (!sort) return rows;
  const sign = sort.dir === "asc" ? 1 : -1;
  return rows
    .map((r, i) => ({ r, i }))
    .sort((x, y) => compareBy(x.r, y.r, sort.key) * sign || x.i - y.i)
    .map((x) => x.r);
}

/** 表示順 order の中で a から b までの id（両端を含む）。a が無ければ b だけ。 */
export function rangeIds(order: string[], a: string | null, b: string): string[] {
  const i = a === null ? -1 : order.indexOf(a);
  const j = order.indexOf(b);
  if (j < 0) return [];
  if (i < 0) return [b];
  const [lo, hi] = i < j ? [i, j] : [j, i];
  return order.slice(lo, hi + 1);
}

export interface Selection {
  ids: Set<string>;
  /** Shift 選択の起点 */
  anchor: string | null;
  /** キーボードフォーカスのある行 */
  focus: string | null;
}

export const EMPTY_SELECTION: Selection = { ids: new Set(), anchor: null, focus: null };

/** 行のクリックによる選択の更新（Ctrl で追加/解除、Shift で範囲）。 */
export function clickSelect(
  sel: Selection,
  order: string[],
  id: string,
  mods: { ctrl: boolean; shift: boolean },
): Selection {
  if (mods.shift) {
    const range = rangeIds(order, sel.anchor ?? sel.focus, id);
    const ids = mods.ctrl ? new Set([...sel.ids, ...range]) : new Set(range);
    return { ids, anchor: sel.anchor ?? sel.focus ?? id, focus: id };
  }
  if (mods.ctrl) {
    const ids = new Set(sel.ids);
    if (ids.has(id)) ids.delete(id);
    else ids.add(id);
    return { ids, anchor: id, focus: id };
  }
  return { ids: new Set([id]), anchor: id, focus: id };
}

/** 矢印キーなどによるフォーカス移動（Shift で範囲を広げる）。 */
export function moveSelect(sel: Selection, order: string[], targetIndex: number, extend: boolean): Selection {
  if (order.length === 0) return sel;
  const idx = Math.max(0, Math.min(order.length - 1, targetIndex));
  const id = order[idx];
  if (extend) {
    const anchor = sel.anchor ?? sel.focus ?? id;
    return { ids: new Set(rangeIds(order, anchor, id)), anchor, focus: id };
  }
  return { ids: new Set([id]), anchor: id, focus: id };
}

export interface Counts {
  total: number;
  proposed: number;
  failed: number;
  busy: number;
}

export function countRows(rows: Row[]): Counts {
  const c: Counts = { total: rows.length, proposed: 0, failed: 0, busy: 0 };
  for (const r of rows) {
    if (r.status === "proposed") c.proposed++;
    else if (r.status === "failed") c.failed++;
    else if (BUSY.includes(r.status)) c.busy++;
  }
  return c;
}

/**
 * 取り直した情報で、行の id はそのままにファイルの情報を更新する。
 * 実体（fileKey）が違う場合は別のファイルに置き換わっているので取り込まない
 * （元の実体のまま残し、次の操作で置き換わりを検出させる）。
 */
export function withFresh(file: FileEntry, fresh: Map<string, FileEntry>): FileEntry {
  const f = fresh.get(file.path.toLowerCase());
  if (!f) return file;
  if (file.fileKey && f.fileKey !== file.fileKey) return file;
  return { ...f, id: file.id };
}
