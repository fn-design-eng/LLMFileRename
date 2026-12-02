import { describe, expect, it } from "vitest";
import {
  EMPTY_SELECTION,
  clickSelect,
  countRows,
  moveSelect,
  nextSort,
  rangeIds,
  sortRows,
  withFresh,
  type Row,
} from "./rows";

function row(id: string, name: string, over: Partial<Row> = {}): Row {
  return {
    file: { id, path: `D:\\x\\${name}`, name, extension: "pdf", kind: "pdf", size: 1, modified: null },
    status: "idle",
    newName: "",
    checked: false,
    ...over,
  };
}

describe("sortRows", () => {
  const rows = [row("1", "b.pdf"), row("2", "a.pdf"), row("3", "c.pdf")];
  it("昇順・降順に並べ替え、元の配列は変えない", () => {
    expect(sortRows(rows, { key: "name", dir: "asc" }).map((r) => r.file.id)).toEqual(["2", "1", "3"]);
    expect(sortRows(rows, { key: "name", dir: "desc" }).map((r) => r.file.id)).toEqual(["3", "1", "2"]);
    expect(rows.map((r) => r.file.id)).toEqual(["1", "2", "3"]);
  });
  it("指定なしなら元の並び", () => {
    expect(sortRows(rows, null)).toBe(rows);
  });
  it("数字を含む名前は自然順", () => {
    const r = [row("1", "f10.pdf"), row("2", "f2.pdf")];
    expect(sortRows(r, { key: "name", dir: "asc" }).map((x) => x.file.id)).toEqual(["2", "1"]);
  });
  it("状態は工程の順、同順位は元の順", () => {
    const r = [row("1", "a", { status: "failed" }), row("2", "b", { status: "idle" }), row("3", "c", { status: "idle" })];
    expect(sortRows(r, { key: "status", dir: "asc" }).map((x) => x.file.id)).toEqual(["2", "3", "1"]);
  });
});

describe("nextSort", () => {
  it("同じ列で昇順と降順を切り替える", () => {
    const a = nextSort(null, "name");
    expect(a).toEqual({ key: "name", dir: "asc" });
    expect(nextSort(a, "name").dir).toBe("desc");
    expect(nextSort(a, "kind")).toEqual({ key: "kind", dir: "asc" });
  });
});

describe("選択", () => {
  const order = ["a", "b", "c", "d"];
  it("rangeIds は逆向きでも両端を含む", () => {
    expect(rangeIds(order, "d", "b")).toEqual(["b", "c", "d"]);
    expect(rangeIds(order, null, "c")).toEqual(["c"]);
  });
  it("クリック・Ctrl・Shift", () => {
    let s = clickSelect(EMPTY_SELECTION, order, "b", { ctrl: false, shift: false });
    expect([...s.ids]).toEqual(["b"]);
    s = clickSelect(s, order, "d", { ctrl: true, shift: false });
    expect([...s.ids].sort()).toEqual(["b", "d"]);
    s = clickSelect(s, order, "b", { ctrl: true, shift: false });
    expect([...s.ids]).toEqual(["d"]);
    s = clickSelect(s, order, "a", { ctrl: false, shift: true });
    expect([...s.ids].sort()).toEqual(["a", "b"]);
  });
  it("矢印キーの移動は端で止まり、Shift で広げる", () => {
    let s = moveSelect(EMPTY_SELECTION, order, 0, false);
    s = moveSelect(s, order, 99, false);
    expect(s.focus).toBe("d");
    s = moveSelect(s, order, 1, true);
    expect([...s.ids].sort()).toEqual(["b", "c", "d"]);
  });
});

describe("countRows", () => {
  it("状態ごとに数える", () => {
    const c = countRows([
      row("1", "a", { status: "proposed" }),
      row("2", "b", { status: "failed" }),
      row("3", "c", { status: "waiting" }),
    ]);
    expect(c).toEqual({ total: 3, proposed: 1, failed: 1, busy: 1 });
  });
});

describe("withFresh", () => {
  const file = { id: "1", path: "D:\\x\\a.pdf", name: "a.pdf", extension: "pdf", kind: "pdf" as const, size: 1, modified: null, fileKey: "k1" };
  it("同じ実体なら取り直した情報で更新し、id は残す", () => {
    const fresh = new Map([["d:\\x\\a.pdf", { ...file, id: "9", size: 5 }]]);
    expect(withFresh(file, fresh)).toEqual({ ...file, size: 5 });
  });
  it("別の実体に置き換わっていたら取り込まない", () => {
    const fresh = new Map([["d:\\x\\a.pdf", { ...file, id: "9", size: 5, fileKey: "k2" }]]);
    expect(withFresh(file, fresh)).toBe(file);
  });
});
