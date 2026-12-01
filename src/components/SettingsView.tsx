import { useState } from "react";
import { api, errorMessage } from "../api";
import type { ConnectionSettings, ModelCatalog, Provider } from "../types";
import { Banner, PROVIDER_LABELS } from "./ui";

interface Props {
  settings: ConnectionSettings;
  dirty: boolean;
  onChange: (s: ConnectionSettings) => void;
  onSave: () => Promise<void>;
}

const PROVIDERS: Provider[] = ["claudeSubscription", "claudeBedrock", "chatGptSubscription"];
const PROVIDER_HINT: Record<Provider, string> = {
  claudeSubscription: "Claude Code に claude.ai のアカウントでサインインしている必要があります（API 料金は発生しません）。",
  claudeBedrock: "AWS SSO プロファイルで Amazon Bedrock を使います。AWS の利用料金が発生します。",
  chatGptSubscription: "Codex CLI に ChatGPT アカウントでサインインしている必要があります（API キーでは使えません）。",
};
const DEFAULT_EFFORTS = ["low", "medium", "high", "xhigh", "max"];

function NumField(props: {
  id: string;
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  onChange: (v: number) => void;
}) {
  const invalid = !(props.value >= props.min && props.value <= props.max);
  return (
    <div className="field">
      <label htmlFor={props.id}>{props.label}</label>
      <input
        id={props.id}
        className="input"
        type="number"
        min={props.min}
        max={props.max}
        value={Number.isFinite(props.value) ? props.value : ""}
        aria-invalid={invalid || undefined}
        aria-describedby={`${props.id}-hint`}
        onChange={(e) => props.onChange(e.target.value === "" ? NaN : Number(e.target.value))}
      />
      <span id={`${props.id}-hint`} className={invalid ? "error-text" : "hint"}>
        {invalid ? `${props.min}〜${props.max} の範囲で入力してください。` : props.hint ?? `${props.min}〜${props.max}`}
      </span>
    </div>
  );
}

export default function SettingsView({ settings, dirty, onChange, onSave }: Props) {
  const [check, setCheck] = useState<{ ok: boolean; message: string } | null>(null);
  const [checking, setChecking] = useState(false);
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [loadingModels, setLoadingModels] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const set = (patch: Partial<ConnectionSettings>) => onChange({ ...settings, ...patch });
  const setBedrock = (patch: Partial<ConnectionSettings["bedrock"]>) =>
    onChange({ ...settings, bedrock: { ...settings.bedrock, ...patch } });

  const doCheck = async () => {
    setChecking(true);
    setCheck(null);
    setError(null);
    try {
      setCheck(await api.checkConnection(settings));
    } catch (e) {
      setError(`ログイン確認に失敗しました: ${errorMessage(e)}`);
    } finally {
      setChecking(false);
    }
  };

  const doLoadModels = async () => {
    setLoadingModels(true);
    setError(null);
    try {
      const c = await api.loadModels(settings);
      setCatalog(c);
      if (settings.model && !c.models.some((m) => m.id === settings.model)) {
        set({ model: null, effort: null });
      }
    } catch (e) {
      setError(`モデル一覧を取得できませんでした: ${errorMessage(e)}`);
    } finally {
      setLoadingModels(false);
    }
  };

  const doSave = async () => {
    setSaving(true);
    setError(null);
    try {
      await onSave();
      setNotice("接続設定を保存しました。");
    } catch (e) {
      setError(`保存できませんでした: ${errorMessage(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const selectedModel = catalog?.models.find((m) => m.id === settings.model);
  const efforts = selectedModel ? selectedModel.efforts : DEFAULT_EFFORTS;
  const valid =
    settings.timeoutSecs >= 10 &&
    settings.timeoutSecs <= 1800 &&
    settings.maxChars >= 500 &&
    settings.maxChars <= 100000 &&
    settings.maxImages >= 0 &&
    settings.maxImages <= 10 &&
    settings.concurrency >= 1 &&
    settings.concurrency <= 8;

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
      {dirty && <Banner kind="warn">保存していない変更があります。</Banner>}

      <fieldset className="card stack" style={{ margin: 0 }}>
        <legend style={{ fontWeight: 700, fontSize: 18, padding: "0 8px" }}>接続先</legend>
        {PROVIDERS.map((p) => (
          <div key={p}>
            <label className="check">
              <input
                type="radio"
                name="provider"
                checked={settings.provider === p}
                onChange={() => {
                  set({ provider: p, model: null, effort: null });
                  setCatalog(null);
                  setCheck(null);
                }}
              />
              <strong>{PROVIDER_LABELS[p]}</strong>
            </label>
            <div className="hint" style={{ marginLeft: 32 }}>
              {PROVIDER_HINT[p]}
            </div>
          </div>
        ))}
        <div className="row">
          <button type="button" className="btn outline" onClick={doCheck} disabled={checking}>
            {checking ? "確認中…" : "ログインを確認"}
          </button>
        </div>
        {check && (
          <Banner kind={check.ok ? "success" : "error"} title={check.ok ? "接続できます" : "接続できません"}>
            {check.message}
          </Banner>
        )}
      </fieldset>

      {settings.provider === "claudeBedrock" && (
        <section className="card stack" aria-labelledby="bedrock-h">
          <h2 id="bedrock-h">Amazon Bedrock</h2>
          <div className="grid-2">
            <div className="field">
              <label htmlFor="b-profile">AWS プロファイル</label>
              <input id="b-profile" className="input" value={settings.bedrock.profile} onChange={(e) => setBedrock({ profile: e.target.value })} />
            </div>
            <div className="field">
              <label htmlFor="b-region">リージョン</label>
              <input
                id="b-region"
                className="input"
                placeholder="ap-northeast-1"
                value={settings.bedrock.region}
                onChange={(e) => setBedrock({ region: e.target.value })}
              />
            </div>
          </div>
          <div className="field">
            <label htmlFor="b-models">利用できるモデル ID（1 行に 1 つ）</label>
            <textarea
              id="b-models"
              className="textarea mono"
              value={settings.bedrock.modelIds.join("\n")}
              onChange={(e) => setBedrock({ modelIds: e.target.value.split(/\r?\n/).map((s) => s.trim()).filter(Boolean) })}
            />
            <span className="hint">推論プロファイル ID や ARN も指定できます。</span>
          </div>
          <div className="field">
            <label htmlFor="b-small">補助モデル ID</label>
            <input
              id="b-small"
              className="input mono"
              value={settings.bedrock.smallFastModelId}
              onChange={(e) => setBedrock({ smallFastModelId: e.target.value })}
            />
            <span className="hint">タイトル生成などの補助処理に使うモデルです。</span>
          </div>
        </section>
      )}

      <section className="card stack" aria-labelledby="model-h">
        <h2 id="model-h">モデルと推論強度</h2>
        <div className="row">
          <button type="button" className="btn outline" onClick={doLoadModels} disabled={loadingModels}>
            {loadingModels ? "取得中…" : "モデル一覧を取得"}
          </button>
          <span className="hint">取得すると、モデルごとに選べる推論強度が表示されます。</span>
        </div>
        <div className="grid-2">
          <div className="field">
            <label htmlFor="s-model">モデル</label>
            <select
              id="s-model"
              className="select"
              value={settings.model ?? ""}
              onChange={(e) => {
                const id = e.target.value || null;
                const m = catalog?.models.find((x) => x.id === id);
                const keepEffort = settings.effort && (!m || m.efforts.includes(settings.effort));
                set({ model: id, effort: keepEffort ? settings.effort : null });
              }}
            >
              <option value="">既定のモデル</option>
              {settings.model && !catalog?.models.some((m) => m.id === settings.model) && (
                <option value={settings.model}>{settings.model}</option>
              )}
              {catalog?.models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))}
            </select>
            {selectedModel?.description && <span className="hint">{selectedModel.description}</span>}
          </div>
          <div className="field">
            <label htmlFor="s-effort">推論強度</label>
            <select id="s-effort" className="select" value={settings.effort ?? ""} onChange={(e) => set({ effort: e.target.value || null })}>
              <option value="">モデルの既定</option>
              {settings.effort && !efforts.includes(settings.effort) && <option value={settings.effort}>{settings.effort}</option>}
              {efforts.map((x) => (
                <option key={x} value={x}>
                  {x}
                </option>
              ))}
            </select>
            <span className="hint">強いほど時間がかかり、使用量も増えます。</span>
          </div>
        </div>
      </section>

      <section className="card stack" aria-labelledby="limits-h">
        <h2 id="limits-h">処理の制限</h2>
        <div className="grid-2">
          <NumField id="s-timeout" label="1 ファイルの制限時間（秒）" min={10} max={1800} value={settings.timeoutSecs} onChange={(v) => set({ timeoutSecs: v })} />
          <NumField id="s-chars" label="LLM に送る最大文字数" min={500} max={100000} value={settings.maxChars} onChange={(v) => set({ maxChars: v })} />
          <NumField
            id="s-images"
            label="送る画像の最大枚数"
            hint="文字のない PDF ページなどを画像で送ります。0〜10"
            min={0}
            max={10}
            value={settings.maxImages}
            onChange={(v) => set({ maxImages: v })}
          />
          <NumField id="s-conc" label="同時処理数" min={1} max={8} value={settings.concurrency} onChange={(v) => set({ concurrency: v })} />
        </div>
      </section>

      <div className="row">
        <button type="button" className="btn" onClick={doSave} disabled={saving || !dirty || !valid}>
          保存
        </button>
        {!valid && <span className="error-text">範囲外の値があります。</span>}
      </div>
    </div>
  );
}
