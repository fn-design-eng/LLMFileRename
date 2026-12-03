import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errorMessage } from "./api";
import type { AppState, ConnectionSettings, ModelCatalog, RulePreset } from "./types";
import { useFileList } from "./useFileList";
import { MenuBar, PopupMenu, type MenuDef, type MenuEntry } from "./components/Menu";
import Toolbar, { type ToolAction } from "./components/Toolbar";
import FileList from "./components/FileList";
import DetailPane from "./components/DetailPane";
import { runTotalText } from "./usage";
import RulesDialog from "./components/RulesDialog";
import SettingsDialog from "./components/SettingsDialog";
import HistoryDialog from "./components/HistoryDialog";
import { AboutDialog, RenameConfirmDialog } from "./components/SmallDialogs";
import { MessageBox, type MessageSpec } from "./components/Dialog";
import { PROVIDER_LABELS } from "./components/ui";
import { BUSINESS, PRODUCT_NAME } from "./edition";
import LicenseDialog from "./components/LicenseDialog";
import UsageDialog from "./components/UsageDialog";
import TitleBar from "./components/TitleBar";

type DialogName = "rules" | "settings" | "history" | "about" | "licenses" | "usage" | "rename" | null;

export default function App() {
  const [initial, setInitial] = useState<AppState | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setLoadError(null);
      setInitial(await api.getState());
    } catch (e) {
      setLoadError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // 画面と本体の版が食い違うのはビルドの誤り。どちらの接続先も使わせない。
  if (initial && initial.business !== BUSINESS) {
    return (
      <div className="app">
        <div className="boot">
          <p>画面と本体の版（通常版・Business 版）が食い違っているため、起動できません。</p>
          <p className="error-text">配布されたアーカイブから入れ直してください。</p>
        </div>
      </div>
    );
  }
  if (initial) return <Shell initial={initial} />;
  return (
    <div className="app">
      <div className="boot">
        {loadError ? (
          <>
            <p>設定を読み込めませんでした。</p>
            <p className="error-text">{loadError}</p>
            <button type="button" className="btn" onClick={load}>
              再読み込み
            </button>
          </>
        ) : (
          <p>読み込み中…</p>
        )}
      </div>
    </div>
  );
}

function Shell({ initial }: { initial: AppState }) {
  const [settings, setSettings] = useState<ConnectionSettings>(initial.settings);
  // ツールバーで選ぶ「今回の実行で使う」モデルと推論強度。起動時は接続先の規定。この起動中だけ有効。
  const [runModel, setRunModel] = useState<string | null>(initial.settings.defaults?.[initial.settings.provider]?.model ?? null);
  const [runEffort, setRunEffort] = useState<string | null>(initial.settings.defaults?.[initial.settings.provider]?.effort ?? null);
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [presets, setPresets] = useState<RulePreset[]>(initial.presets);
  const [presetId, setPresetId] = useState(initial.selectedPresetId || initial.presets[0]?.id || "");
  const [recursive, setRecursive] = useState(true);
  const [dialog, setDialog] = useState<DialogName>(null);
  const [msg, setMsg] = useState<MessageSpec | null>(null);
  const [statusText, setStatusText] = useState<string | null>(null);
  const [historyKey, setHistoryKey] = useState(0);
  const [ctx, setCtx] = useState<{ x: number; y: number } | null>(null);
  const [detailHeight, setDetailHeight] = useState(230);
  const mainRef = useRef<HTMLDivElement>(null);

  const modalOpen = dialog !== null || msg !== null;
  const preset = presets.find((p) => p.id === presetId) ?? presets[0] ?? null;

  const showMessage = useCallback((m: MessageSpec) => setMsg(m), []);
  const onStatus = useCallback((t: string | null) => setStatusText(t), []);
  const onHistoryChanged = useCallback(() => setHistoryKey((k) => k + 1), []);

  const runSettings = useMemo<ConnectionSettings>(() => ({ ...settings, model: runModel, effort: runEffort }), [settings, runModel, runEffort]);

  // 現在の接続先の保存済みモデル一覧。新しい値が届くまで前の値を保つ（ちらつき防止）。
  const reloadCatalog = useCallback(() => {
    api
      .cachedModels(settings)
      .then((c) => setCatalog(c?.catalog ?? null))
      .catch(() => undefined);
  }, [settings]);
  useEffect(() => {
    reloadCatalog();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settings.provider, settings.bedrock.profile, settings.bedrock.region]);
  useEffect(() => {
    if (dialog === null) reloadCatalog();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dialog]);

  const changeModel = (id: string | null) => {
    setRunModel(id);
    const m = catalog?.models.find((x) => x.id === id);
    if (!m || (runEffort && !m.efforts.includes(runEffort))) setRunEffort(null);
  };

  const list = useFileList({
    settings: runSettings,
    preset,
    recursive,
    dropEnabled: !modalOpen,
    onStatus,
    onMessage: showMessage,
    onHistoryChanged,
  });
  const { rows, sel, running, busy } = list;

  // ---- ルール・設定の保存 ----
  const selectPreset = (id: string) => {
    setPresetId(id);
    api.savePresets(presets, id).catch(() => undefined);
  };
  const applyPresets = async (next: RulePreset[], activeId: string) => {
    await api.savePresets(next, activeId);
    setPresets(next);
    setPresetId(activeId);
  };
  const applySettings = async (s: ConnectionSettings) => {
    await api.saveSettings(s);
    setSettings(s);
    // ツールバーの現在値も、使う接続先の新しい規定に合わせる
    setRunModel(s.defaults[s.provider].model);
    setRunEffort(s.defaults[s.provider].effort);
  };

  // ---- コマンド ----
  const focusRow = rows.find((r) => r.file.id === sel.focus) ?? rows.find((r) => sel.ids.has(r.file.id)) ?? null;

  const beginRename = () => {
    if (sel.focus && list.canEdit(sel.focus)) list.setEditingId(sel.focus);
    else setStatusText("名前を変更できるのは、命名案のある行（または リネームに失敗した行）です。");
  };

  /** フォーカス行のファイルを開く（reveal ならフォルダを開いて選択）。 */
  const openHelp = () => {
    api.openHelp().catch((e) => showMessage({ kind: "error", title: "ヘルプ", text: errorMessage(e) }));
  };
  const openFocused = (reveal: boolean) => {
    if (!focusRow) return;
    api.openPath(focusRow.file.path, reveal).catch((e) =>
      showMessage({ kind: "error", title: reveal ? "フォルダを開く" : "ファイルを開く", text: errorMessage(e) }),
    );
  };

  const requestRename = () => {
    if (running || busy) return;
    if (list.changing.length === 0) {
      setStatusText("リネーム対象がありません。命名案を作成し、リネームする行にチェックを付けてください。");
      return;
    }
    if (list.blocking.length > 0) {
      showMessage({
        kind: "warn",
        title: "リネームを実行",
        text: `チェックした行のうち ${list.blocking.length} 件に、使えない文字・予約名・重複などの問題があります。\n該当する行の「新しい名前」を直してから実行してください。`,
      });
      return;
    }
    setDialog("rename");
  };

  const quit = async () => {
    try {
      await getCurrentWindow().close();
    } catch {
      window.close();
    }
  };

  const noRows = rows.length === 0;
  const hasSel = sel.ids.size > 0;
  const idle = !running && !busy;

  // ---- キーボードショートカット（ウィンドウ全体） ----
  const actions = useRef({ list, beginRename, requestRename, openFocused, openHelp, modalOpen, running, hasSel, idle });
  actions.current = { list, beginRename, requestRename, openFocused, openHelp, modalOpen, running, hasSel, idle };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const a = actions.current;
      if (e.key === "F1") {
        // ダイアログの中の F1 は、ダイアログがそのページのヘルプを開く。
        e.preventDefault();
        if (!a.modalOpen) a.openHelp();
        return;
      }
      if (a.modalOpen) return;
      const t = e.target as HTMLElement;
      const inField = !!t.closest("input, textarea, select, [contenteditable='true']");
      const inList = !!t.closest(".lv") || t === document.body || t === document.documentElement;
      const ctrl = e.ctrlKey || e.metaKey;
      if (e.key === "F5") {
        e.preventDefault();
        if (a.idle) void a.list.start();
      } else if (ctrl && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "o") {
        e.preventDefault();
        if (a.idle) void a.list.pickFiles();
      } else if (e.key === "Escape" && a.running && !inField) {
        e.preventDefault();
        void a.list.cancel();
      } else if (ctrl && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "a" && !inField) {
        e.preventDefault();
        a.list.selectAll();
      } else if (e.key === "Enter" && !ctrl && !e.altKey && !inField && inList) {
        e.preventDefault();
        a.openFocused(e.shiftKey);
      } else if (e.key === "F2" && !inField && inList) {
        e.preventDefault();
        a.beginRename();
      } else if (e.key === "Delete" && !inField && inList) {
        if (a.idle && a.hasSel) {
          e.preventDefault();
          a.list.removeSelected();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // 画面の既定の右クリックメニューは出さない
  useEffect(() => {
    const onCtx = (e: MouseEvent) => {
      if (!(e.target as HTMLElement).closest("input, textarea")) e.preventDefault();
    };
    window.addEventListener("contextmenu", onCtx);
    return () => window.removeEventListener("contextmenu", onCtx);
  }, []);

  // ---- メニュー ----
  const menus: MenuDef[] = [
    {
      id: "file",
      label: "ファイル",
      key: "F",
      items: [
        { id: "add-files", label: "ファイルを追加…", shortcut: "Ctrl+O", disabled: !idle, onSelect: () => void list.pickFiles() },
        { id: "add-folder", label: "フォルダを追加…", disabled: !idle, onSelect: () => void list.pickFolders() },
        { type: "sep", id: "f-s0" },
        { id: "open", label: "開く", shortcut: "Enter", disabled: !focusRow, onSelect: () => openFocused(false) },
        { id: "reveal", label: "フォルダを開く", shortcut: "Shift+Enter", disabled: !focusRow, onSelect: () => openFocused(true) },
        { id: "recursive", label: "フォルダ内のサブフォルダも含める", checked: recursive, onSelect: () => setRecursive((v) => !v) },
        { type: "sep", id: "s1" },
        { id: "clear", label: "一覧を空にする", disabled: !idle || noRows, onSelect: list.clearAll },
        { type: "sep", id: "s2" },
        { id: "quit", label: "終了", onSelect: () => void quit() },
      ],
    },
    {
      id: "edit",
      label: "編集",
      key: "E",
      items: [
        { id: "select-all", label: "すべて選択", shortcut: "Ctrl+A", disabled: noRows, onSelect: list.selectAll },
        { id: "rename", label: "名前を変更", shortcut: "F2", disabled: !focusRow || !list.canEdit(focusRow.file.id), onSelect: beginRename },
        { id: "remove", label: "一覧から外す", shortcut: "Delete", disabled: !idle || !hasSel, onSelect: list.removeSelected },
      ],
    },
    {
      id: "rules",
      label: "ルール",
      key: "R",
      items: [
        { id: "edit-rules", label: "ルールの編集…", disabled: running, onSelect: () => setDialog("rules") },
        { type: "sep", id: "s3" },
        ...presets.map<MenuEntry>((p) => ({
          id: `preset-${p.id}`,
          label: p.name || "（名前なし）",
          checked: p.id === preset?.id,
          radio: true,
          disabled: running,
          onSelect: () => selectPreset(p.id),
        })),
      ],
    },
    {
      id: "tools",
      label: "ツール",
      key: "T",
      items: [
        { id: "start", label: "命名案を作成", shortcut: "F5", disabled: !idle || noRows, onSelect: () => void list.start() },
        { id: "cancel", label: "中止", shortcut: "Esc", disabled: !running, onSelect: () => void list.cancel() },
        { type: "sep", id: "s4" },
        { id: "do-rename", label: "リネームを実行…", disabled: !idle || list.changing.length === 0, onSelect: requestRename },
        { type: "sep", id: "s5" },
        { id: "settings", label: "接続の設定…", onSelect: () => setDialog("settings") },
        { id: "history", label: "履歴と元に戻す…", onSelect: () => setDialog("history") },
        { id: "usage", label: "使用量の内訳…", disabled: list.runUsage.calls === 0, onSelect: () => setDialog("usage") },
      ],
    },
    {
      id: "help",
      label: "ヘルプ",
      key: "H",
      items: [
        { id: "help-contents", label: "ヘルプの目次", shortcut: "F1", onSelect: openHelp },
        { type: "sep", id: "h-s1" },
        { id: "about", label: "バージョン情報…", onSelect: () => setDialog("about") },
      ],
    },
  ];

  const contextItems: MenuEntry[] = [
    { id: "c-open", label: "開く", shortcut: "Enter", disabled: !focusRow, onSelect: () => openFocused(false) },
    { id: "c-reveal", label: "フォルダを開く", shortcut: "Shift+Enter", disabled: !focusRow, onSelect: () => openFocused(true) },
    { type: "sep", id: "c-s0" },
    { id: "c-rename", label: "名前を変更", shortcut: "F2", disabled: !focusRow || !list.canEdit(focusRow.file.id), onSelect: beginRename },
    { id: "c-remove", label: "一覧から外す", shortcut: "Delete", disabled: !idle || !hasSel, onSelect: list.removeSelected },
    { type: "sep", id: "c-s1" },
    {
      id: "c-redo",
      label: "命名案を作り直す",
      disabled: !idle || !hasSel,
      onSelect: () => void list.start(new Set(sel.ids)),
    },
  ];

  // ---- ツールバー ----
  const tools: Array<ToolAction | null> = [
    { id: "add-files", label: "ファイルを追加", icon: "addFile", title: "ファイルを追加 (Ctrl+O)", disabled: !idle, onClick: () => void list.pickFiles() },
    { id: "add-folder", label: "フォルダを追加", icon: "addFolder", title: "フォルダを追加", disabled: !idle, onClick: () => void list.pickFolders() },
    { id: "clear", label: "一覧をクリア", icon: "clear", title: "一覧を空にする（ファイルは削除しません）", disabled: !idle || noRows, onClick: list.clearAll },
    null,
    { id: "start", label: "命名案を作成", icon: "play", title: "命名案を作成 (F5)", disabled: !idle || noRows, onClick: () => void list.start() },
    { id: "cancel", label: "中止", icon: "stop", title: "中止 (Esc)", disabled: !running, onClick: () => void list.cancel() },
    null,
    { id: "rename", label: "リネーム実行", icon: "rename", title: "チェックした行をリネーム", disabled: !idle || list.changing.length === 0, onClick: requestRename },
    null,
    { id: "rules", label: "ルール編集", icon: "rules", title: "ルールの編集", disabled: running, onClick: () => setDialog("rules") },
    { id: "settings", label: "接続設定", icon: "settings", title: "接続の設定", onClick: () => setDialog("settings") },
    { id: "history", label: "履歴", icon: "history", title: "履歴と元に戻す", onClick: () => setDialog("history") },
  ];

  // ---- 詳細ペインの高さ変更 ----
  const clampHeight = (h: number) => {
    const total = mainRef.current?.clientHeight ?? 600;
    return Math.max(60, Math.min(h, total - 120));
  };
  const onSplitDown = (e: React.PointerEvent) => {
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const startY = e.clientY;
    const startH = detailHeight;
    const onMove = (ev: PointerEvent) => setDetailHeight(clampHeight(startH + startY - ev.clientY));
    const onUp = () => {
      el.removeEventListener("pointermove", onMove);
      el.removeEventListener("pointerup", onUp);
      el.removeEventListener("pointercancel", onUp);
    };
    el.addEventListener("pointermove", onMove);
    el.addEventListener("pointerup", onUp);
    el.addEventListener("pointercancel", onUp);
  };
  const onSplitKey = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowUp") setDetailHeight((h) => clampHeight(h + 16));
    else if (e.key === "ArrowDown") setDetailHeight((h) => clampHeight(h - 16));
    else return;
    e.preventDefault();
  };

  // ---- ステータスバー ----
  const c = list.counts;
  const countText = c.total === 0 ? "ファイルなし" : `${c.total} 件中 ${c.proposed} 件に命名案・失敗 ${c.failed} 件`;
  const progressText = running ? `処理中: 完了 ${c.proposed + c.failed} / ${c.proposed + c.failed + c.busy} 件（Esc で中止）` : null;
  const leftText = progressText ?? (busy ? "リネームを実行しています…" : (statusText ?? "準備完了"));

  const selectedCount = sel.ids.size;
  const detailRow = focusRow;

  const confirmRows = useMemo(() => list.changing, [list.changing]);

  return (
    <div className="app">
      <TitleBar title={preset?.name ? `${PRODUCT_NAME} - ${preset.name}` : PRODUCT_NAME} />
      <MenuBar menus={menus} suspended={modalOpen} />
      <Toolbar
        actions={tools}
        presets={presets}
        presetId={preset?.id ?? ""}
        presetDisabled={running}
        onPreset={selectPreset}
        catalog={catalog}
        model={runModel}
        effort={runEffort}
        onModel={changeModel}
        onEffort={setRunEffort}
        onOpenSettings={() => setDialog("settings")}
      />

      <div className="main" ref={mainRef}>
        <div className="list-area">
          <FileList
            rows={rows}
            sel={sel}
            setSel={list.setSel}
            editingId={list.editingId}
            setEditingId={list.setEditingId}
            issueMap={list.issueMap}
            running={running}
            dragOver={list.dragOver}
            canEdit={list.canEdit}
            allChecked={list.allChecked}
            selectableCount={list.selectableCount}
            onToggleAll={list.toggleAllChecked}
            onChecked={list.setChecked}
            onName={list.setName}
            onContext={(x, y) => setCtx({ x, y })}
            onOpen={() => openFocused(false)}
          />
        </div>
        <div
          className="splitter"
          role="separator"
          aria-orientation="horizontal"
          aria-label="詳細ペインの高さ（上下キーで変更）"
          aria-valuenow={detailHeight}
          tabIndex={0}
          onPointerDown={onSplitDown}
          onKeyDown={onSplitKey}
        />
        <div className="detail-area" style={{ height: detailHeight }}>
          <DetailPane usdJpy={settings.pricing.usdJpy} row={detailRow} issues={detailRow ? list.issueMap.get(detailRow.file.id) : undefined} selectedCount={selectedCount} />
        </div>
      </div>

      <div className="statusbar" role="status" aria-live="polite">
        <div className="sb-panel sb-grow" title={leftText}>
          {leftText}
        </div>
        <div className="sb-panel">{countText}</div>
        <div className="sb-panel" title="接続先">
          {PROVIDER_LABELS[settings.provider]}
        </div>
        <div className="sb-panel" title={runModel ?? ""}>
          モデル: {runModel ? (catalog?.models.find((m) => m.id === runModel)?.name ?? runModel) : catalog ? "既定" : "未取得"}
        </div>
        <div className="sb-panel">推論強度: {runEffort ?? "既定"}</div>
        {list.runUsage.calls > 0 && (
          <div
            className="sb-panel"
            title="ダブルクリックで使用量の内訳を表示"
            // 押したときにフォーカスを移さない（閉じたあと、元の場所にフォーカスを戻せるように）
            onMouseDown={(e) => e.preventDefault()}
            onDoubleClick={() => setDialog("usage")}
          >
            {runTotalText(list.runUsage, settings.pricing.usdJpy)}
          </div>
        )}
        <div className="sb-panel">v{initial.version}</div>
      </div>

      {ctx && <PopupMenu x={ctx.x} y={ctx.y} items={contextItems} label="一覧のメニュー" onClose={() => setCtx(null)} />}

      {dialog === "rules" && (
        <RulesDialog
          presets={presets}
          activeId={preset?.id ?? ""}
          onApply={applyPresets}
          onClose={() => setDialog(null)}
          onMessage={showMessage}
          onStatus={onStatus}
        />
      )}
      {dialog === "settings" && (
        <SettingsDialog settings={settings} onApply={applySettings} onClose={() => setDialog(null)} onMessage={showMessage} />
      )}
      {dialog === "history" && (
        <HistoryDialog refreshKey={historyKey} onClose={() => setDialog(null)} onMessage={showMessage} onStatus={onStatus} onUndone={list.applyUndo} />
      )}
      {dialog === "usage" && (
        <UsageDialog usage={list.runUsage} usdJpy={settings.pricing.usdJpy} onClose={() => setDialog(null)} />
      )}
      {dialog === "about" && <AboutDialog version={initial.version} onClose={() => setDialog(null)} onLicenses={() => setDialog("licenses")} />}
      {dialog === "licenses" && <LicenseDialog onClose={() => setDialog("about")} />}
      {dialog === "rename" && (
        <RenameConfirmDialog
          rows={confirmRows}
          onOk={() => {
            setDialog(null);
            void list.doRename();
          }}
          onCancel={() => setDialog(null)}
        />
      )}
      {msg && <MessageBox kind={msg.kind} title={msg.title} text={msg.text} onOk={() => setMsg(null)} />}
    </div>
  );
}
