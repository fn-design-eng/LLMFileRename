import { useEffect, useId, useRef, useState } from "react";

/** クラシックな編集可能コンボボックス（入力欄＋▼ボタン＋候補リスト）。自由入力もできる。 */
export default function ComboBox(props: {
  id: string;
  value: string;
  options: string[];
  onChange: (v: string) => void;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const rootRef = useRef<HTMLDivElement>(null);
  const listId = useId();

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown, true);
    return () => document.removeEventListener("mousedown", onDown, true);
  }, [open]);

  const openList = () => {
    setActive(Math.max(0, props.options.indexOf(props.value)));
    setOpen(true);
  };
  const choose = (v: string) => {
    props.onChange(v);
    setOpen(false);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) {
        openList();
        return;
      }
      const n = props.options.length;
      setActive((a) => (a + (e.key === "ArrowDown" ? 1 : -1) + n) % n);
    } else if (e.key === "Enter" && open) {
      e.preventDefault();
      e.stopPropagation();
      if (active >= 0) choose(props.options[active]);
      else setOpen(false);
    } else if (e.key === "Escape" && open) {
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
    }
  };

  return (
    <div className={`combo ${props.className ?? ""}`} ref={rootRef}>
      <input
        id={props.id}
        className="input combo-input"
        role="combobox"
        aria-expanded={open}
        aria-controls={listId}
        aria-autocomplete="none"
        aria-activedescendant={open && active >= 0 ? `${listId}-${active}` : undefined}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        onKeyDown={onKeyDown}
      />
      <button
        type="button"
        className="combo-btn"
        tabIndex={-1}
        aria-label="候補を表示"
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => (open ? setOpen(false) : openList())}
      >
        ▼
      </button>
      {open && (
        <ul className="combo-list" role="listbox" id={listId}>
          {props.options.map((o, i) => (
            <li
              key={o}
              id={`${listId}-${i}`}
              role="option"
              aria-selected={i === active}
              className={`combo-opt${i === active ? " active" : ""}`}
              onMouseEnter={() => setActive(i)}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(o)}
            >
              {o}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
