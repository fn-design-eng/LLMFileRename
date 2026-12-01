// Windows のファイル名検証（画面側の警告用。最終的な整形は Rust 側が行う）

export const FORBIDDEN_CHARS = ["\\", "/", ":", "*", "?", '"', "<", ">", "|"];
const RESERVED = /^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$/i;

export type NameIssue =
  | { kind: "empty" }
  | { kind: "forbiddenChars"; chars: string[] }
  | { kind: "controlChars" }
  | { kind: "trailing" }
  | { kind: "reserved"; name: string }
  | { kind: "tooLong"; length: number }
  | { kind: "duplicate" };

/** 最初のドットより前が予約名か。Windows は "CON.txt" も予約扱い。 */
export function isReservedName(name: string): boolean {
  const base = name.split(".")[0].replace(/ +$/, "");
  return RESERVED.test(base);
}

/** 1 つのファイル名（拡張子込み）を検証する。重複は findDuplicates で別に調べる。 */
export function validateName(name: string): NameIssue[] {
  if (name.trim() === "") return [{ kind: "empty" }];
  const issues: NameIssue[] = [];
  const found = FORBIDDEN_CHARS.filter((c) => name.includes(c));
  if (found.length > 0) issues.push({ kind: "forbiddenChars", chars: found });
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f]/.test(name)) issues.push({ kind: "controlChars" });
  if (/[. ]$/.test(name)) issues.push({ kind: "trailing" });
  if (isReservedName(name)) issues.push({ kind: "reserved", name: name.split(".")[0] });
  if (name.length > 255) issues.push({ kind: "tooLong", length: name.length });
  return issues;
}

export function describeIssue(issue: NameIssue): string {
  switch (issue.kind) {
    case "empty":
      return "名前が空です";
    case "forbiddenChars":
      return `使えない文字があります: ${issue.chars.join(" ")}`;
    case "controlChars":
      return "制御文字は使えません";
    case "trailing":
      return "末尾にドットまたは空白は使えません";
    case "reserved":
      return `Windows の予約名（${issue.name}）は使えません`;
    case "tooLong":
      return `名前が長すぎます（${issue.length} 文字、上限 255）`;
    case "duplicate":
      return "同じフォルダ内に同じ名前があります";
  }
}

/** パスのフォルダ部分（区切りは \ と / の両方を許す）。 */
export function dirOf(path: string): string {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i < 0 ? "" : path.slice(0, i);
}

export interface RenameItem {
  id: string;
  path: string;
  newName: string;
}

/** 同じフォルダ内で新しい名前が重複している項目の id（大文字小文字は区別しない）。 */
export function findDuplicates(items: RenameItem[]): Set<string> {
  const groups = new Map<string, string[]>();
  for (const it of items) {
    if (it.newName.trim() === "") continue;
    const key = `${dirOf(it.path).toLowerCase()}\u0000${it.newName.toLowerCase()}`;
    const g = groups.get(key);
    if (g) g.push(it.id);
    else groups.set(key, [it.id]);
  }
  const dup = new Set<string>();
  for (const ids of groups.values()) {
    if (ids.length > 1) ids.forEach((i) => dup.add(i));
  }
  return dup;
}

/** 名前の検証結果に重複を加える。 */
export function issuesFor(name: string, id: string, duplicates: Set<string>): NameIssue[] {
  const issues = validateName(name);
  if (duplicates.has(id)) issues.push({ kind: "duplicate" });
  return issues;
}
