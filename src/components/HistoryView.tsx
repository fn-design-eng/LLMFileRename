import { useCallback, useEffect, useState } from "react";
import { api, errorMessage } from "../api";
import type { RenameBatch } from "../types";
import { Banner, ConfirmDialog, formatDateTime } from "./ui";

export default function HistoryView({ active, refreshKey }: { active: boolean; refreshKey: number }) {
  const [batches, setBatches] = useState<RenameBatch[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ kind: "success" | "warn"; text: string } | null>(null);
  const [target, setTarget] = useState<RenameBatch | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      setBatches(await api.listHistory());
      setError(null);
    } catch (e) {
      setError(`履歴を読み込めませんでした: ${errorMessage(e)}`);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (active) void load();
  }, [active, refreshKey, load]);

  const undo = async () => {
    if (!target) return;
    const b = target;
    setTarget(null);
    try {
      const outcomes = await api.undoBatch(b.id);
      const ng = outcomes.filter((o) => o.error);
      setNotice(
        ng.length === 0
          ? { kind: "success", text: `${outcomes.length} 件を元に戻しました。` }
          : { kind: "warn", text: `${outcomes.length - ng.length} 件を元に戻し、${ng.length} 件は失敗しました。\n${ng.map((o) => `${o.from}: ${o.error}`).join("\n")}` },
      );
      await load();
    } catch (e) {
      setError(`元に戻せませんでした: ${errorMessage(e)}`);
    }
  };

  return (
    <div className="stack">
      {error && (
        <Banner kind="error" title="エラー" onClose={() => setError(null)}>
          {error}
        </Banner>
      )}
      {notice && (
        <Banner kind={notice.kind} onClose={() => setNotice(null)}>
          {notice.text}
        </Banner>
      )}
      <div className="row">
        <h2 className="grow">実行履歴</h2>
        <button type="button" className="btn outline small" onClick={load} disabled={loading}>
          再読み込み
        </button>
      </div>
      {batches.length === 0 && !loading && <p className="muted">履歴はまだありません。</p>}
      <ul style={{ listStyle: "none", margin: 0, padding: 0 }} className="stack">
        {batches.map((b) => (
          <li key={b.id} className="card stack">
            <div className="row">
              <div className="grow">
                <strong>{formatDateTime(b.executedAt)}</strong>
                <span className="muted"> ・ ルール: {b.presetName || "（不明）"} ・ {b.entries.length} 件</span>{" "}
                {b.undone && <span className="badge neutral">元に戻し済み</span>}
              </div>
              <button
                type="button"
                className="btn text small"
                aria-expanded={expanded === b.id}
                onClick={() => setExpanded(expanded === b.id ? null : b.id)}
              >
                {expanded === b.id ? "内訳を閉じる" : "内訳を見る"}
              </button>
              <button type="button" className="btn outline small" disabled={b.undone} onClick={() => setTarget(b)}>
                元に戻す
              </button>
            </div>
            {expanded === b.id && (
              <div className="table-wrap" style={{ maxHeight: 280 }}>
                <table className="table">
                  <caption className="sr-only">リネームの内訳</caption>
                  <thead>
                    <tr>
                      <th scope="col">変更前</th>
                      <th scope="col">変更後</th>
                    </tr>
                  </thead>
                  <tbody>
                    {b.entries.map((e, i) => (
                      <tr key={i}>
                        <td className="name">{e.from}</td>
                        <td className="name">{e.to}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </li>
        ))}
      </ul>

      {target && (
        <ConfirmDialog
          title="元に戻す確認"
          confirmLabel="元に戻す"
          onConfirm={undo}
          onCancel={() => setTarget(null)}
        >
          {formatDateTime(target.executedAt)} に実行した {target.entries.length} 件のリネームを元の名前に戻します。
        </ConfirmDialog>
      )}
    </div>
  );
}
