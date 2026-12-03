import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import iconUrl from "../assets/icon-16.png";
import { PopupMenu, type MenuEntry } from "./Menu";
import { PRODUCT_NAME } from "../edition";

function win() {
  try {
    return getCurrentWindow();
  } catch {
    return null;
  }
}

/** クラシック風のタイトルバー（OS 標準の枠は無効にしている）。ドラッグで移動、ダブルクリックで最大化。 */
export default function TitleBar({ ruleName }: { ruleName: string }) {
  const [maximized, setMaximized] = useState(false);
  const [active, setActive] = useState(true);
  const [sysMenu, setSysMenu] = useState<{ x: number; y: number } | null>(null);

  useEffect(() => {
    const w = win();
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const sync = () => {
      w?.isMaximized()
        .then((m) => !disposed && setMaximized(m))
        .catch(() => undefined);
    };
    sync();
    w?.onResized(sync)
      .then((u) => (disposed ? u() : (unlisten = u)))
      .catch(() => undefined);
    const onFocus = () => setActive(true);
    const onBlur = () => setActive(false);
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    return () => {
      disposed = true;
      unlisten?.();
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  const minimize = () => void win()?.minimize();
  const toggleMax = () => void win()?.toggleMaximize();
  const close = () => void win()?.close();

  const items: MenuEntry[] = [
    { id: "restore", label: "元のサイズに戻す(R)", disabled: !maximized, onSelect: toggleMax },
    { id: "min", label: "最小化(N)", onSelect: minimize },
    { id: "max", label: "最大化(X)", disabled: maximized, onSelect: toggleMax },
    { type: "sep", id: "s" },
    { id: "close", label: "閉じる(C)", shortcut: "Alt+F4", onSelect: close },
  ];

  return (
    // ドラッグ領域のダブルクリックによる最大化・元のサイズへの切り替えは Tauri が行う
    // （core:window:allow-internal-toggle-maximize）。
    <div className={`titlebar${active ? "" : " inactive"}`} data-tauri-drag-region>
      <button
        type="button"
        className="tt-icon"
        aria-label="システムメニュー"
        aria-haspopup="menu"
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setSysMenu({ x: r.left, y: r.bottom });
        }}
        onDoubleClick={(e) => {
          e.stopPropagation();
          close();
        }}
      >
        <img src={iconUrl} width={16} height={16} alt="" draggable={false} />
      </button>
      <span className="tt-text" data-tauri-drag-region>
        {PRODUCT_NAME}
        {ruleName ? ` - ${ruleName}` : ""}
      </span>
      <div className="tt-btns" onDoubleClick={(e) => e.stopPropagation()}>
        <button type="button" className="tt-btn" aria-label="最小化" title="最小化" tabIndex={-1} onMouseDown={(e) => e.preventDefault()} onClick={minimize}>
          <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true">
            <rect x="0" y="6" width="6" height="2" fill="#000" />
          </svg>
        </button>
        <button
          type="button"
          className="tt-btn"
          aria-label={maximized ? "元のサイズに戻す" : "最大化"}
          title={maximized ? "元のサイズに戻す" : "最大化"}
          tabIndex={-1}
          onMouseDown={(e) => e.preventDefault()}
          onClick={toggleMax}
        >
          {maximized ? (
            <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true" fill="none" stroke="#000">
              <path d="M2.5 2.5V.5h5v4h-2" strokeWidth="1" />
              <rect x="0.5" y="2.5" width="5" height="5" strokeWidth="1" />
              <path d="M0.5 3.5h5" strokeWidth="2" />
            </svg>
          ) : (
            <svg width="9" height="9" viewBox="0 0 9 9" aria-hidden="true" fill="none" stroke="#000">
              <rect x="0.5" y="0.5" width="8" height="8" strokeWidth="1" />
              <path d="M0.5 1.5h8" strokeWidth="2" />
            </svg>
          )}
        </button>
        <button type="button" className="tt-btn tt-close" aria-label="閉じる" title="閉じる" tabIndex={-1} onMouseDown={(e) => e.preventDefault()} onClick={close}>
          <svg width="8" height="7" viewBox="0 0 8 7" aria-hidden="true" stroke="#000" strokeWidth="1.6">
            <path d="M0.5 0.5l7 6M7.5 0.5l-7 6" />
          </svg>
        </button>
      </div>
      {sysMenu && <PopupMenu x={sysMenu.x} y={sysMenu.y} items={items} label="システムメニュー" onClose={() => setSysMenu(null)} />}
    </div>
  );
}
