import { useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, errorMessage } from "../api";
import type { DateFallback, NamingExample, RulePreset } from "../types";
import { Dialog, MessageBox, type MessageSpec } from "./Dialog";
import { newId } from "./ui";

const FALLBACK_LABELS: Record<DateFallback, string> = {
  modified: "ファイルの更新日を使う",
  omit: "日付の項目を省く",
  unknown: "「日付不明」と書く",
};

interface Props {
  presets: RulePreset[];
  activeId: string;
  /** 保存して反映する。失敗したら例外を投げる。 */
  onApply: (presets: RulePreset[], activeId: string) => Promise<void>;
  onClose: () => void;
  onMessage: (m: MessageSpec) => void;
  onStatus: (text: string) => void;
}

export default function RulesDialog(props: Props) {
  const [draft, setDraft] = useState<RulePreset[]>(() => props.presets.map((p) => ({ ...p, examples: p.examples.map((x) => ({ ...x })) })));
  const [currentId, setCurrentId] = useState(props.activeId);
  const [dirty, setDirty] = useState(false);
  const [preview, setPreview] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [saving, setSaving] = useState(false);

  const current = draft.find((p) => p.id === currentId) ?? draft[0];
  const invalid = draft.some((p) => p.name.trim() === "" || p.template.trim() === "");

  const change = (next: RulePreset[], id: string) => {
    setDraft(next);
    setCurrentId(id);
    setDirty(true);
  };
  const update = (patch: Partial<RulePreset>) => {
    if (!current) return;
    change(
      draft.map((p) => (p.id === current.id ? { ...p, ...patch } : p)),
      current.id,
    );
  };

  const add = () => {
    const p: RulePreset = {
      id: newId(),
      name: "新しいルール",
      description: "",
      template: "{日付}_{件名}",
      dateFormat: "yyyyMMdd",
      dateFallback: "modified",
      separator: "_",
      maxLength: 80,
      replaceSpaces: true,
      instructions: "",
      examples: [],
    };
    change([...draft, p], p.id);
  };

  const duplicate = () => {
    if (!current) return;
    const p: RulePreset = {
      ...current,
      id: newId(),
      name: `${current.name} のコピー`,
      examples: current.examples.map((x) => ({ ...x })),
    };
    change([...draft, p], p.id);
  };

  const remove = () => {
    if (!current) return;
    const next = draft.filter((p) => p.id !== current.id);
    setConfirmDelete(false);
    change(next, next[0]?.id ?? "");
  };

  const doImport = async () => {
    try {
      const path = await open({
        multiple: false,
        directory: false,
        title: "ルールを読み込む",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!path || Array.isArray(path)) return;
      const imported = await api.importPresets(path);
      const ids = new Set(draft.map((p) => p.id));
      const fixed = imported.map((p) => (ids.has(p.id) || !p.id ? { ...p, id: newId() } : p));
      change([...draft, ...fixed], fixed[0]?.id ?? currentId);
      setStatus(`${fixed.length} 件のルールを読み込みました。OK か適用で確定します。`);
    } catch (e) {
      props.onMessage({ kind: "error", title: "ルールの読み込み", text: `読み込めませんでした。\n${errorMessage(e)}` });
    }
  };

  const doExport = async () => {
    try {
      const path = await save({
        title: "ルールを書き出す",
        defaultPath: "naming-rules.json",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!path) return;
      await api.exportPresets(path, draft);
      setStatus("ルールを書き出しました。");
    } catch (e) {
      props.onMessage({ kind: "error", title: "ルールの書き出し", text: `書き出せませんでした。\n${errorMessage(e)}` });
    }
  };

  const doPreview = async () => {
    if (!current) return;
    try {
      setPreview(await api.previewPrompt(null, current));
    } catch (e) {
      props.onMessage({ kind: "error", title: "プロンプトのプレビュー", text: `プレビューを作成できませんでした。\n${errorMessage(e)}` });
    }
  };

  const [status, setStatus] = useState<string | null>(null);

  const apply = async (): Promise<boolean> => {
    setSaving(true);
    try {
      const active = draft.some((p) => p.id === props.activeId) ? props.activeId : (draft[0]?.id ?? "");
      await props.onApply(draft, active);
      setDirty(false);
      return true;
    } catch (e) {
      props.onMessage({ kind: "error", title: "ルールの保存", text: `保存できませんでした。\n${errorMessage(e)}` });
      return false;
    } finally {
      setSaving(false);
    }
  };

  const ok = async () => {
    if (invalid || saving) return;
    if (!dirty || (await apply())) props.onClose();
  };

  const setExample = (i: number, patch: Partial<NamingExample>) => {
    if (!current) return;
    update({ examples: current.examples.map((x, j) => (j === i ? { ...x, ...patch } : x)) });
  };

  const onListKey = (e: React.KeyboardEvent) => {
    const i = draft.findIndex((p) => p.id === current?.id);
    let n = -1;
    if (e.key === "ArrowDown") n = Math.min(draft.length - 1, i + 1);
    else if (e.key === "ArrowUp") n = Math.max(0, i - 1);
    else if (e.key === "Home") n = 0;
    else if (e.key === "End") n = draft.length - 1;
    if (n >= 0) {
      e.preventDefault();
      setCurrentId(draft[n].id);
    }
  };

  const nameEmpty = current ? current.name.trim() === "" : false;
  const templateEmpty = current ? current.template.trim() === "" : false;

  return (
    <>
      <Dialog
        title="ルールの編集"
        width={900}
        height={640}
        onClose={props.onClose}
        onEnter={ok}
        footer={
          <>
            <span className="dlg-status">{invalid ? "名前と書式が空のルールがあります。" : (status ?? "")}</span>
            <button type="button" className="btn" onClick={ok} disabled={invalid || saving}>
              OK
            </button>
            <button type="button" className="btn" onClick={props.onClose}>
              キャンセル
            </button>
            <button type="button" className="btn" onClick={() => void apply()} disabled={invalid || saving || !dirty}>
              適用
            </button>
          </>
        }
      >
        <div className="rules">
          <div className="rules-left">
            <label className="field-label" id="rules-list-label">
              ルール一覧
            </label>
            <ul
              className="listbox"
              role="listbox"
              aria-labelledby="rules-list-label"
              tabIndex={0}
              aria-activedescendant={current ? `rule-opt-${current.id}` : undefined}
              onKeyDown={onListKey}
            >
              {draft.map((p) => (
                <li
                  key={p.id}
                  id={`rule-opt-${p.id}`}
                  role="option"
                  aria-selected={p.id === current?.id}
                  className={`lb-item${p.id === current?.id ? " selected" : ""}`}
                  onClick={() => setCurrentId(p.id)}
                >
                  {p.name || "（名前なし）"}
                </li>
              ))}
            </ul>
            <div className="btn-row">
              <button type="button" className="btn small" onClick={add}>
                追加
              </button>
              <button type="button" className="btn small" onClick={duplicate} disabled={!current}>
                複製
              </button>
              <button type="button" className="btn small" onClick={() => setConfirmDelete(true)} disabled={!current || draft.length <= 1}>
                削除
              </button>
            </div>
            <div className="btn-row">
              <button type="button" className="btn small" onClick={doImport}>
                読み込み…
              </button>
              <button type="button" className="btn small" onClick={doExport} disabled={draft.length === 0}>
                書き出し…
              </button>
            </div>
          </div>

          {current ? (
            <form className="rules-right" onSubmit={(e) => e.preventDefault()} aria-label="ルールの編集フォーム">
              <fieldset className="group">
                <legend>基本</legend>
                <div className="form-grid">
                  <label htmlFor="r-name">名前</label>
                  <div>
                    <input id="r-name" className="input" value={current.name} aria-invalid={nameEmpty || undefined} onChange={(e) => update({ name: e.target.value })} />
                    {nameEmpty && <div className="error-text">名前を入力してください</div>}
                  </div>
                  <label htmlFor="r-desc">説明</label>
                  <input id="r-desc" className="input" value={current.description} onChange={(e) => update({ description: e.target.value })} />
                  <label htmlFor="r-template">書式</label>
                  <div>
                    <input
                      id="r-template"
                      className="input mono"
                      value={current.template}
                      aria-describedby="r-template-hint"
                      aria-invalid={templateEmpty || undefined}
                      onChange={(e) => update({ template: e.target.value })}
                    />
                    {templateEmpty ? (
                      <div className="error-text">書式を入力してください</div>
                    ) : (
                      <div id="r-template-hint" className="hint">
                        例: {"{日付}_{取引先}_{件名}"}（波括弧の項目は LLM が中身から埋めます）
                      </div>
                    )}
                  </div>
                  <label htmlFor="r-datefmt">日付の形式</label>
                  <div>
                    <input id="r-datefmt" className="input mono short" list="date-formats" value={current.dateFormat} onChange={(e) => update({ dateFormat: e.target.value })} />
                    <datalist id="date-formats">
                      <option value="yyyyMMdd" />
                      <option value="yyyy-MM-dd" />
                      <option value="yyMMdd" />
                      <option value="yyyyMM" />
                      <option value="yyyy年M月d日" />
                    </datalist>
                  </div>
                  <label htmlFor="r-fallback">日付が無いとき</label>
                  <select id="r-fallback" className="select" value={current.dateFallback} onChange={(e) => update({ dateFallback: e.target.value as DateFallback })}>
                    {(Object.keys(FALLBACK_LABELS) as DateFallback[]).map((k) => (
                      <option key={k} value={k}>
                        {FALLBACK_LABELS[k]}
                      </option>
                    ))}
                  </select>
                  <label htmlFor="r-sep">区切り文字</label>
                  <input id="r-sep" className="input mono short" value={current.separator} onChange={(e) => update({ separator: e.target.value })} />
                  <label htmlFor="r-max">最大文字数</label>
                  <div>
                    <input
                      id="r-max"
                      className="input short"
                      type="number"
                      min={1}
                      max={200}
                      value={current.maxLength}
                      onChange={(e) => update({ maxLength: Math.max(1, Math.min(200, Number(e.target.value) || 1)) })}
                    />
                    <span className="hint"> 拡張子を除く（1〜200）</span>
                  </div>
                  <span />
                  <label className="check">
                    <input type="checkbox" checked={current.replaceSpaces} onChange={(e) => update({ replaceSpaces: e.target.checked })} />
                    空白を区切り文字に置き換える
                  </label>
                </div>
              </fieldset>

              <fieldset className="group">
                <legend>追加の指示</legend>
                <textarea
                  id="r-instr"
                  className="textarea"
                  aria-label="追加の指示"
                  value={current.instructions}
                  onChange={(e) => update({ instructions: e.target.value })}
                />
                <div className="hint">例: 金額は含めない。取引先名は株式会社を省く。</div>
              </fieldset>

              <fieldset className="group">
                <legend>命名例</legend>
                <div className="hint">例を数件入れると、LLM が書式をつかみやすくなります。</div>
                {current.examples.map((ex, i) => (
                  <div className="example-row" key={i}>
                    <input className="input" aria-label={`命名例 ${i + 1} の中身`} placeholder="どんな中身か" value={ex.content} onChange={(e) => setExample(i, { content: e.target.value })} />
                    <input className="input mono" aria-label={`命名例 ${i + 1} のファイル名`} placeholder="ファイル名（拡張子なし）" value={ex.filename} onChange={(e) => setExample(i, { filename: e.target.value })} />
                    <button type="button" className="btn small" aria-label={`命名例 ${i + 1} を削除`} onClick={() => update({ examples: current.examples.filter((_, j) => j !== i) })}>
                      削除
                    </button>
                  </div>
                ))}
                <div>
                  <button type="button" className="btn small" onClick={() => update({ examples: [...current.examples, { content: "", filename: "" }] })}>
                    命名例を追加
                  </button>
                </div>
              </fieldset>

              <fieldset className="group">
                <legend>LLM に送るプロンプトのプレビュー</legend>
                <div>
                  <button type="button" className="btn small" onClick={doPreview}>
                    プレビューを更新
                  </button>
                </div>
                {preview !== null && (
                  <pre className="prompt-preview" tabIndex={0} aria-label="プロンプトのプレビュー">
                    {preview}
                  </pre>
                )}
              </fieldset>
            </form>
          ) : (
            <p className="rules-right">ルールがありません。「追加」で作成してください。</p>
          )}
        </div>
      </Dialog>
      {confirmDelete && current && (
        <MessageBox
          kind="question"
          title="ルールの削除"
          text={`ルール「${current.name}」を削除します。OK か適用を押すまで確定しません。\nよろしいですか？`}
          okLabel="削除"
          onOk={remove}
          onCancel={() => setConfirmDelete(false)}
        />
      )}
    </>
  );
}
