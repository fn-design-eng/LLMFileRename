import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";

export type MenuEntry =
  | { type: "sep"; id: string }
  | {
      type?: "item";
      id: string;
      label: string;
      shortcut?: string;
      disabled?: boolean;
      /** チェック付き（check）またはラジオ付き（radio）の項目 */
      checked?: boolean;
      radio?: boolean;
      onSelect: () => void;
    };

type ItemEntry = Extract<MenuEntry, { id: string; label: string }>;

export interface MenuDef {
  id: string;
  /** 「ファイル」のように括弧の前までの表示名 */
  label: string;
  /** アクセスキー（大文字 1 文字）。「ファイル(F)」の F に下線を付け、Alt+F で開く */
  key: string;
  items: MenuEntry[];
}

function isItem(e: MenuEntry): e is ItemEntry {
  return e.type !== "sep";
}

function enabledIndexes(items: MenuEntry[]): number[] {
  const r: number[] = [];
  items.forEach((e, i) => {
    if (isItem(e) && !e.disabled) r.push(i);
  });
  return r;
}

/** ドロップダウン本体。矢印・Home/End・Enter・Esc を扱う。 */
function MenuList(props: {
  items: MenuEntry[];
  label: string;
  onSelect: (item: ItemEntry) => void;
  /** Esc（restore=true で呼び出し元へフォーカスを戻す） */
  onClose: (restore: boolean) => void;
  onHorizontal?: (dir: -1 | 1) => void;
}) {
  const { items } = props;
  const uid = useId();
  const ref = useRef<HTMLUListElement>(null);
  const [active, setActive] = useState<number>(() => enabledIndexes(items)[0] ?? -1);

  useEffect(() => {
    ref.current?.focus({ preventScroll: true });
  }, []);

  const move = (dir: 1 | -1) => {
    const idx = enabledIndexes(items);
    if (idx.length === 0) return;
    const pos = idx.indexOf(active);
    const next = pos < 0 ? (dir === 1 ? 0 : idx.length - 1) : (pos + dir + idx.length) % idx.length;
    setActive(idx[next]);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const idx = enabledIndexes(items);
    switch (e.key) {
      case "ArrowDown":
        move(1);
        break;
      case "ArrowUp":
        move(-1);
        break;
      case "Home":
        if (idx.length) setActive(idx[0]);
        break;
      case "End":
        if (idx.length) setActive(idx[idx.length - 1]);
        break;
      case "ArrowLeft":
        if (!props.onHorizontal) return;
        props.onHorizontal(-1);
        break;
      case "ArrowRight":
        if (!props.onHorizontal) return;
        props.onHorizontal(1);
        break;
      case "Enter":
      case " ": {
        const it = items[active];
        if (it && isItem(it) && !it.disabled) props.onSelect(it);
        break;
      }
      case "Escape":
        props.onClose(true);
        break;
      case "Tab":
        props.onClose(true);
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  };

  return (
    <ul
      className="menu"
      role="menu"
      aria-label={props.label}
      tabIndex={-1}
      ref={ref}
      aria-activedescendant={active >= 0 ? `${uid}-${items[active].id}` : undefined}
      onKeyDown={onKeyDown}
    >
      {items.map((e, i) => {
        if (!isItem(e)) return <li key={e.id} className="menu-sep" role="separator" />;
        const role = e.radio ? "menuitemradio" : e.checked !== undefined ? "menuitemcheckbox" : "menuitem";
        return (
          <li
            key={e.id}
            id={`${uid}-${e.id}`}
            role={role}
            aria-checked={e.checked !== undefined ? e.checked : undefined}
            aria-disabled={e.disabled || undefined}
            className={`menu-item${i === active ? " active" : ""}${e.disabled ? " disabled" : ""}`}
            onMouseEnter={() => !e.disabled && setActive(i)}
            onMouseDown={(ev) => ev.preventDefault()}
            onClick={() => !e.disabled && props.onSelect(e)}
          >
            <span className="menu-mark" aria-hidden="true">
              {e.checked ? (e.radio ? "●" : "✓") : ""}
            </span>
            <span className="menu-label">{e.label}</span>
            <span className="menu-shortcut">{e.shortcut ?? ""}</span>
          </li>
        );
      })}
    </ul>
  );
}

/** メニューバー。Alt+アクセスキーで開き、← → で隣のメニューへ、Esc で閉じる。 */
export function MenuBar({ menus, suspended }: { menus: MenuDef[]; suspended: boolean }) {
  const [open, setOpen] = useState<number | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const btnRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const returnTo = useRef<HTMLElement | null>(null);

  const openRef = useRef<number | null>(null);
  const openMenu = useCallback((i: number) => {
    if (openRef.current === null) {
      const a = document.activeElement as HTMLElement | null;
      returnTo.current = a && !rootRef.current?.contains(a) ? a : null;
    }
    openRef.current = i;
    setOpen(i);
  }, []);

  const close = useCallback((restore: boolean) => {
    openRef.current = null;
    setOpen(null);
    if (restore) {
      const el = returnTo.current;
      if (el && document.contains(el)) el.focus();
    }
  }, []);

  // 別のダイアログが開いたらメニューを閉じる
  useEffect(() => {
    if (suspended) {
      openRef.current = null;
      setOpen(null);
    }
  }, [suspended]);

  // Alt+アクセスキー
  useEffect(() => {
    if (suspended) return;
    const onKey = (e: KeyboardEvent) => {
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      const i = menus.findIndex((m) => e.code === `Key${m.key}`);
      if (i < 0) return;
      e.preventDefault();
      openMenu(i);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menus, suspended, openMenu]);

  // メニューの外をクリックしたら閉じる
  useEffect(() => {
    if (open === null) return;
    const onDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) close(false);
    };
    const onBlur = () => close(false);
    document.addEventListener("mousedown", onDown, true);
    window.addEventListener("blur", onBlur);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [open, close]);

  const onBarKey = (e: React.KeyboardEvent, i: number) => {
    let handled = true;
    if (e.key === "ArrowRight") btnRefs.current[(i + 1) % menus.length]?.focus();
    else if (e.key === "ArrowLeft") btnRefs.current[(i - 1 + menus.length) % menus.length]?.focus();
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") openMenu(i);
    else if (e.key === "Escape") {
      const el = returnTo.current;
      if (el && document.contains(el)) el.focus();
      else (document.activeElement as HTMLElement | null)?.blur();
    } else handled = false;
    if (handled) e.preventDefault();
  };

  return (
    <div className="menubar" role="menubar" aria-label="メニュー" ref={rootRef}>
      {menus.map((m, i) => (
        <div className="mb-slot" key={m.id}>
          <button
            type="button"
            role="menuitem"
            aria-haspopup="menu"
            aria-expanded={open === i}
            className={`mb-btn${open === i ? " open" : ""}`}
            ref={(el) => {
              btnRefs.current[i] = el;
            }}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              if (open === i) close(true);
              else openMenu(i);
            }}
            onMouseEnter={() => open !== null && open !== i && openMenu(i)}
            onKeyDown={(e) => onBarKey(e, i)}
          >
            {m.label}(<u>{m.key}</u>)
          </button>
          {open === i && (
            <MenuList
              items={m.items}
              label={m.label}
              onClose={close}
              onHorizontal={(d) => {
                const n = (i + d + menus.length) % menus.length;
                openMenu(n);
              }}
              onSelect={(it) => {
                close(true);
                it.onSelect();
              }}
            />
          )}
        </div>
      ))}
    </div>
  );
}

/** 右クリックのコンテキストメニュー。 */
export function PopupMenu(props: {
  x: number;
  y: number;
  items: MenuEntry[];
  label: string;
  onClose: () => void;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const returnTo = useRef<HTMLElement | null>(document.activeElement as HTMLElement | null);
  const [pos, setPos] = useState({ x: props.x, y: props.y });
  const { onClose } = props;

  useLayoutEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    setPos({
      x: Math.max(0, Math.min(props.x, window.innerWidth - r.width - 2)),
      y: Math.max(0, Math.min(props.y, window.innerHeight - r.height - 2)),
    });
  }, [props.x, props.y]);

  const close = useCallback(
    (restore: boolean) => {
      onClose();
      if (restore) {
        const el = returnTo.current;
        if (el && document.contains(el)) el.focus();
      }
    },
    [onClose],
  );

  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) close(false);
    };
    const onOther = () => close(false);
    document.addEventListener("mousedown", onDown, true);
    window.addEventListener("blur", onOther);
    window.addEventListener("resize", onOther);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("blur", onOther);
      window.removeEventListener("resize", onOther);
    };
  }, [close]);

  return (
    <div className="popup" style={{ left: pos.x, top: pos.y }} ref={wrapRef} onContextMenu={(e) => e.preventDefault()}>
      <MenuList
        items={props.items}
        label={props.label}
        onClose={close}
        onSelect={(it) => {
          close(true);
          it.onSelect();
        }}
      />
    </div>
  );
}
