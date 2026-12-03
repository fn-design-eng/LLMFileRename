import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { PRODUCT_NAME } from "../edition";
import { HOME, PAGES, TOC, searchPages, type HelpPage } from "../help/pages";
import { Icon } from "./Icon";
import { Tabs } from "./Tabs";
import TitleBar from "./TitleBar";

/** 本体から「このページを開いて」と届くイベント（ヘルプのウィンドウが既に開いているとき）。 */
export const HELP_TOPIC_EVENT = "help://topic";

type NavTab = "contents" | "search";

function pageOf(id: string | null): HelpPage {
  return (id && PAGES.get(id)) || PAGES.get(HOME) || Array.from(PAGES.values())[0];
}

/** ヘルプのウィンドウ（昔の Windows のヘルプ風: 左に目次・検索、右に本文、上に「隠す」「戻る」「進む」「ホーム」）。 */
export default function HelpApp(props: { topic: string | null }) {
  const [history, setHistory] = useState<{ stack: string[]; index: number }>(() => ({ stack: [pageOf(props.topic).id], index: 0 }));
  const [showNav, setShowNav] = useState(true);
  const [tab, setTab] = useState<NavTab>("contents");
  const [open, setOpen] = useState<Set<string>>(() => new Set(TOC.map((s) => s.title)));
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<HelpPage[] | null>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const page = pageOf(history.stack[history.index]);

  const go = useCallback((id: string) => {
    const target = pageOf(id).id;
    setHistory((h) => (h.stack[h.index] === target ? h : { stack: [...h.stack.slice(0, h.index + 1), target], index: h.index + 1 }));
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    listen<string | null>(HELP_TOPIC_EVENT, (e) => go(e.payload ?? HOME))
      .then((u) => (disposed ? u() : (unlisten = u)))
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [go]);

  useEffect(() => {
    contentRef.current?.scrollTo(0, 0);
    document.title = `${PRODUCT_NAME} ヘルプ - ${page.title}`;
  }, [page]);

  const back = () => setHistory((h) => ({ ...h, index: Math.max(0, h.index - 1) }));
  const forward = () => setHistory((h) => ({ ...h, index: Math.min(h.stack.length - 1, h.index + 1) }));

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey && e.key === "ArrowLeft") back();
      else if (e.altKey && e.key === "ArrowRight") forward();
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const onContentClick = (e: React.MouseEvent) => {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    const topic = a.getAttribute("data-topic");
    if (topic) go(topic);
  };

  const toggle = (title: string) =>
    setOpen((cur) => {
      const next = new Set(cur);
      if (next.has(title)) next.delete(title);
      else next.add(title);
      return next;
    });

  const tools: Array<{ id: string; label: string; icon: Parameters<typeof Icon>[0]["name"]; disabled?: boolean; onClick: () => void }> = [
    { id: "panes", label: showNav ? "隠す" : "表示", icon: "panes", onClick: () => setShowNav((v) => !v) },
    { id: "back", label: "戻る", icon: "back", disabled: history.index === 0, onClick: back },
    { id: "forward", label: "進む", icon: "forward", disabled: history.index >= history.stack.length - 1, onClick: forward },
    { id: "home", label: "ホーム", icon: "home", onClick: () => go(HOME) },
  ];

  return (
    <div className="app help-app">
      <TitleBar title={`${PRODUCT_NAME} ヘルプ`} />
      <div className="toolbar" role="toolbar" aria-label="ヘルプのツールバー">
        {tools.map((t) => (
          <button key={t.id} type="button" className="tb-btn" disabled={t.disabled} onMouseDown={(e) => e.preventDefault()} onClick={t.onClick}>
            <Icon name={t.icon} />
            <span className="tb-label">{t.label}</span>
          </button>
        ))}
      </div>
      <div className="help-body">
        {showNav && (
          <div className="help-nav">
            <Tabs<NavTab>
              value={tab}
              onChange={setTab}
              tabs={[
                { id: "contents", label: "目次" },
                { id: "search", label: "検索" },
              ]}
            >
              {tab === "contents" ? (
                <div className="sunken help-tree" role="tree" aria-label="目次">
                  {TOC.map((s) => {
                    const expanded = open.has(s.title);
                    return (
                      <div key={s.title} role="treeitem" aria-expanded={expanded}>
                        <button type="button" className="help-node" onClick={() => toggle(s.title)}>
                          <Icon name={expanded ? "bookOpen" : "book"} />
                          <span>{s.title}</span>
                        </button>
                        {expanded &&
                          s.topics.map((p) => (
                            <button
                              key={p.id}
                              type="button"
                              role="treeitem"
                              aria-selected={p.id === page.id}
                              className={p.id === page.id ? "help-node leaf selected" : "help-node leaf"}
                              onClick={() => go(p.id)}
                            >
                              <Icon name="page" />
                              <span>{p.title}</span>
                            </button>
                          ))}
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="help-search">
                  <label htmlFor="help-q">検索する語句:</label>
                  <div className="help-search-row">
                    <input
                      id="help-q"
                      className="input"
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") setResults(searchPages(query));
                      }}
                    />
                    <button type="button" className="btn small" onClick={() => setResults(searchPages(query))}>
                      検索
                    </button>
                  </div>
                  <div className="sunken help-tree" role="listbox" aria-label="検索の結果">
                    {results === null ? null : results.length === 0 ? (
                      <div className="help-empty">見つかりませんでした。</div>
                    ) : (
                      results.map((p) => (
                        <button
                          key={p.id}
                          type="button"
                          role="option"
                          aria-selected={p.id === page.id}
                          className={p.id === page.id ? "help-node selected" : "help-node"}
                          onClick={() => go(p.id)}
                        >
                          <Icon name="page" />
                          <span>{p.title}</span>
                        </button>
                      ))
                    )}
                  </div>
                </div>
              )}
            </Tabs>
          </div>
        )}
        <div className="sunken help-content" ref={contentRef} tabIndex={0} onClick={onContentClick}>
          <h1>{page.title}</h1>
          <div dangerouslySetInnerHTML={{ __html: page.html }} />
        </div>
      </div>
    </div>
  );
}
