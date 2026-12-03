import type { ReactNode } from "react";

/** クラシック風のタブ（見出しの列と、枠で囲んだ中身）。左右の矢印キーで切り替える。 */
export function Tabs<T extends string>(props: {
  value: T;
  onChange: (value: T) => void;
  tabs: Array<{ id: T; label: string }>;
  children: ReactNode;
}) {
  const index = props.tabs.findIndex((t) => t.id === props.value);
  const move = (delta: number) => {
    const next = props.tabs[(index + delta + props.tabs.length) % props.tabs.length];
    props.onChange(next.id);
  };
  return (
    <div className="tabs">
      <div
        className="tab-row"
        role="tablist"
        onKeyDown={(e) => {
          if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
            e.preventDefault();
            move(e.key === "ArrowRight" ? 1 : -1);
          }
        }}
      >
        {props.tabs.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            aria-selected={t.id === props.value}
            tabIndex={t.id === props.value ? 0 : -1}
            className={t.id === props.value ? "tab on" : "tab"}
            onClick={() => props.onChange(t.id)}
          >
            {t.label}
          </button>
        ))}
      </div>
      <div className="tab-panel" role="tabpanel">
        {props.children}
      </div>
    </div>
  );
}
