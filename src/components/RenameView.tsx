import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, errorMessage, onFinished, onProgress } from "../api";
import { describeIssue, findDuplicates, issuesFor, type NameIssue } from "../filename";
import type {
  ConnectionSettings,
  ExtractedContent,
  FileEntry,
  FileProgress,
  Proposal,
  RulePreset,
} from "../types";
import { Banner, ConfirmDialog, PROVIDER_LABELS, baseName, formatSize } from "./ui";

type RowStatus =
  | "idle"
  | "queued"
  | "extracting"
  | "waiting"
  | "proposed"
  | "failed"
  | "cancelled"
  | "unsupported"
  | "done"
  | "error";

interface Row {
  file: FileEntry;
  status: RowStatus;
  newName: string;
  checked: boolean;
  proposal?: Proposal;
  content?: ExtractedContent;
  message?: string;
  open: boolean;
}

const STATUS_LABEL: Record<RowStatus, [string, string]> = {
  idle: ["未処理", "neutral"],
  queued: ["待機中", "neutral"],
  extracting: ["読み取り中", "progress"],
  waiting: ["LLM 応答待ち", "progress"],
  proposed: ["命名案あり", "success"],
  failed: ["失敗", "error"],
  cancelled: ["中止", "neutral"],
  unsupported: ["対象外", "warn"],
  done: ["リネーム済み", "success"],
  error: ["リネーム失敗", "error"],
};

const KIND_LABEL: Record<string, string> = {
  pdf: "PDF",
  word: "Word",
  excel: "Excel",
  powerPoint: "PowerPoint",
  text: "テキスト",
  dxf: "DXF",
  dwg: "DWG",
  unsupported: "対応外",
};

const BUSY: RowStatus[] = ["queued", "extracting", "waiting"];

interface Props {
  active: boolean;
  settings: ConnectionSettings;
  presets: RulePreset[];
  selectedPresetId: string;
  onSelectPreset: (id: string) => void;
  onOpenSettings: () => void;
  onHistoryChanged: () => void;
}

export default function RenameView(props: Props) {
  const { active, settings, presets, selectedPresetId } = props;
  const [rows, setRows] = useState<Row[]>([]);
  const [recursive, setRecursive] = useState(true);
  const [running, setRunning] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ kind: "success" | "warn"; text: string } | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);

  const recursiveRef = useRef(recursive);
  recursiveRef.current = recursive;
  const activeRef = useRef(active);
  activeRef.current = active;

  const preset = presets.find((p) => p.id === selectedPresetId) ?? presets[0] ?? null;

  // ---- ファイル追加 ----
  const addPaths = useCallback(async (paths: string[]) => {
    if (paths.length === 0) return;
    try {
      setError(null);
      const entries = await api.addPaths(paths, recursiveRef.current);
      setRows((prev) => {
        const known = new Set(prev.map((r) => r.file.path.toLowerCase()));
        const added: Row[] = [];
        for (const f of entries) {
          const key = f.path.toLowerCase();
          if (known.has(key)) continue;
          known.add(key);
          added.push({
            file: f,
            status: f.kind === "unsupported" ? "unsupported" : "idle",
            newName: "",
            checked: false,
            open: false,
          });
        }
        return [...prev, ...added];
      });
    } catch (e) {
      setError(`ファイルを追加できませんでした: ${errorMessage(e)}`);
    }
  }, []);

  const pickFiles = async () => {
    try {
      const r = await open({ multiple: true, directory: false, title: "ファイルを選択" });
      if (r) await addPaths(Array.isArray(r) ? r : [r]);
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const pickFolders = async () => {
    try {
      const r = await open({ multiple: true, directory: true, title: "フォルダを選択" });
      if (r) await addPaths(Array.isArray(r) ? r : [r]);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  // ---- ドラッグ＆ドロップ ----
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    try {
      getCurrentWebview()
        .onDragDropEvent((ev) => {
          if (!activeRef.current) return;
          const p = ev.payload;
          if (p.type === "enter" || p.type === "over") setDragOver(true);
          else if (p.type === "leave") setDragOver(false);
          else if (p.type === "drop") {
            setDragOver(false);
            void addPaths(p.paths);
          }
        })
        .then((u) => {
          if (disposed) u();
          else unlisten = u;
        })
        .catch(() => undefined);
    } catch {
      // Tauri 外（ブラウザ単体）では無視
    }
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [addPaths]);

  // ---- 進捗イベント ----
  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const keep = (p: Promise<() => void>) =>
      p
        .then((u) => (disposed ? u() : unlisteners.push(u)))
        .catch(() => undefined);

    keep(
      onProgress((p: FileProgress) => {
        setRows((prev) =>
          prev.map((r) => {
            if (r.file.id !== p.fileId) return r;
            switch (p.status) {
              case "extracting":
                return { ...r, status: "extracting" };
              case "waiting":
                return { ...r, status: "waiting" };
              case "proposed":
                return {
                  ...r,
                  status: "proposed",
                  proposal: p.proposal,
                  content: p.content,
                  newName: p.proposal.newName,
                  checked: true,
                  message: undefined,
                };
              case "failed":
                return { ...r, status: "failed", message: p.message, checked: false };
            }
          }),
        );
      }),
    );
    keep(
      onFinished((f) => {
        setRunning(false);
        setRows((prev) =>
          prev.map((r) => (BUSY.includes(r.status) ? { ...r, status: f.cancelled ? "cancelled" : "failed", message: r.message ?? (f.cancelled ? undefined : "処理が完了しませんでした") } : r)),
        );
        setNotice(
          f.cancelled
            ? { kind: "warn", text: "命名案の作成を中止しました。" }
            : { kind: "success", text: "命名案の作成が終わりました。内容を確認し、必要なら名前を直してください。" },
        );
      }),
    );
    return () => {
      disposed = true;
      unlisteners.forEach((u) => u());
    };
  }, []);

  // ---- 操作 ----
  const start = async () => {
    if (!preset) {
      setError("ルール（プリセット）がありません。「ルール」タブで作成してください。");
      return;
    }
    const targets = rows.filter((r) => r.status !== "unsupported" && r.status !== "done");
    if (targets.length === 0) {
      setError("命名案を作成できるファイルがありません。");
      return;
    }
    setError(null);
    setNotice(null);
    const ids = new Set(targets.map((r) => r.file.id));
    setRows((prev) =>
      prev.map((r) =>
        ids.has(r.file.id)
          ? { ...r, status: "queued", checked: false, newName: "", proposal: undefined, content: undefined, message: undefined }
          : r,
      ),
    );
    setRunning(true);
    try {
      await api.startProposals(
        targets.map((r) => r.file),
        preset,
        settings,
      );
    } catch (e) {
      setRunning(false);
      setRows((prev) => prev.map((r) => (ids.has(r.file.id) && BUSY.includes(r.status) ? { ...r, status: "idle" } : r)));
      setError(`命名案の作成を開始できませんでした: ${errorMessage(e)}`);
    }
  };

  const cancel = async () => {
    try {
      await api.cancelProposals();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const setName = useCallback((id: string, name: string) => {
    setRows((prev) => prev.map((r) => (r.file.id === id ? { ...r, newName: name } : r)));
  }, []);
  const setChecked = useCallback((id: string, checked: boolean) => {
    setRows((prev) => prev.map((r) => (r.file.id === id ? { ...r, checked } : r)));
  }, []);
  const toggleOpen = useCallback((id: string) => {
    setRows((prev) => prev.map((r) => (r.file.id === id ? { ...r, open: !r.open } : r)));
  }, []);

  const selectable = (r: Row) => r.newName.trim() !== "" && (r.status === "proposed" || r.status === "error");
  const selectableRows = rows.filter(selectable);
  const allChecked = selectableRows.length > 0 && selectableRows.every((r) => r.checked);
  const toggleAll = (checked: boolean) =>
    setRows((prev) => prev.map((r) => (selectable(r) ? { ...r, checked } : r)));

  const removeChecked = () => setRows((prev) => prev.filter((r) => !r.checked));
  const clearAll = () => {
    setRows([]);
    setNotice(null);
  };

  // ---- 検証 ----
  const duplicates = useMemo(
    () =>
      findDuplicates(
        rows
          .filter((r) => r.status === "proposed" || r.status === "error")
          .map((r) => ({ id: r.file.id, path: r.file.path, newName: r.newName })),
      ),
    [rows],
  );
  const issueMap = useMemo(() => {
    const m = new Map<string, NameIssue[]>();
    for (const r of rows) {
      if (r.status === "proposed" || r.status === "error") {
        const i = issuesFor(r.newName, r.file.id, duplicates);
        if (i.length > 0) m.set(r.file.id, i);
      }
    }
    return m;
  }, [rows, duplicates]);

  const checkedRows = rows.filter((r) => r.checked && selectable(r));
  const changing = checkedRows.filter((r) => r.newName !== r.file.name);
  const blocking = changing.filter((r) => issueMap.has(r.file.id));
  const canRename = !running && !busy && changing.length > 0 && blocking.length === 0;

  const doRename = async () => {
    setConfirming(false);
    setBusy(true);
    setError(null);
    try {
      const res = await api.executeRenames(
        changing.map((r) => ({ fileId: r.file.id, path: r.file.path, newName: r.newName })),
        preset?.name ?? "",
      );
      const byId = new Map(res.outcomes.map((o) => [o.fileId, o]));
      setRows((prev) =>
        prev.map((r) => {
          const o = byId.get(r.file.id);
          if (!o) return r;
          if (o.to) {
            const name = baseName(o.to);
            return {
              ...r,
              file: { ...r.file, path: o.to, name },
              status: "done",
              newName: name,
              checked: false,
              message: undefined,
            };
          }
          return { ...r, status: "error", message: o.error ?? "リネームに失敗しました", checked: true };
        }),
      );
      const ok = res.outcomes.filter((o) => o.to).length;
      const ng = res.outcomes.length - ok;
      setNotice(
        ng === 0
          ? { kind: "success", text: `${ok} 件をリネームしました。「履歴」タブから元に戻せます。` }
          : { kind: "warn", text: `${ok} 件をリネームし、${ng} 件は失敗しました。失敗した行の詳細を確認してください。` },
      );
      props.onHistoryChanged();
    } catch (e) {
      setError(`リネームを実行できませんでした: ${errorMessage(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const counts = useMemo(() => {
    const c = { total: rows.length, proposed: 0, failed: 0, busy: 0 };
    for (const r of rows) {
      if (r.status === "proposed") c.proposed++;
      else if (r.status === "failed") c.failed++;
      else if (BUSY.includes(r.status)) c.busy++;
    }
    return c;
  }, [rows]);

  const modelText = settings.model ?? "既定のモデル";
  const effortText = settings.effort ?? "既定";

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

      <section className="card stack" aria-labelledby="sec-add">
        <h2 id="sec-add">1. ファイルを追加</h2>
        <div className={`dropzone${dragOver ? " active" : ""}`}>
          ここにファイルやフォルダをドラッグ＆ドロップできます
        </div>
        <div className="row">
          <button type="button" className="btn outline" onClick={pickFiles} disabled={running}>
            ファイルを追加
          </button>
          <button type="button" className="btn outline" onClick={pickFolders} disabled={running}>
            フォルダを追加
          </button>
          <label className="check">
            <input type="checkbox" checked={recursive} onChange={(e) => setRecursive(e.target.checked)} />
            フォルダ内のサブフォルダも含める
          </label>
        </div>
      </section>

      <section className="card stack" aria-labelledby="sec-run">
        <h2 id="sec-run">2. 命名案を作成</h2>
        <div className="row">
          <div className="field" style={{ minWidth: 260 }}>
            <label htmlFor="preset-select">ルール（プリセット）</label>
            <select
              id="preset-select"
              className="select"
              value={preset?.id ?? ""}
              onChange={(e) => props.onSelectPreset(e.target.value)}
              disabled={running}
            >
              {presets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </div>
          <div className="field grow">
            <span className="label">接続先</span>
            <span>
              {PROVIDER_LABELS[settings.provider]} / モデル: {modelText} / 推論強度: {effortText}
            </span>
            <button type="button" className="btn text small" style={{ alignSelf: "flex-start" }} onClick={props.onOpenSettings}>
              接続設定を開く
            </button>
          </div>
        </div>
        {preset?.description && <p className="hint" style={{ margin: 0 }}>{preset.description}</p>}
        <div className="row">
          {!running ? (
            <button type="button" className="btn" onClick={start} disabled={rows.length === 0 || busy}>
              命名案を作成
            </button>
          ) : (
            <button type="button" className="btn danger" onClick={cancel}>
              中止
            </button>
          )}
          <span aria-live="polite" className="muted">
            {running
              ? `処理中: 完了 ${counts.proposed + counts.failed} / ${counts.proposed + counts.failed + counts.busy} 件`
              : counts.total > 0
                ? `${counts.total} 件（命名案あり ${counts.proposed}、失敗 ${counts.failed}）`
                : "ファイルが追加されていません"}
          </span>
        </div>
      </section>

      <section className="stack" aria-labelledby="sec-list">
        <div className="row">
          <h2 id="sec-list" className="grow">
            3. 確認してリネーム
          </h2>
          <button type="button" className="btn outline small" onClick={removeChecked} disabled={running || checkedRows.length === 0}>
            選択を一覧から外す
          </button>
          <button type="button" className="btn outline small" onClick={clearAll} disabled={running || rows.length === 0}>
            一覧を空にする
          </button>
        </div>

        {blocking.length > 0 && (
          <Banner kind="warn" title="名前を直してください">
            選択中の {blocking.length} 件に、使えない文字・予約名・重複などの問題があります。該当する行の「新しい名前」を修正すると、リネームできます。
          </Banner>
        )}

        <div className="table-wrap" tabIndex={-1}>
          <table className="table">
            <caption className="sr-only">ファイル一覧と新しい名前の案</caption>
            <thead>
              <tr>
                <th scope="col">
                  <input
                    type="checkbox"
                    aria-label="すべて選択"
                    checked={allChecked}
                    disabled={selectableRows.length === 0 || running}
                    onChange={(e) => toggleAll(e.target.checked)}
                  />
                </th>
                <th scope="col">元の名前</th>
                <th scope="col">新しい名前</th>
                <th scope="col">状態</th>
                <th scope="col" className="num">
                  確からしさ
                </th>
                <th scope="col">詳細</th>
              </tr>
            </thead>
            <tbody>
              {rows.length === 0 && (
                <tr>
                  <td colSpan={6} className="muted">
                    ファイルを追加すると、ここに一覧が表示されます。
                  </td>
                </tr>
              )}
              {rows.map((r) => (
                <FileRow
                  key={r.file.id}
                  row={r}
                  issues={issueMap.get(r.file.id)}
                  disabled={running}
                  onName={setName}
                  onChecked={setChecked}
                  onToggle={toggleOpen}
                />
              ))}
            </tbody>
          </table>
        </div>

        <div className="row end">
          <span className="muted" aria-live="polite">
            リネーム対象: {changing.length} 件
          </span>
          <button type="button" className="btn" disabled={!canRename} onClick={() => setConfirming(true)}>
            選択したファイルをリネーム
          </button>
        </div>
      </section>

      {confirming && (
        <ConfirmDialog
          title="リネームの確認"
          confirmLabel={`${changing.length} 件をリネーム`}
          onConfirm={doRename}
          onCancel={() => setConfirming(false)}
        >
          <p style={{ marginTop: 0 }}>
            {changing.length} 件のファイル名を変更します。実行後は「履歴」タブから元に戻せます。
          </p>
          <ul style={{ margin: 0, paddingLeft: 20, maxHeight: 200, overflow: "auto" }}>
            {changing.slice(0, 10).map((r) => (
              <li key={r.file.id} style={{ wordBreak: "break-all" }}>
                {r.file.name} → {r.newName}
              </li>
            ))}
          </ul>
          {changing.length > 10 && <p className="muted">ほか {changing.length - 10} 件</p>}
        </ConfirmDialog>
      )}
    </div>
  );
}

const FileRow = memo(function FileRow(props: {
  row: Row;
  issues: NameIssue[] | undefined;
  disabled: boolean;
  onName: (id: string, name: string) => void;
  onChecked: (id: string, checked: boolean) => void;
  onToggle: (id: string) => void;
}) {
  const { row: r, issues } = props;
  const id = r.file.id;
  const editable = (r.status === "proposed" || r.status === "error") && !props.disabled;
  const hasName = r.newName.trim() !== "";
  const [label, tone] = STATUS_LABEL[r.status];
  const lowConfidence = r.proposal ? r.proposal.confidence < 0.6 : false;
  const issueId = `issue-${id}`;

  return (
    <>
      <tr className={r.checked ? "selected" : undefined}>
        <td>
          <input
            type="checkbox"
            aria-label={`${r.file.name} を選択`}
            checked={r.checked}
            disabled={!(r.status === "proposed" || r.status === "error") || !hasName || props.disabled}
            onChange={(e) => props.onChecked(id, e.target.checked)}
          />
        </td>
        <td className="name" title={r.file.path}>
          {r.file.name}
          <div className="muted">
            {KIND_LABEL[r.file.kind] ?? r.file.kind} ・ {formatSize(r.file.size)}
          </div>
        </td>
        <td className="name">
          {r.status === "proposed" || r.status === "error" || r.status === "done" ? (
            <>
              <input
                className="input"
                type="text"
                aria-label={`${r.file.name} の新しい名前`}
                aria-invalid={issues ? true : undefined}
                aria-describedby={issues ? issueId : undefined}
                value={r.newName}
                readOnly={!editable}
                onChange={(e) => props.onName(id, e.target.value)}
              />
              {issues && (
                <div id={issueId} className="error-text">
                  {issues.map((i) => describeIssue(i)).join(" / ")}
                </div>
              )}
            </>
          ) : (
            <span className="muted">―</span>
          )}
        </td>
        <td>
          <span className={`badge ${tone}`}>{label}</span>
        </td>
        <td className="num">
          {r.proposal ? (
            <span className={`badge ${lowConfidence ? "warn" : "neutral"}`}>{Math.round(r.proposal.confidence * 100)}%</span>
          ) : (
            "―"
          )}
        </td>
        <td>
          <button
            type="button"
            className="btn text small"
            aria-expanded={r.open}
            aria-controls={`detail-${id}`}
            aria-label={`${r.file.name} の詳細を${r.open ? "閉じる" : "開く"}`}
            onClick={() => props.onToggle(id)}
          >
            {r.open ? "閉じる" : "開く"}
          </button>
        </td>
      </tr>
      {r.open && (
        <tr>
          <td />
          <td colSpan={5} id={`detail-${id}`}>
            <Detail row={r} />
          </td>
        </tr>
      )}
    </>
  );
});

function Detail({ row: r }: { row: Row }) {
  return (
    <div className="detail stack">
      <dl className="meta">
        <dt>パス</dt>
        <dd>{r.file.path}</dd>
        {r.proposal && (
          <>
            <dt>根拠</dt>
            <dd>{r.proposal.reason || "（なし）"}</dd>
            <dt>実行したモデル</dt>
            <dd>
              {r.proposal.model ?? "不明"} / 推論強度: {r.proposal.effort ?? "不明"}
            </dd>
          </>
        )}
        {r.message && (
          <>
            <dt>メッセージ</dt>
            <dd className="error-text">{r.message}</dd>
          </>
        )}
      </dl>
      {r.status === "unsupported" && <p className="muted" style={{ margin: 0 }}>この形式のファイルは中身を読み取れないため、対象外です。</p>}
      {r.content && (
        <>
          {r.content.notes.length > 0 && (
            <Banner kind="warn" title="読み取り時の注意">
              {r.content.notes.join("\n")}
            </Banner>
          )}
          {r.content.metadata.length > 0 && (
            <div>
              <h3>メタデータ</h3>
              <dl className="meta">
                {r.content.metadata.map((m, i) => (
                  <MetaRow key={`${m.key}-${i}`} k={m.key} v={m.value} />
                ))}
              </dl>
            </div>
          )}
          <div>
            <h3>取り出した本文{r.content.truncated ? "（途中まで）" : ""}</h3>
            {r.content.imageCount > 0 && <p className="muted" style={{ margin: 0 }}>画像 {r.content.imageCount} 枚も LLM に送っています。</p>}
            <pre tabIndex={0} aria-label="取り出した本文">
              {r.content.text.slice(0, 3000) || "（本文なし）"}
              {r.content.text.length > 3000 ? "\n…（以下省略）" : ""}
            </pre>
          </div>
        </>
      )}
    </div>
  );
}

function MetaRow({ k, v }: { k: string; v: string }) {
  return (
    <>
      <dt>{k}</dt>
      <dd>{v}</dd>
    </>
  );
}
