// ヘルプのページ（docs/help/ の Markdown）と目次。共通のページ（common/）と、版ごとのページ
// （通常版は standard/、Business 版は business/）を合わせて使う。もう一方の版のページは画面に入れない。

import { BUSINESS } from "../edition";
import { plainText, renderMarkdown, type Edition } from "./markdown";

export const EDITION: Edition = BUSINESS ? "business" : "standard";

const common = import.meta.glob("../../docs/help/common/*.md", { query: "?help", import: "default", eager: true }) as Record<string, string>;
const own = (
  BUSINESS
    ? import.meta.glob("../../docs/help/business/*.md", { query: "?help", import: "default", eager: true })
    : import.meta.glob("../../docs/help/standard/*.md", { query: "?help", import: "default", eager: true })
) as Record<string, string>;

export interface HelpPage {
  id: string;
  title: string;
  html: string;
  /** 検索用（小文字にしたもの） */
  search: string;
}

function load(): Map<string, HelpPage> {
  const pages = new Map<string, HelpPage>();
  for (const [path, text] of Object.entries({ ...common, ...own })) {
    const id = path.replace(/^.*\//, "").replace(/\.md$/, "");
    const { title, html } = renderMarkdown(text, EDITION);
    pages.set(id, { id, title: title || id, html, search: `${title}\n${plainText(text, EDITION)}`.toLowerCase() });
  }
  return pages;
}

export const PAGES = load();

/** 目次（本の見出しと、中のページ）。無いページは出さない。 */
export const TOC: Array<{ title: string; topics: HelpPage[] }> = [
  { title: "はじめに", topics: ["index", "screen"] },
  { title: "使い方", topics: ["basics", "rules", "files", "history"] },
  { title: "設定", topics: ["connect", "usage"] },
  { title: "資料", topics: ["keys", "safety", "trouble"] },
]
  .map((s) => ({ title: s.title, topics: s.topics.map((id) => PAGES.get(id)).filter((p): p is HelpPage => !!p) }))
  .filter((s) => s.topics.length > 0);

export const HOME = "index";

/** 空白で区切った語を、すべて含むページ（目次の順）。 */
export function searchPages(query: string): HelpPage[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  return TOC.flatMap((s) => s.topics).filter((p) => words.every((w) => p.search.includes(w)));
}
