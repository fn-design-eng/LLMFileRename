import { describe, expect, it } from "vitest";
import { dirOf, findDuplicates, isReservedName, issuesFor, validateName } from "./filename";

describe("validateName", () => {
  it("正常な名前は問題なし", () => {
    expect(validateName("20240101_請求書.pdf")).toEqual([]);
  });
  it("空を検出", () => {
    expect(validateName("  ")).toEqual([{ kind: "empty" }]);
  });
  it("禁止文字を全て列挙", () => {
    const r = validateName('a\\b/c:d*e?f"g<h>i|j.txt');
    expect(r).toEqual([
      { kind: "forbiddenChars", chars: ["\\", "/", ":", "*", "?", '"', "<", ">", "|"] },
    ]);
  });
  it("末尾のドットと空白", () => {
    expect(validateName("abc.")).toContainEqual({ kind: "trailing" });
    expect(validateName("abc ")).toContainEqual({ kind: "trailing" });
  });
  it("制御文字", () => {
    expect(validateName("a\tb")).toContainEqual({ kind: "controlChars" });
  });
  it("予約名", () => {
    expect(isReservedName("con")).toBe(true);
    expect(isReservedName("COM1.txt")).toBe(true);
    expect(isReservedName("LPT9")).toBe(true);
    expect(isReservedName("COM0")).toBe(false);
    expect(isReservedName("console.txt")).toBe(false);
    expect(validateName("NUL.pdf")).toContainEqual({ kind: "reserved", name: "NUL" });
  });
  it("長すぎる名前", () => {
    expect(validateName("a".repeat(256))).toContainEqual({ kind: "tooLong", length: 256 });
  });
});

describe("findDuplicates", () => {
  it("同じフォルダの同名（大文字小文字無視）を検出", () => {
    const d = findDuplicates([
      { id: "1", path: "D:\\x\\a.txt", newName: "Same.txt" },
      { id: "2", path: "d:\\x\\b.txt", newName: "same.TXT" },
      { id: "3", path: "D:\\y\\c.txt", newName: "same.txt" },
    ]);
    expect([...d].sort()).toEqual(["1", "2"]);
  });
  it("空の名前は重複扱いしない", () => {
    const d = findDuplicates([
      { id: "1", path: "D:\\x\\a.txt", newName: "" },
      { id: "2", path: "D:\\x\\b.txt", newName: "" },
    ]);
    expect(d.size).toBe(0);
  });
});

describe("issuesFor / dirOf", () => {
  it("重複を問題に加える", () => {
    expect(issuesFor("a.txt", "1", new Set(["1"]))).toEqual([{ kind: "duplicate" }]);
  });
  it("フォルダ部分を取り出す", () => {
    expect(dirOf("D:\\x\\a.txt")).toBe("D:\\x");
    expect(dirOf("a.txt")).toBe("");
  });
});
