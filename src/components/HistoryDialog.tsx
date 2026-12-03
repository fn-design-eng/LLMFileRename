import { useCallback, useEffect, useState } from "react";
import { api, errorMessage } from "../api";
import type { RenameBatch, RenameOutcome } from "../types";
import { Dialog, MessageBox, type MessageSpec } from "./Dialog";
import { formatDateTime } from "./ui";

export default function HistoryDialog(props: {
  refreshKey: number;
  onClose: () => void;
  onMessage: (m: MessageSpec) => void;
  onStatus: (text: string) => void;
  /** 元に戻した結果（一覧に反映する） */
  onUndone: (outcomes: RenameOutcome[]) => void;
}) {
  const [batches, setBatches] = useState<RenameBatch[]>([]);
  const [loading, setLoading] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [target, setTarget] = useState<RenameBatch | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const { onMessage } = props;

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const list = await api.listHistory();
      setBatches(list);
      setSelectedId((cur) => (cur && list.some((b) => b.id === cur) ? cur : (list[0]?.id ?? null)));
    } catch (e) {
      onMessage({ kind: "error", title: "履歴", text: `履歴を読み込めませんでした。\n${errorMessage(e)}` });
    } finally {
      setLoading(false);
    }
  }, [onMessage]);

  useEffect(() => {
    void load();
  }, [load, props.refreshKey]);

  const selected = batches.find((b) => b.id === selectedId) ?? null;

  const undo = async () => {
    if (!target) return;
    const b = target;
    setTarget(null);
    try {
      const { outcomes, historyError } = await api.undoBatch(b.id);
      props.onUndone(outcomes);
      const ng = outcomes.filter((o) => o.error);
      const text = `${outcomes.length - ng.length} 件を元に戻しました。`;
      // 失敗の一覧と履歴の更新の警告は、1 つの通知にまとめる（後の通知で前の通知が消えないように）。
      const parts: string[] = [];
      if (ng.length > 0) {
        parts.push(
          `${text}${ng.length} 件は失敗しました。\n\n${ng.slice(0, 8).map((o) => `${o.from}: ${o.error}`).join("\n")}${ng.length > 8 ? `\nほか ${ng.length - 8} 件` : ""}`,
        );
      }
      if (historyError) parts.push(historyError);
      if (ng.length === 0) {
        setStatus(text);
        props.onStatus(text);
      } else {
        setStatus(`${text}${ng.length} 件は失敗しました（原因を解消してから、もう一度「元に戻す」を押せます）。`);
      }
      if (parts.length > 0) {
        props.onMessage({
          kind: ng.length > 0 ? "error" : "warn",
          title: ng.length > 0 ? "元に戻せなかったファイル" : "履歴の更新",
          text: parts.join("\n\n"),
        });
      }
      await load();
    } catch (e) {
      props.onMessage({ kind: "error", title: "元に戻す", text: `元に戻せませんでした。\n${errorMessage(e)}` });
    }
  };

  const onKey = (e: React.KeyboardEvent) => {
    const i = batches.findIndex((b) => b.id === selectedId);
    let n = -1;
    if (e.key === "ArrowDown") n = Math.min(batches.length - 1, i + 1);
    else if (e.key === "ArrowUp") n = Math.max(0, i - 1);
    else if (e.key === "Home") n = 0;
    else if (e.key === "End") n = batches.length - 1;
    if (n >= 0) {
      e.preventDefault();
      setSelectedId(batches[n].id);
    }
  };

  return (
    <>
      <Dialog
        title="履歴と元に戻す"
        helpTopic="history"
        width={760}
        height={540}
        onClose={props.onClose}
        footer={
          <>
            <span className="dlg-status">{status ?? ""}</span>
            <button type="button" className="btn" disabled={!selected || selected.undone} onClick={() => selected && setTarget(selected)}>
              元に戻す
            </button>
            <button type="button" className="btn" onClick={() => void load()} disabled={loading}>
              再読み込み
            </button>
            <button type="button" className="btn" onClick={props.onClose}>
              閉じる
            </button>
          </>
        }
      >
        <div className="history">
          <div className="field-label" id="hist-label">
            実行履歴
          </div>
          <div className="sunken table-box" role="grid" aria-labelledby="hist-label" tabIndex={0} onKeyDown={onKey} aria-activedescendant={selectedId ? `hist-${selectedId}` : undefined}>
            <table className="plain-table">
              <thead>
                <tr role="row">
                  <th scope="col">実行日時</th>
                  <th scope="col">ルール</th>
                  <th scope="col" className="right">
                    件数
                  </th>
                  <th scope="col">状態</th>
                </tr>
              </thead>
              <tbody>
                {batches.map((b) => (
                  <tr
                    key={b.id}
                    id={`hist-${b.id}`}
                    role="row"
                    aria-selected={b.id === selectedId}
                    className={b.id === selectedId ? "selected" : undefined}
                    onClick={() => setSelectedId(b.id)}
                  >
                    <td>{formatDateTime(b.executedAt)}</td>
                    <td>{b.presetName || "（不明）"}</td>
                    <td className="right">{b.entries.length}</td>
                    <td>{b.undone ? "元に戻し済み" : ""}</td>
                  </tr>
                ))}
                {batches.length === 0 && (
                  <tr>
                    <td colSpan={4} className="dim">
                      {loading ? "読み込み中…" : "履歴はまだありません。"}
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
          <div className="field-label">内訳（変更前 → 変更後）</div>
          <div className="sunken table-box tall">
            <table className="plain-table">
              <thead>
                <tr>
                  <th scope="col">変更前</th>
                  <th scope="col">変更後</th>
                </tr>
              </thead>
              <tbody>
                {selected?.entries.map((e, i) => (
                  <tr key={i}>
                    <td className="break">{e.from}</td>
                    <td className="break">{e.to}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      </Dialog>
      {target && (
        <MessageBox
          kind="question"
          title="元に戻す"
          text={`${formatDateTime(target.executedAt)} に実行した ${target.entries.length} 件のリネームを、元の名前に戻します。\nよろしいですか？`}
          okLabel="元に戻す"
          onOk={undo}
          onCancel={() => setTarget(null)}
        />
      )}
    </>
  );
}
