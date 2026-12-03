import { describe, expect, it } from "vitest";
import { PAGES, TOC, searchPages } from "./pages";

describe("ヘルプのページ", () => {
  it("目次のページがすべてそろい、題名がある", () => {
    const ids = TOC.flatMap((s) => s.topics.map((p) => p.id));
    expect(ids).toEqual(["index", "screen", "basics", "rules", "files", "history", "connect", "usage", "keys", "safety", "trouble"]);
    for (const p of PAGES.values()) expect(p.title).not.toBe(p.id);
  });

  it("ページ内のリンク先がすべてある", () => {
    for (const p of PAGES.values()) {
      for (const m of p.html.matchAll(/data-topic="([a-z0-9-]+)"/g)) {
        expect(PAGES.has(m[1]), `${p.id} → ${m[1]}`).toBe(true);
      }
    }
  });

  it("通常版（テストの版）にはもう一方の版の段落が入らない", () => {
    for (const p of PAGES.values()) {
      expect(p.html).not.toContain(":::");
      expect(p.html).not.toContain("aws sso login");
    }
  });

  it("検索は、すべての語を含むページを返す", () => {
    expect(searchPages("").length).toBe(0);
    expect(searchPages("履歴").map((p) => p.id)).toContain("history");
  });
});
