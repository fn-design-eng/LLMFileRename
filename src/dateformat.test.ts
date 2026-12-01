import { describe, expect, it } from "vitest";
import { formatSample } from "./dateformat";

describe("formatSample", () => {
  it("各形式の見本を作る", () => {
    expect(formatSample("yyyyMMdd")).toBe("20260401");
    expect(formatSample("yyyy-MM-dd")).toBe("2026-04-01");
    expect(formatSample("yyyy年M月d日")).toBe("2026年4月1日");
    expect(formatSample("yyMMdd")).toBe("260401");
    expect(formatSample("yyyy.MM.dd", 2026, 12, 25)).toBe("2026.12.25");
  });
});
