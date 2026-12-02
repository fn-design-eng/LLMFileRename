import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, errorMessage, onFinished, onProgress } from "./api";
import { findDuplicates, issuesFor, type NameIssue } from "./filename";
import {
  BUSY,
  EMPTY_SELECTION,
  countRows,
  isNameEditableStatus,
  isSelectable,
  type Row,
  type Selection,
  withFresh,
} from "./rows";
import type { ConnectionSettings, FileEntry, FileProgress, RenameOutcome, RulePreset } from "./types";
import type { MessageSpec } from "./components/Dialog";
import { baseName } from "./components/ui";
import { EMPTY_RUN_USAGE, addUsage, type RunUsage } from "./usage";

interface Options {
  settings: ConnectionSettings;
  preset: RulePreset | null;
  recursive: boolean;
  /** 一覧の操作が使えるか（ダイアログ表示中は false にしてドロップを無視する） */
  dropEnabled: boolean;
  onStatus: (text: string | null) => void;
  onMessage: (m: MessageSpec) => void;
  onHistoryChanged: () => void;
}

/**
 * 名前を変えた後のファイルの情報（拡張子・種類・実体など）を取り直す。
 * 拡張子まで変えた場合に、一覧の種類が古いままにならないようにする。取れなければ空。
 */
async function freshEntries(paths: string[]): Promise<Map<string, FileEntry>> {
  if (paths.length === 0) return new Map();
  try {
    const entries = await api.addPaths(paths, false);
    return new Map(entries.map((e) => [e.path.toLowerCase(), e]));
  } catch {
    return new Map();
  }
}

/** 一覧の状態と操作（追加・命名案作成・編集・リネーム）をまとめたフック。 */
export function useFileList(opts: Options) {
  const { settings, preset } = opts;
  const [rows, setRows] = useState<Row[]>([]);
  const [sel, setSel] = useState<Selection>(EMPTY_SELECTION);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  // 今回の実行（命名案の作成）の Bedrock 使用量の合計
  const [runUsage, setRunUsage] = useState<RunUsage>(EMPTY_RUN_USAGE);

  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  // コールバックから最新の値を読むための参照
  const o = useRef(opts);
  o.current = opts;

  // ---- ファイル追加 ----
  const addPaths = useCallback(async (paths: string[]) => {
    if (paths.length === 0) return;
    try {
      const entries = await api.addPaths(paths, o.current.recursive);
      const known = new Set(rowsRef.current.map((r) => r.file.path.toLowerCase()));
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
        });
      }
      setRows((prev) => [...prev, ...added]);
      const skipped = entries.length - added.length;
      o.current.onStatus(
        `${added.length} 件を追加しました。${skipped > 0 ? `（追加済みの ${skipped} 件は除きました）` : ""}`,
      );
    } catch (e) {
      o.current.onMessage({ kind: "error", title: "ファイルの追加", text: `ファイルを追加できませんでした。\n${errorMessage(e)}` });
    }
  }, []);

  const pickFiles = useCallback(async () => {
    try {
      const r = await open({ multiple: true, directory: false, title: "ファイルを追加" });
      if (r) await addPaths(Array.isArray(r) ? r : [r]);
    } catch (e) {
      o.current.onMessage({ kind: "error", title: "ファイルの追加", text: errorMessage(e) });
    }
  }, [addPaths]);

  const pickFolders = useCallback(async () => {
    try {
      const r = await open({ multiple: true, directory: true, title: "フォルダを追加" });
      if (r) await addPaths(Array.isArray(r) ? r : [r]);
    } catch (e) {
      o.current.onMessage({ kind: "error", title: "フォルダの追加", text: errorMessage(e) });
    }
  }, [addPaths]);

  // ---- ドラッグ＆ドロップ ----
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    try {
      getCurrentWebview()
        .onDragDropEvent((ev) => {
          if (!o.current.dropEnabled) return;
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
      p.then((u) => (disposed ? u() : unlisteners.push(u))).catch(() => undefined);

    keep(
      onProgress((p: FileProgress) => {
        if ((p.status === "proposed" || p.status === "failed") && p.usage) {
          const u = p.usage;
          setRunUsage((t) => addUsage(t, u));
        }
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
                  usage: p.usage,
                };
              case "failed":
                return { ...r, status: "failed", message: p.message, checked: false, usage: p.usage };
            }
          }),
        );
      }),
    );
    keep(
      onFinished((f) => {
        setRunning(false);
        setRows((prev) =>
          prev.map((r) =>
            BUSY.includes(r.status)
              ? {
                  ...r,
                  status: f.cancelled ? "cancelled" : "failed",
                  message: r.message ?? (f.cancelled ? undefined : "処理が完了しませんでした"),
                }
              : r,
          ),
        );
        o.current.onStatus(
          f.cancelled ? "命名案の作成を中止しました。" : "命名案の作成が終わりました。内容を確認し、必要なら名前を直してください。",
        );
      }),
    );
    return () => {
      disposed = true;
      unlisteners.forEach((u) => u());
    };
  }, []);

  // ---- 命名案の作成 / 中止 ----
  /** ids を渡すとその行だけ、省略すると対象外・リネーム済み以外のすべて。 */
  const start = useCallback(
    async (ids?: Set<string>) => {
      const { settings: s, preset: p } = o.current;
      if (!p) {
        o.current.onMessage({
          kind: "warn",
          title: "命名案を作成",
          text: "ルール（プリセット）がありません。「ルール」メニューの「ルールの編集」で作成してください。",
        });
        return;
      }
      const targets = rowsRef.current.filter(
        (r) => (!ids || ids.has(r.file.id)) && r.status !== "unsupported" && r.status !== "done",
      );
      if (targets.length === 0) {
        o.current.onStatus("命名案を作成できるファイルがありません。");
        return;
      }
      o.current.onStatus(null);
      const tids = new Set(targets.map((r) => r.file.id));
      setEditingId(null);
      setRows((prev) =>
        prev.map((r) =>
          tids.has(r.file.id)
            ? { ...r, status: "queued", checked: false, newName: "", proposal: undefined, content: undefined, message: undefined, usage: undefined }
            : r,
        ),
      );
      setRunUsage({ ...EMPTY_RUN_USAGE, provider: s.provider });
      setRunning(true);
      try {
        // 今回は作り直さない行の命名案は、同じフォルダで重ならないよう使用済みとして渡す
        const reserved = rowsRef.current
          .filter((r) => !tids.has(r.file.id) && isNameEditableStatus(r.status) && r.newName.trim() !== "")
          .map((r) => ({ fileId: r.file.id, path: r.file.path, newName: r.newName, fileKey: r.file.fileKey ?? null }));
        await api.startProposals(
          targets.map((r) => r.file),
          reserved,
          p,
          s,
        );
      } catch (e) {
        setRunning(false);
        setRows((prev) => prev.map((r) => (tids.has(r.file.id) && BUSY.includes(r.status) ? { ...r, status: "idle" } : r)));
        o.current.onMessage({ kind: "error", title: "命名案を作成", text: `命名案の作成を開始できませんでした。\n${errorMessage(e)}` });
      }
    },
    [],
  );

  const cancel = useCallback(async () => {
    try {
      await api.cancelProposals();
    } catch (e) {
      o.current.onMessage({ kind: "error", title: "中止", text: errorMessage(e) });
    }
  }, []);

  // ---- 編集 ----
  const setName = useCallback((id: string, name: string) => {
    setRows((prev) => prev.map((r) => (r.file.id === id ? { ...r, newName: name } : r)));
  }, []);
  const setChecked = useCallback((id: string, checked: boolean) => {
    setRows((prev) => prev.map((r) => (r.file.id === id ? { ...r, checked } : r)));
  }, []);
  const toggleAllChecked = useCallback((checked: boolean) => {
    setRows((prev) => prev.map((r) => (isSelectable(r) ? { ...r, checked } : r)));
  }, []);

  const removeSelected = useCallback(() => {
    setRows((prev) => prev.filter((r) => !sel.ids.has(r.file.id)));
    setSel(EMPTY_SELECTION);
    setEditingId(null);
  }, [sel]);

  const clearAll = useCallback(() => {
    setRows([]);
    setSel(EMPTY_SELECTION);
    setEditingId(null);
    o.current.onStatus(null);
  }, []);

  const selectAll = useCallback(() => {
    setSel((s) => ({
      ids: new Set(rowsRef.current.map((r) => r.file.id)),
      anchor: s.anchor ?? rowsRef.current[0]?.file.id ?? null,
      focus: s.focus ?? rowsRef.current[0]?.file.id ?? null,
    }));
  }, []);

  /** 名前の編集を始められる行か（命名案がある・リネーム失敗の行で、処理中でないとき）。 */
  const canEdit = useCallback(
    (id: string) => {
      const r = rows.find((x) => x.file.id === id);
      return !!r && isNameEditableStatus(r.status) && !running && !busy;
    },
    [rows, running, busy],
  );

  // ---- 検証 ----
  const issueMap = useMemo(() => {
    const live = rows.filter((r) => isNameEditableStatus(r.status));
    // 名前の重複は、実際にリネームする（チェックした）行どうしで調べる。チェックを外した行は名前が変わらない。
    const dup = findDuplicates(live.filter((r) => r.checked).map((r) => ({ id: r.file.id, path: r.file.path, newName: r.newName })));
    const m = new Map<string, NameIssue[]>();
    for (const r of live) {
      const i = issuesFor(r.newName, r.file.id, dup);
      if (i.length > 0) m.set(r.file.id, i);
    }
    return m;
  }, [rows]);

  const checkedRows = rows.filter((r) => r.checked && isSelectable(r));
  const changing = checkedRows.filter((r) => r.newName !== r.file.name);
  const blocking = changing.filter((r) => issueMap.has(r.file.id));
  const counts = useMemo(() => countRows(rows), [rows]);
  const selectableCount = rows.filter(isSelectable).length;
  const allChecked = selectableCount > 0 && rows.filter(isSelectable).every((r) => r.checked);

  /** 履歴から元に戻した結果を一覧に反映する（戻したファイルは元の名前に戻し、命名案を作り直せる状態にする）。 */
  const applyUndo = useCallback(async (outcomes: RenameOutcome[]) => {
    const back = new Map(outcomes.filter((x) => x.to).map((x) => [x.from.toLowerCase(), x.to as string]));
    if (back.size === 0) return;
    const fresh = await freshEntries([...back.values()]);
    setRows((prev) =>
      prev.map((r) => {
        const to = back.get(r.file.path.toLowerCase());
        if (!to) return r;
        const name = baseName(to);
        return {
          ...r,
          file: withFresh({ ...r.file, path: to, name }, fresh),
          status: "idle",
          newName: "",
          proposal: undefined,
          content: undefined,
          checked: false,
          message: undefined,
        };
      }),
    );
  }, []);

  // ---- リネーム実行 ----
  const doRename = useCallback(async () => {
    setBusy(true);
    try {
      const res = await api.executeRenames(
        changing.map((r) => ({ fileId: r.file.id, path: r.file.path, newName: r.newName, fileKey: r.file.fileKey ?? null })),
        preset?.name ?? "",
      );
      const byId = new Map(res.outcomes.map((x) => [x.fileId, x]));
      const fresh = await freshEntries(res.outcomes.flatMap((x) => (x.to ? [x.to] : [])));
      setRows((prev) =>
        prev.map((r) => {
          const out = byId.get(r.file.id);
          if (!out) return r;
          if (out.to) {
            const name = baseName(out.to);
            const file = withFresh({ ...r.file, path: out.to, name }, fresh);
            return { ...r, file, status: "done", newName: name, checked: false, message: undefined };
          }
          return { ...r, status: "error", message: out.error ?? "リネームに失敗しました", checked: true };
        }),
      );
      const ok = res.outcomes.filter((x) => x.to).length;
      const ng = res.outcomes.filter((x) => !x.to);
      if (ng.length === 0) {
        o.current.onStatus(`${ok} 件をリネームしました。「ツール」メニューの「履歴と元に戻す」から元に戻せます。`);
      } else {
        o.current.onStatus(`${ok} 件をリネームし、${ng.length} 件は失敗しました。`);
        const lines = ng.slice(0, 8).map((x) => `${baseName(x.from)}: ${x.error ?? "不明なエラー"}`);
        o.current.onMessage({
          kind: "error",
          title: "リネームの失敗",
          text: `${ok} 件をリネームし、${ng.length} 件は失敗しました。\n\n${lines.join("\n")}${ng.length > 8 ? `\nほか ${ng.length - 8} 件` : ""}`,
        });
      }
      if (res.historyError) {
        o.current.onMessage({ kind: "warn", title: "履歴の保存", text: res.historyError });
      }
      o.current.onHistoryChanged();
    } catch (e) {
      o.current.onMessage({ kind: "error", title: "リネームの失敗", text: `リネームを実行できませんでした。\n${errorMessage(e)}` });
    } finally {
      setBusy(false);
    }
  }, [changing, preset]);

  return {
    rows,
    sel,
    setSel,
    editingId,
    setEditingId,
    running,
    busy,
    dragOver,
    runUsage,
    pickFiles,
    pickFolders,
    start,
    cancel,
    setName,
    setChecked,
    toggleAllChecked,
    removeSelected,
    clearAll,
    applyUndo,
    selectAll,
    canEdit,
    issueMap,
    changing,
    blocking,
    counts,
    selectableCount,
    allChecked,
    doRename,
    settings,
  };
}
