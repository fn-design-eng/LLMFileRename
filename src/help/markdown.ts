// ヘルプの本文（docs/help/*.md）を HTML にする。使える書き方は決めた分だけ（README の「ヘルプの書き方」）:
//   # 題名 / ## 見出し / ### 小見出し、段落、「- 」「1. 」の箇条書き（1 段だけ）、表、「> 」の注記、
//   **太字**、`コード`、ほかのページへのリンク [文字](topic:ページ名)、版ごとの段落（::: standard / ::: business / :::）。
// 本文はアプリに同梱したものだけだが、念のため HTML はすべてエスケープする（生の HTML は書けない）。

export type Edition = "standard" | "business";

/** 版に合わない「::: standard」「::: business」の段落を取り除く。 */
export function filterEdition(text: string, edition: Edition): string[] {
  const out: string[] = [];
  let block: Edition | null = null;
  for (const raw of text.replace(/\r\n?/g, "\n").split("\n")) {
    const line = raw.trimEnd();
    const start = /^:::\s*(standard|business)$/.exec(line.trim());
    if (start && block === null) {
      block = start[1] as Edition;
      continue;
    }
    if (line.trim() === ":::" && block !== null) {
      block = null;
      continue;
    }
    if (block === null || block === edition) out.push(line);
  }
  return out;
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** 行の中の書式（コード・太字・リンク）。 */
export function inline(text: string): string {
  const parts = text.split(/(`[^`]*`)/);
  return parts
    .map((part) => {
      if (part.length >= 2 && part.startsWith("`") && part.endsWith("`")) {
        return `<code>${escapeHtml(part.slice(1, -1))}</code>`;
      }
      let s = escapeHtml(part);
      s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
      // ほかのページへのリンクだけを有効にする（外部へのリンクは文字のまま）。
      s = s.replace(/\[([^\]]+)\]\(topic:([a-z0-9-]+)\)/g, '<a href="#" data-topic="$2">$1</a>');
      return s;
    })
    .join("");
}

function cells(line: string): string[] {
  return line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((c) => c.trim());
}

/** 本文の行を HTML にする。題名（最初の # 行）は返り値の title に分ける。 */
export function renderMarkdown(text: string, edition: Edition): { title: string; html: string } {
  const lines = filterEdition(text, edition);
  const html: string[] = [];
  let title = "";
  let para: string[] = [];
  let list: { tag: "ul" | "ol"; items: string[] } | null = null;
  let table: string[][] | null = null;
  let note: string[] | null = null;

  const flush = () => {
    if (para.length) html.push(`<p>${inline(para.join(""))}</p>`);
    para = [];
    if (list) html.push(`<${list.tag}>${list.items.map((i) => `<li>${inline(i)}</li>`).join("")}</${list.tag}>`);
    list = null;
    if (table) {
      const [head, ...body] = table;
      const row = (r: string[], tag: "th" | "td") => `<tr>${r.map((c) => `<${tag}>${inline(c)}</${tag}>`).join("")}</tr>`;
      html.push(`<table><thead>${row(head, "th")}</thead><tbody>${body.map((r) => row(r, "td")).join("")}</tbody></table>`);
    }
    table = null;
    if (note) html.push(`<div class="help-note">${note.map((n) => `<p>${inline(n)}</p>`).join("")}</div>`);
    note = null;
  };

  for (const line of lines) {
    const t = line.trim();
    if (t === "") {
      flush();
      continue;
    }
    const heading = /^(#{1,3})\s+(.*)$/.exec(t);
    if (heading) {
      flush();
      const level = heading[1].length;
      if (level === 1 && !title) title = heading[2];
      else html.push(`<h${level}>${inline(heading[2])}</h${level}>`);
      continue;
    }
    if (t.startsWith(">")) {
      if (!note) flush();
      note = note ?? [];
      note.push(t.replace(/^>\s?/, ""));
      continue;
    }
    if (t.startsWith("|")) {
      if (!table) flush();
      table = table ?? [];
      if (!/^\|?[\s:|-]+\|?$/.test(t)) table.push(cells(t));
      continue;
    }
    const ul = /^[-*]\s+(.*)$/.exec(t);
    const ol = /^\d+\.\s+(.*)$/.exec(t);
    if (ul || ol) {
      const tag = ul ? "ul" : "ol";
      if (!list || list.tag !== tag) flush();
      list = list ?? { tag, items: [] };
      list.items.push((ul ?? ol)![1]);
      continue;
    }
    if (list || table || note) flush();
    para.push(t);
  }
  flush();
  return { title, html: html.join("\n") };
}

/** 検索用の文字（書式の記号を除く）。 */
export function plainText(text: string, edition: Edition): string {
  return filterEdition(text, edition)
    .join("\n")
    .replace(/\[([^\]]+)\]\(topic:[a-z0-9-]+\)/g, "$1")
    .replace(/[#*`>|]/g, " ");
}
