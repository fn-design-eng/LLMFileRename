import { useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, errorMessage } from "../api";
import type { DateFallback, NamingExample, RulePreset } from "../types";
import { Banner, ConfirmDialog } from "./ui";

interface Props {
  presets: RulePreset[];
  selectedId: string;
  dirty: boolean;
  onChange: (presets: RulePreset[], selectedId: string) => void;
  onSave: () => Promise<void>;
}

export function newId(): string {
  try {
    return crypto.randomUUID();
  } catch {
    return `p-${Date.now()}-${Math.random().toString(16).slice(2)}`;
  }
}

const FALLBACK_LABELS: Record<DateFallback, string> = {
  modified: "ファイルの更新日を使う",
  omit: "日付の項目を省く",
  unknown: "「日付不明」と書く",
};

export default function RulesView({ presets, selectedId, dirty, onChange, onSave }: Props) {
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [preview, setPreview] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [saving, setSaving] = useState(false);

  const current = presets.find((p) => p.id === selectedId) ?? presets[0];

  const update = (patch: Partial<RulePreset>) => {
    if (!current) return;
    onChange(
      presets.map((p) => (p.id === current.id ? { ...p, ...patch } : p)),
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
    onChange([...presets, p], p.id);
  };

  const duplicate = () => {
    if (!current) return;
    const p: RulePreset = {
      ...current,
      id: newId(),
      name: `${current.name} のコピー`,
      examples: current.examples.map((x) => ({ ...x })),
    };
    onChange([...presets, p], p.id);
  };

  const remove = () => {
    if (!current) return;
    const next = presets.filter((p) => p.id !== current.id);
    setConfirmDelete(false);
    onChange(next, next[0]?.id ?? "");
  };

  const doImport = async () => {
    try {
      setError(null);
      const path = await open({
        multiple: false,
        directory: false,
        title: "ルールを読み込む",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!path || Array.isArray(path)) return;
      const imported = await api.importPresets(path);
      const ids = new Set(presets.map((p) => p.id));
      const fixed = imported.map((p) => (ids.has(p.id) || !p.id ? { ...p, id: newId() } : p));
      onChange([...presets, ...fixed], fixed[0]?.id ?? selectedId);
      setNotice(`${fixed.length} 件のルールを読み込みました。「保存」を押すと確定します。`);
    } catch (e) {
      setError(`読み込めませんでした: ${errorMessage(e)}`);
    }
  };

  const doExport = async () => {
    try {
      setError(null);
      const path = await save({
        title: "ルールを書き出す",
        defaultPath: "naming-rules.json",
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!path) return;
      await api.exportPresets(path, presets);
      setNotice("ルールを書き出しました。");
    } catch (e) {
      setError(`書き出せませんでした: ${errorMessage(e)}`);
    }
  };

  const doPreview = async () => {
    if (!current) return;
    try {
      setError(null);
      setPreview(await api.previewPrompt(null, current));
    } catch (e) {
      setError(`プレビューを作成できませんでした: ${errorMessage(e)}`);
    }
  };

  const doSave = async () => {
    setSaving(true);
    try {
      setError(null);
      await onSave();
      setNotice("ルールを保存しました。");
    } catch (e) {
      setError(`保存できませんでした: ${errorMessage(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const setExample = (i: number, patch: Partial<NamingExample>) => {
    if (!current) return;
    update({ examples: current.examples.map((x, j) => (j === i ? { ...x, ...patch } : x)) });
  };

  const nameEmpty = current ? current.name.trim() === "" : false;
  const templateEmpty = current ? current.template.trim() === "" : false;

  return (
    <div className="stack">
      {error && (
        <Banner kind="error" title="エラー" onClose={() => setError(null)}>
          {error}
        </Banner>
      )}
      {notice && (
        <Banner kind="success" onClose={() => setNotice(null)}>
          {notice}
        </Banner>
      )}
      {dirty && (
        <Banner kind="warn">保存していない変更があります。「保存」を押してください（保存前でも「リネーム」タブでは変更後のルールが使われます）。</Banner>
      )}

      <div className="row">
        <button type="button" className="btn" onClick={doSave} disabled={saving || !dirty || nameEmpty || templateEmpty}>
          保存
        </button>
        <button type="button" className="btn outline" onClick={doImport}>
          JSON を読み込む
        </button>
        <button type="button" className="btn outline" onClick={doExport} disabled={presets.length === 0}>
          JSON に書き出す
        </button>
      </div>

      <div className="split">
        <nav aria-label="ルール一覧" className="stack">
          <ul className="list">
            {presets.map((p) => (
              <li key={p.id}>
                <button type="button" aria-current={p.id === current?.id} onClick={() => onChange(presets, p.id)}>
                  {p.name || "（名前なし）"}
                </button>
              </li>
            ))}
          </ul>
          <div className="row">
            <button type="button" className="btn outline small" onClick={add}>
              追加
            </button>
            <button type="button" className="btn outline small" onClick={duplicate} disabled={!current}>
              複製
            </button>
            <button type="button" className="btn danger outline small" onClick={() => setConfirmDelete(true)} disabled={!current || presets.length <= 1}>
              削除
            </button>
          </div>
        </nav>

        {current ? (
          <form className="stack" onSubmit={(e) => e.preventDefault()} aria-label="ルールの編集">
            <div className="field">
              <label htmlFor="r-name">名前（必須）</label>
              <input
                id="r-name"
                className="input"
                value={current.name}
                aria-invalid={nameEmpty || undefined}
                onChange={(e) => update({ name: e.target.value })}
              />
              {nameEmpty && <span className="error-text">名前を入力してください</span>}
            </div>
            <div className="field">
              <label htmlFor="r-desc">説明</label>
              <input id="r-desc" className="input" value={current.description} onChange={(e) => update({ description: e.target.value })} />
            </div>
            <div className="field">
              <label htmlFor="r-template">書式（必須）</label>
              <input
                id="r-template"
                className="input mono"
                value={current.template}
                aria-describedby="r-template-hint"
                aria-invalid={templateEmpty || undefined}
                onChange={(e) => update({ template: e.target.value })}
              />
              <span id="r-template-hint" className="hint">
                例: {"{日付}_{取引先}_{件名}"}。波括弧の項目は LLM がファイルの中身から埋めます。
              </span>
              {templateEmpty && <span className="error-text">書式を入力してください</span>}
            </div>
            <div className="grid-2">
              <div className="field">
                <label htmlFor="r-datefmt">日付の形式</label>
                <input
                  id="r-datefmt"
                  className="input mono"
                  list="date-formats"
                  value={current.dateFormat}
                  onChange={(e) => update({ dateFormat: e.target.value })}
                />
                <datalist id="date-formats">
                  <option value="yyyyMMdd" />
                  <option value="yyyy-MM-dd" />
                  <option value="yyMMdd" />
                  <option value="yyyyMM" />
                  <option value="yyyy年M月d日" />
                </datalist>
              </div>
              <div className="field">
                <label htmlFor="r-fallback">日付が中身にないとき</label>
                <select
                  id="r-fallback"
                  className="select"
                  value={current.dateFallback}
                  onChange={(e) => update({ dateFallback: e.target.value as DateFallback })}
                >
                  {(Object.keys(FALLBACK_LABELS) as DateFallback[]).map((k) => (
                    <option key={k} value={k}>
                      {FALLBACK_LABELS[k]}
                    </option>
                  ))}
                </select>
              </div>
              <div className="field">
                <label htmlFor="r-sep">区切り文字</label>
                <input id="r-sep" className="input mono" value={current.separator} onChange={(e) => update({ separator: e.target.value })} />
              </div>
              <div className="field">
                <label htmlFor="r-max">最大文字数（拡張子を除く）</label>
                <input
                  id="r-max"
                  className="input"
                  type="number"
                  min={1}
                  max={200}
                  value={current.maxLength}
                  onChange={(e) => update({ maxLength: Math.max(1, Math.min(200, Number(e.target.value) || 1)) })}
                />
              </div>
            </div>
            <label className="check">
              <input type="checkbox" checked={current.replaceSpaces} onChange={(e) => update({ replaceSpaces: e.target.checked })} />
              空白を区切り文字に置き換える
            </label>
            <div className="field">
              <label htmlFor="r-instr">追加の指示</label>
              <textarea
                id="r-instr"
                className="textarea"
                value={current.instructions}
                onChange={(e) => update({ instructions: e.target.value })}
              />
              <span className="hint">例: 金額は含めない。取引先名は株式会社を省く。</span>
            </div>

            <fieldset style={{ border: 0, padding: 0, margin: 0 }} className="stack">
              <legend style={{ fontWeight: 700, padding: 0 }}>命名例</legend>
              <span className="hint">例を数件入れると、LLM が書式をつかみやすくなります。</span>
              {current.examples.length > 0 && (
                <div className="table-wrap">
                  <table className="table">
                    <caption className="sr-only">命名例</caption>
                    <thead>
                      <tr>
                        <th scope="col">どんな中身か</th>
                        <th scope="col">ファイル名（拡張子なし）</th>
                        <th scope="col">
                          <span className="sr-only">操作</span>
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {current.examples.map((ex, i) => (
                        <tr key={i}>
                          <td>
                            <input
                              className="input"
                              aria-label={`命名例 ${i + 1} の中身`}
                              value={ex.content}
                              onChange={(e) => setExample(i, { content: e.target.value })}
                            />
                          </td>
                          <td>
                            <input
                              className="input mono"
                              aria-label={`命名例 ${i + 1} のファイル名`}
                              value={ex.filename}
                              onChange={(e) => setExample(i, { filename: e.target.value })}
                            />
                          </td>
                          <td>
                            <button
                              type="button"
                              className="btn text small"
                              aria-label={`命名例 ${i + 1} を削除`}
                              onClick={() => update({ examples: current.examples.filter((_, j) => j !== i) })}
                            >
                              削除
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
              <div>
                <button type="button" className="btn outline small" onClick={() => update({ examples: [...current.examples, { content: "", filename: "" }] })}>
                  命名例を追加
                </button>
              </div>
            </fieldset>

            <div className="stack">
              <div className="row">
                <h3 className="grow">LLM に送るプロンプトのプレビュー</h3>
                <button type="button" className="btn outline small" onClick={doPreview}>
                  プレビューを更新
                </button>
              </div>
              {preview !== null && (
                <pre className="prompt-preview" tabIndex={0} aria-label="プロンプトのプレビュー">
                  {preview}
                </pre>
              )}
            </div>
          </form>
        ) : (
          <p>ルールがありません。「追加」で作成してください。</p>
        )}
      </div>

      {confirmDelete && current && (
        <ConfirmDialog
          title="ルールの削除"
          confirmLabel="削除する"
          danger
          onConfirm={remove}
          onCancel={() => setConfirmDelete(false)}
        >
          ルール「{current.name}」を削除します。「保存」を押すまで確定しません。
        </ConfirmDialog>
      )}
    </div>
  );
}
