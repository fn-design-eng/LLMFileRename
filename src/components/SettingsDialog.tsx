import { useEffect, useState } from "react";
import { api, errorMessage } from "../api";
import type { CachedCatalog, ConnectionSettings, ModelCatalog, Provider } from "../types";
import { Dialog, type MessageSpec } from "./Dialog";
import { Icon } from "./Icon";
import { PROVIDER_LABELS } from "./ui";

const PROVIDERS: Provider[] = ["claudeSubscription", "claudeBedrock", "chatGptSubscription"];
const PROVIDER_HINT: Record<Provider, string> = {
  claudeSubscription: "Claude Code に claude.ai のアカウントでサインインしている必要があります（API 料金は発生しません）。",
  claudeBedrock: "AWS SSO プロファイルで Amazon Bedrock を使います。AWS の利用料金が発生します。",
  chatGptSubscription: "Codex CLI に ChatGPT アカウントでサインインしている必要があります（API キーでは使えません）。",
};
const DEFAULT_EFFORTS = ["low", "medium", "high", "xhigh", "max"];

function NumRow(props: {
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
    <>
      <label htmlFor={props.id}>{props.label}</label>
      <div>
        <input
          id={props.id}
          className="input short"
          type="number"
          min={props.min}
          max={props.max}
          value={Number.isFinite(props.value) ? props.value : ""}
          aria-invalid={invalid || undefined}
          aria-describedby={`${props.id}-hint`}
          onChange={(e) => props.onChange(e.target.value === "" ? NaN : Number(e.target.value))}
        />{" "}
        <span id={`${props.id}-hint`} className={invalid ? "error-text" : "hint"}>
          {invalid ? `${props.min}〜${props.max} の範囲で入力してください` : (props.hint ?? `${props.min}〜${props.max}`)}
        </span>
      </div>
    </>
  );
}

interface Props {
  settings: ConnectionSettings;
  onApply: (s: ConnectionSettings) => Promise<void>;
  onClose: () => void;
  onMessage: (m: MessageSpec) => void;
}

export default function SettingsDialog(props: Props) {
  const [settings, setSettings] = useState<ConnectionSettings>(props.settings);
  const [dirty, setDirty] = useState(false);
  const [check, setCheck] = useState<{ ok: boolean; message: string } | null>(null);
  const [checking, setChecking] = useState(false);
  const [cached, setCached] = useState<CachedCatalog | null>(null);
  const [loadingModels, setLoadingModels] = useState(false);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const catalog: ModelCatalog | null = cached?.catalog ?? null;

  // 前回取得したモデル一覧を読み込む（接続先・Bedrock のプロファイル／リージョンが変わったら読み直す）。
  useEffect(() => {
    let alive = true;
    api
      .cachedModels(settings)
      .then((c) => alive && setCached(c))
      .catch(() => alive && setCached(null));
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settings.provider, settings.bedrock.profile, settings.bedrock.region]);

  const set = (patch: Partial<ConnectionSettings>) => {
    setSettings((s) => ({ ...s, ...patch }));
    setDirty(true);
  };
  const setBedrock = (patch: Partial<ConnectionSettings["bedrock"]>) => {
    setSettings((s) => ({ ...s, bedrock: { ...s.bedrock, ...patch } }));
    setDirty(true);
  };

  const doCheck = async () => {
    setChecking(true);
    setCheck(null);
    try {
      const r = await api.checkConnection(settings);
      setCheck(r);
      if (!r.ok) props.onMessage({ kind: "error", title: "接続できません", text: r.message });
    } catch (e) {
      props.onMessage({ kind: "error", title: "ログインの確認", text: `ログイン確認に失敗しました。\n${errorMessage(e)}` });
    } finally {
      setChecking(false);
    }
  };

  const doLoadModels = async () => {
    setLoadingModels(true);
    try {
      const fetched = await api.loadModels(settings);
      setCached(fetched);
      setStatus(`モデル一覧を取得しました（${fetched.catalog.models.length} 件）。`);
      if (settings.model && !fetched.catalog.models.some((m) => m.id === settings.model)) {
        props.onMessage({
          kind: "warn",
          title: "モデルが一覧にありません",
          text: `前に選んでいたモデル「${settings.model}」は一覧に無くなったため、既定のモデルに戻しました。\n必要ならモデルを選び直して、OK か適用を押してください。`,
        });
        set({ model: null, effort: null });
      }
    } catch (e) {
      props.onMessage({ kind: "error", title: "モデル一覧の取得", text: `モデル一覧を取得できませんでした。\n${errorMessage(e)}` });
    } finally {
      setLoadingModels(false);
    }
  };

  const valid =
    settings.timeoutSecs >= 10 &&
    settings.timeoutSecs <= 1800 &&
    settings.maxChars >= 500 &&
    settings.maxChars <= 100000 &&
    settings.maxImages >= 0 &&
    settings.maxImages <= 10 &&
    settings.concurrency >= 1 &&
    settings.concurrency <= 8;

  const apply = async (): Promise<boolean> => {
    setSaving(true);
    try {
      await props.onApply(settings);
      setDirty(false);
      setStatus("接続設定を保存しました。");
      return true;
    } catch (e) {
      props.onMessage({ kind: "error", title: "接続設定の保存", text: `保存できませんでした。\n${errorMessage(e)}` });
      return false;
    } finally {
      setSaving(false);
    }
  };

  const ok = async () => {
    if (!valid || saving) return;
    if (!dirty || (await apply())) props.onClose();
  };

  const selectedModel = catalog?.models.find((m) => m.id === settings.model);
  const efforts = selectedModel ? selectedModel.efforts : DEFAULT_EFFORTS;

  return (
    <Dialog
      title="接続の設定"
      width={620}
      onClose={props.onClose}
      onEnter={ok}
      footer={
        <>
          <span className="dlg-status">{!valid ? "範囲外の値があります。" : (status ?? "")}</span>
          <button type="button" className="btn" onClick={ok} disabled={!valid || saving}>
            OK
          </button>
          <button type="button" className="btn" onClick={props.onClose}>
            キャンセル
          </button>
          <button type="button" className="btn" onClick={() => void apply()} disabled={!valid || saving || !dirty}>
            適用
          </button>
        </>
      }
    >
      <div className="settings">
        <fieldset className="group">
          <legend>接続先</legend>
          {PROVIDERS.map((p) => (
            <div key={p} className="radio-block">
              <label className="check">
                <input
                  type="radio"
                  name="provider"
                  checked={settings.provider === p}
                  onChange={() => {
                    set({ provider: p, model: null, effort: null });
                    setCached(null);
                    setCheck(null);
                  }}
                />
                {PROVIDER_LABELS[p]}
              </label>
              <div className="hint indent">{PROVIDER_HINT[p]}</div>
            </div>
          ))}
          <div className="btn-row">
            <button type="button" className="btn" onClick={doCheck} disabled={checking}>
              {checking ? "確認中…" : "ログインを確認"}
            </button>
            {check?.ok && (
              <span className="inline-result" role="status">
                <Icon name="info" /> 接続できます。{check.message}
              </span>
            )}
          </div>
        </fieldset>

        {settings.provider === "claudeBedrock" && (
          <fieldset className="group">
            <legend>Amazon Bedrock</legend>
            <div className="form-grid">
              <label htmlFor="b-profile">AWS プロファイル</label>
              <input id="b-profile" className="input" value={settings.bedrock.profile} onChange={(e) => setBedrock({ profile: e.target.value })} />
              <label htmlFor="b-region">リージョン</label>
              <input id="b-region" className="input" placeholder="ap-northeast-1" value={settings.bedrock.region} onChange={(e) => setBedrock({ region: e.target.value })} />
              <label htmlFor="b-models">利用できるモデル ID</label>
              <div>
                <textarea
                  id="b-models"
                  className="textarea mono"
                  value={settings.bedrock.modelIds.join("\n")}
                  onChange={(e) => setBedrock({ modelIds: e.target.value.split(/\r?\n/).map((s) => s.trim()).filter(Boolean) })}
                />
                <div className="hint">1 行に 1 つ。推論プロファイル ID や ARN も指定できます。</div>
              </div>
              <label htmlFor="b-small">補助モデル ID</label>
              <div>
                <input id="b-small" className="input mono" value={settings.bedrock.smallFastModelId} onChange={(e) => setBedrock({ smallFastModelId: e.target.value })} />
                <div className="hint">タイトル生成などの補助処理に使うモデルです。</div>
              </div>
            </div>
          </fieldset>
        )}

        <fieldset className="group">
          <legend>モデルと推論強度</legend>
          <div className="btn-row">
            <button type="button" className="btn" onClick={doLoadModels} disabled={loadingModels}>
              {loadingModels ? "取得中…" : "モデル一覧を取得"}
            </button>
            <span className="hint">
              {cached
                ? `前回取得: ${new Date(cached.fetchedAt).toLocaleString("ja-JP")}（モデルが増えたときだけ取り直してください）`
                : "取得すると、モデルごとに選べる推論強度が表示されます。取得した一覧は保存され、次回も使えます。"}
            </span>
          </div>
          <div className="form-grid">
            <label htmlFor="s-model">モデル</label>
            <div>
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
                  <option value={settings.model}>{catalog ? `${settings.model}（一覧にありません）` : settings.model}</option>
                )}
                {catalog?.models.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name}
                  </option>
                ))}
              </select>
              {selectedModel?.description && <div className="hint">{selectedModel.description}</div>}
            </div>
            <label htmlFor="s-effort">推論強度</label>
            <div>
              <select id="s-effort" className="select" value={settings.effort ?? ""} onChange={(e) => set({ effort: e.target.value || null })}>
                <option value="">モデルの既定</option>
                {settings.effort && !efforts.includes(settings.effort) && <option value={settings.effort}>{settings.effort}</option>}
                {efforts.map((x) => (
                  <option key={x} value={x}>
                    {x}
                  </option>
                ))}
              </select>
              <div className="hint">強いほど時間がかかり、使用量も増えます。</div>
            </div>
          </div>
        </fieldset>

        <fieldset className="group">
          <legend>処理の制限</legend>
          <div className="form-grid">
            <NumRow id="s-timeout" label="1 ファイルの制限時間（秒）" min={10} max={1800} value={settings.timeoutSecs} onChange={(v) => set({ timeoutSecs: v })} />
            <NumRow id="s-chars" label="LLM に送る最大文字数" min={500} max={100000} value={settings.maxChars} onChange={(v) => set({ maxChars: v })} />
            <NumRow id="s-images" label="送る画像の最大枚数" hint="文字のない PDF ページなどを画像で送ります。0〜10" min={0} max={10} value={settings.maxImages} onChange={(v) => set({ maxImages: v })} />
            <NumRow id="s-conc" label="同時処理数" min={1} max={8} value={settings.concurrency} onChange={(v) => set({ concurrency: v })} />
          </div>
        </fieldset>
      </div>
    </Dialog>
  );
}
