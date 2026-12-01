import { memo, useEffect, useMemo, useRef, useState } from "react";
import { describeIssue, dirOf, type NameIssue } from "../filename";
import {
  KIND_LABEL,
  STATUS_LABEL,
  clickSelect,
  isNameEditableStatus,
  isSelectable,
  moveSelect,
  nextSort,
  sortRows,
  type Row,
  type Selection,
  type SortKey,
  type SortState,
} from "../rows";
import { Icon } from "./Icon";

interface Col {
  id: string;
  label: string;
  width: number;
  sort?: SortKey;
  align?: "center";
}

const INITIAL_COLS: Col[] = [
  { id: "check", label: "", width: 28 },
  { id: "name", label: "元の名前", width: 230, sort: "name" },
  { id: "newName", label: "新しい名前", width: 290, sort: "newName" },
  { id: "status", label: "状態", width: 104, sort: "status" },
  { id: "confidence", label: "確度", width: 56, sort: "confidence", align: "center" },
  { id: "kind", label: "種類", width: 84, sort: "kind" },
  { id: "folder", label: "フォルダ", width: 320, sort: "folder" },
];

const MIN_COL = 40;

interface Props {
  rows: Row[];
  sel: Selection;
  setSel: (s: Selection) => void;
  editingId: string | null;
  setEditingId: (id: string | null) => void;
  issueMap: Map<string, NameIssue[]>;
  running: boolean;
  dragOver: boolean;
  canEdit: (id: string) => boolean;
  allChecked: boolean;
  selectableCount: number;
  onToggleAll: (checked: boolean) => void;
  onChecked: (id: string, checked: boolean) => void;
  onName: (id: string, name: string) => void;
  onContext: (x: number, y: number) => void;
  /** 行をダブルクリックしたとき（新しい名前の列を除く）にファイルを開く。 */
  onOpen: () => void;
}

export default function FileList(props: Props) {
  const { rows, sel, setSel, editingId, setEditingId } = props;
  const [cols, setCols] = useState<Col[]>(INITIAL_COLS);
  const [sort, setSort] = useState<SortState | null>(null);
  const gridRef = useRef<HTMLDivElement>(null);

  const sorted = useMemo(() => sortRows(rows, sort), [rows, sort]);
  const order = useMemo(() => sorted.map((r) => r.file.id), [sorted]);

  // フォーカス行が見える位置までスクロールする
  useEffect(() => {
    if (!sel.focus) return;
    document.getElementById(`lv-row-${sel.focus}`)?.scrollIntoView({ block: "nearest" });
  }, [sel.focus]);

  const template = cols
    .map((c, i) => (i === cols.length - 1 ? `minmax(${c.width}px, 1fr)` : `${c.width}px`))
    .join(" ");
  const minWidth = cols.reduce((n, c) => n + c.width, 0);

  // 境界のダブルクリック（列幅を中身に合わせる）を見分けるための前回の押下
  const lastGrip = useRef<{ index: number; time: number } | null>(null);

  /** 列の見出しと全行の中身が収まる幅にする（Windows のリストビューと同じ動き）。 */
  const fitColumn = (index: number) => {
    const grid = gridRef.current;
    if (!grid) return;
    const ctx = document.createElement("canvas").getContext("2d");
    if (!ctx) return;
    ctx.font = getComputedStyle(grid).font;
    const measure = (el: Element | null) => {
      if (!el) return 0;
      const icons = el.querySelectorAll(".cell-icon, .lv-sort").length;
      return ctx.measureText(el.textContent ?? "").width + icons * 19;
    };
    let w = measure(grid.querySelector(`.lv-head > :nth-child(${index + 1}) .lv-th-btn`)) + 14;
    grid.querySelectorAll(`.lv-row > :nth-child(${index + 1})`).forEach((cell) => {
      w = Math.max(w, measure(cell) + 14);
    });
    const width = Math.max(MIN_COL, Math.ceil(w));
    setCols((prev) => prev.map((c, i) => (i === index ? { ...c, width } : c)));
  };

  const startResize = (e: React.PointerEvent, index: number) => {
    e.preventDefault();
    e.stopPropagation();
    const now = e.timeStamp;
    const last = lastGrip.current;
    if (last && last.index === index && now - last.time < 500) {
      lastGrip.current = null;
      fitColumn(index);
      return;
    }
    lastGrip.current = { index, time: now };
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const startW = cols[index].width;
    const onMove = (ev: PointerEvent) => {
      const w = Math.max(MIN_COL, startW + ev.clientX - startX);
      setCols((prev) => prev.map((c, i) => (i === index ? { ...c, width: w } : c)));
    };
    const onUp = () => {
      target.removeEventListener("pointermove", onMove);
      target.removeEventListener("pointerup", onUp);
      target.removeEventListener("pointercancel", onUp);
    };
    target.addEventListener("pointermove", onMove);
    target.addEventListener("pointerup", onUp);
    target.addEventListener("pointercancel", onUp);
  };

  const resizeByKey = (e: React.KeyboardEvent, index: number) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const d = e.key === "ArrowRight" ? 12 : -12;
    setCols((prev) => prev.map((c, i) => (i === index ? { ...c, width: Math.max(MIN_COL, c.width + d) } : c)));
  };

  const onGridKey = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).tagName === "INPUT") return;
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const cur = sel.focus ? order.indexOf(sel.focus) : -1;
    let handled = true;
    switch (e.key) {
      case "ArrowDown":
        setSel(moveSelect(sel, order, cur < 0 ? 0 : cur + 1, e.shiftKey));
        break;
      case "ArrowUp":
        setSel(moveSelect(sel, order, cur < 0 ? 0 : cur - 1, e.shiftKey));
        break;
      case "PageDown":
        setSel(moveSelect(sel, order, (cur < 0 ? 0 : cur) + 10, e.shiftKey));
        break;
      case "PageUp":
        setSel(moveSelect(sel, order, (cur < 0 ? 0 : cur) - 10, e.shiftKey));
        break;
      case "Home":
        setSel(moveSelect(sel, order, 0, e.shiftKey));
        break;
      case "End":
        setSel(moveSelect(sel, order, order.length - 1, e.shiftKey));
        break;
      case " ": {
        const r = sorted.find((x) => x.file.id === sel.focus);
        if (r && isSelectable(r) && !props.running) props.onChecked(r.file.id, !r.checked);
        break;
      }
      default:
        handled = false;
    }
    if (handled) e.preventDefault();
  };

  const rowContext = (e: React.MouseEvent, id: string) => {
    e.preventDefault();
    if (!sel.ids.has(id)) setSel({ ids: new Set([id]), anchor: id, focus: id });
    else setSel({ ...sel, focus: id });
    gridRef.current?.focus();
    props.onContext(e.clientX, e.clientY);
  };

  return (
    <div
      className={`lv${props.dragOver ? " dragover" : ""}`}
      role="grid"
      aria-label="ファイル一覧"
      aria-multiselectable="true"
      aria-rowcount={rows.length + 1}
      aria-activedescendant={sel.focus ? `lv-row-${sel.focus}` : undefined}
      tabIndex={0}
      ref={gridRef}
      onKeyDown={onGridKey}
    >
      <div className="lv-inner" style={{ minWidth }}>
        <div className="lv-head" role="row" style={{ gridTemplateColumns: template }}>
          {cols.map((c, i) => (
            <div
              key={c.id}
              role="columnheader"
              className={`lv-th${c.align === "center" ? " center" : ""}`}
              aria-sort={sort && c.sort === sort.key ? (sort.dir === "asc" ? "ascending" : "descending") : undefined}
            >
              {c.id === "check" ? (
                <input
                  type="checkbox"
                  aria-label="リネーム対象をすべてチェック"
                  title="リネーム対象をすべてチェック／解除"
                  checked={props.allChecked}
                  disabled={props.selectableCount === 0 || props.running}
                  onChange={(e) => props.onToggleAll(e.target.checked)}
                />
              ) : (
                <button
                  type="button"
                  className="lv-th-btn"
                  tabIndex={-1}
                  onClick={() => c.sort && setSort(nextSort(sort, c.sort))}
                >
                  <span className="lv-th-label">{c.label}</span>
                  {sort && c.sort === sort.key && (
                    <span className="lv-sort" aria-hidden="true">
                      {sort.dir === "asc" ? "▲" : "▼"}
                    </span>
                  )}
                </button>
              )}
              {c.id !== "check" && i < cols.length - 1 && (
                <span
                  className="lv-grip"
                  role="separator"
                  aria-orientation="vertical"
                  aria-label={`${c.label}の列幅`}
                  title="ドラッグで列幅を変更、ダブルクリックで中身に合わせる"
                  tabIndex={-1}
                  onPointerDown={(e) => startResize(e, i)}
                  onKeyDown={(e) => resizeByKey(e, i)}
                />
              )}
            </div>
          ))}
        </div>
        {sorted.map((r) => (
          <ListRow
            key={r.file.id}
            row={r}
            template={template}
            selected={sel.ids.has(r.file.id)}
            current={sel.focus === r.file.id}
            issues={props.issueMap.get(r.file.id)}
            editing={editingId === r.file.id}
            editable={props.canEdit(r.file.id)}
            running={props.running}
            order={order}
            sel={sel}
            setSel={setSel}
            onContextMenu={rowContext}
            onOpen={props.onOpen}
            onChecked={props.onChecked}
            onName={props.onName}
            onStartEdit={(id) => setEditingId(id)}
            onEndEdit={(refocus) => {
              setEditingId(null);
              if (refocus) gridRef.current?.focus();
            }}
          />
        ))}
        {rows.length === 0 && (
          <div className="lv-empty">
            ファイルがありません。「ファイルを追加」を選ぶか、ここにファイルやフォルダをドラッグ＆ドロップしてください。
          </div>
        )}
      </div>
      {props.dragOver && <div className="lv-drop">ここにドロップして追加</div>}
    </div>
  );
}

const ListRow = memo(function ListRow(props: {
  row: Row;
  template: string;
  selected: boolean;
  current: boolean;
  issues: NameIssue[] | undefined;
  editing: boolean;
  editable: boolean;
  running: boolean;
  order: string[];
  sel: Selection;
  setSel: (s: Selection) => void;
  onContextMenu: (e: React.MouseEvent, id: string) => void;
  onOpen: () => void;
  onChecked: (id: string, checked: boolean) => void;
  onName: (id: string, name: string) => void;
  onStartEdit: (id: string) => void;
  onEndEdit: (refocus: boolean) => void;
}) {
  const { row: r, issues } = props;
  const id = r.file.id;
  const hasName = r.newName.trim() !== "";
  const showName = isNameEditableStatus(r.status) || r.status === "done";
  const issueText = issues ? issues.map(describeIssue).join(" / ") : "";
  const lowConfidence = r.proposal ? r.proposal.confidence < 0.6 : false;
  const failed = r.status === "failed" || r.status === "error";

  return (
    <div
      id={`lv-row-${id}`}
      role="row"
      aria-selected={props.selected}
      className={`lv-row${props.selected ? " selected" : ""}${props.current ? " current" : ""}`}
      style={{ gridTemplateColumns: props.template }}
      onClick={(e) => props.setSel(clickSelect(props.sel, props.order, id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey }))}
      onContextMenu={(e) => props.onContextMenu(e, id)}
      onDoubleClick={props.onOpen}
    >
      <div role="gridcell" className="lv-td center" onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
        <input
          type="checkbox"
          aria-label={`${r.file.name} をリネーム対象にする`}
          checked={r.checked}
          disabled={!isNameEditableStatus(r.status) || !hasName || props.running}
          onChange={(e) => props.onChecked(id, e.target.checked)}
        />
      </div>
      <div role="gridcell" className="lv-td" title={r.file.path}>
        {r.file.name}
      </div>
      <div
        role="gridcell"
        className="lv-td"
        title={issueText || r.newName}
        onDoubleClick={(e) => {
          // 新しい名前の列はその場で名前を編集する（ファイルは開かない）
          e.stopPropagation();
          if (props.editable) props.onStartEdit(id);
        }}
      >
        {props.editing ? (
          <CellEditor value={r.newName} label={`${r.file.name} の新しい名前`} onCommit={(v) => props.onName(id, v)} onEnd={props.onEndEdit} />
        ) : showName ? (
          <>
            {issues && (
              <span className="cell-icon" role="img" aria-label={`問題: ${issueText}`}>
                <Icon name="warn" />
              </span>
            )}
            <span className={issues ? "has-issue" : undefined}>{r.newName}</span>
          </>
        ) : (
          <span className="dim">―</span>
        )}
      </div>
      <div role="gridcell" className="lv-td" title={failed ? r.message : undefined}>
        {failed && (
          <span className="cell-icon" aria-hidden="true">
            <Icon name="error" />
          </span>
        )}
        {STATUS_LABEL[r.status]}
      </div>
      <div role="gridcell" className={`lv-td mid${lowConfidence ? " low" : ""}`}>
        {r.proposal ? `${Math.round(r.proposal.confidence * 100)}%` : <span className="dim">―</span>}
      </div>
      <div role="gridcell" className="lv-td">
        {KIND_LABEL[r.file.kind] ?? r.file.kind}
      </div>
      <div role="gridcell" className="lv-td" title={dirOf(r.file.path)}>
        {dirOf(r.file.path)}
      </div>
    </div>
  );
});

/** その場編集の入力欄。Enter で確定、Esc で取り消し、フォーカスが外れたら確定。 */
function CellEditor(props: { value: string; label: string; onCommit: (v: string) => void; onEnd: (refocus: boolean) => void }) {
  const [value, setValue] = useState(props.value);
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    const dot = props.value.lastIndexOf(".");
    el.setSelectionRange(0, dot > 0 ? dot : props.value.length);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const finish = (commit: boolean, refocus = true) => {
    if (done.current) return;
    done.current = true;
    if (commit && value !== props.value) props.onCommit(value);
    props.onEnd(refocus);
  };

  return (
    <input
      ref={ref}
      className="cell-edit"
      type="text"
      aria-label={props.label}
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onBlur={() => finish(true, false)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          e.preventDefault();
          finish(true);
        } else if (e.key === "Escape") {
          e.preventDefault();
          finish(false);
        }
      }}
    />
  );
}
