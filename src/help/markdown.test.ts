import { describe, expect, it } from "vitest";
import { filterEdition, inline, plainText, renderMarkdown } from "./markdown";

describe("ヘルプの Markdown", () => {
  it("版ごとの段落を選ぶ", () => {
    const text = "共通\n::: standard\n通常版\n:::\n::: business\nBusiness 版\n:::\n終わり";
    expect(filterEdition(text, "standard")).toEqual(["共通", "通常版", "終わり"]);
    expect(filterEdition(text, "business")).toEqual(["共通", "Business 版", "終わり"]);
  });

  it("題名・見出し・段落・箇条書き・表・注記", () => {
    const md = [
      "# 題名",
      "",
      "## 見出し",
      "一行目",
      "二行目",
      "",
      "- a",
      "- b",
      "1. one",
      "",
      "| 列1 | 列2 |",
      "|---|---|",
      "| x | y |",
      "",
      "> 注意",
    ].join("\n");
    const { title, html } = renderMarkdown(md, "standard");
    expect(title).toBe("題名");
    expect(html).toContain("<h2>見出し</h2>");
    expect(html).toContain("<p>一行目二行目</p>");
    expect(html).toContain("<ul><li>a</li><li>b</li></ul><ol><li>one</li></ol>".replace("</ul><ol>", "</ul>\n<ol>"));
    expect(html).toContain("<thead><tr><th>列1</th><th>列2</th></tr></thead><tbody><tr><td>x</td><td>y</td></tr></tbody>");
    expect(html).toContain('<div class="help-note"><p>注意</p></div>');
  });

  it("書式とリンク。HTML はエスケープし、外部へのリンクは文字のまま", () => {
    expect(inline("**太字** と `<b>`")).toBe("<strong>太字</strong> と <code>&lt;b&gt;</code>");
    expect(inline("[基本](topic:basics)")).toBe('<a href="#" data-topic="basics">基本</a>');
    expect(inline("[外](https://example.com) <script>")).toBe("[外](https://example.com) &lt;script&gt;");
    expect(inline('[x](topic:a" onclick="b)')).not.toContain("onclick=\"b");
  });

  it("検索用の文字は書式の記号を除く", () => {
    expect(plainText("# 題\n[基本](topic:basics) の **使い方**", "standard")).toContain("基本 の   使い方");
  });
});
