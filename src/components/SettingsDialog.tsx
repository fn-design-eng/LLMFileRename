import { useEffect, useMemo, useState } from "react";
import { api, errorMessage } from "../api";
import type { CachedCatalog, ConnectionSettings, ModelPrice, Provider } from "../types";
import { Dialog, type MessageSpec } from "./Dialog";
import { Icon } from "./Icon";
import { PROVIDER_LABELS, effortsFor } from "./ui";

const PROVIDERS: Provider[] = ["claudeSubscription", "claudeBedrock", "chatGptSubscription"];
const PROVIDER_HINT: Record<Provider, string> = {
  claudeSubscription: "Claude Code に claude.ai のアカウントでサインインしている必要があります（API 料金は発生しません）。",
  claudeBedrock: "AWS CLI のプロファイル（SSO など）の認証で Amazon Bedrock を直接呼び出します（AWS CLI v2 が必要）。AWS の利用料金が発生します。",
  chatGptSubscription: "Codex CLI に ChatGPT アカウントでサインインしている必要があります（API キーでは使えません）。",
};

/** モデル ID 欄の文字を、1 行 1 つの一覧にする（空行・前後の空白は除く）。 */
function parseModelIds(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((x) => x.trim())
    .filter(Boolean);
}

/** 為替レートの範囲（0 より大きく 10000 以下） */
const USDJPY_MAX = 10000;
const DEFAULT_USDJPY = 160;

/** 為替レート欄の文字を数値にする。範囲外・数値でなければ null。 */
function parseUsdJpy(text: string): number | null {
  if (text.trim() === "") return null;
  const v = Number(text);
  return Number.isFinite(v) && v > 0 && v <= USDJPY_MAX ? v : null;
}

/** 単価欄の入力文字（空欄は上書きなし） */
interface PriceText {
  inp: string;
  out: string;
}

/** 単価欄の文字を数値にする。空欄は "empty"、0 以上の数値でなければ "invalid"。 */
function parsePrice(text: string): number | "empty" | "invalid" {
  if (text.trim() === "") return "empty";
  const v = Number(text);
  return Number.isFinite(v) && v >= 0 ? v : "invalid";
}

/** 保存済みの上書き単価を、入力欄の文字にする。 */
function priceTextsFrom(prices: ModelPrice[]): Record<string, PriceText> {
  const m: Record<string, PriceText> = {};
  for (const p of prices) m[p.modelId.trim()] = { inp: String(p.inputUsd), out: String(p.outputUsd) };
  return m;
}

function NumRow(props: {
  id: string;
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  onChange: (v: number) => void;
}) {
  const invalid = !(Number.isInteger(props.value) && props.value >= props.min && props.value <= props.max);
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
          step={1}
          value={Number.isFinite(props.value) ? props.value : ""}
          aria-invalid={invalid || undefined}
          aria-describedby={`${props.id}-hint`}
          onChange={(e) => props.onChange(e.target.value === "" ? NaN : Number(e.target.value))}
        />{" "}
        <span id={`${props.id}-hint`} className={invalid ? "error-text" : "hint"}>
          {invalid ? `${props.min}〜${props.max} の整数を入力してください` : (props.hint ?? `${props.min}〜${props.max}`)}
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

type PerProvider<T> = Record<Provider, T>;
const NONE: PerProvider<null> = { claudeSubscription: null, claudeBedrock: null, chatGptSubscription: null };
const OFF: PerProvider<boolean> = { claudeSubscription: false, claudeBedrock: false, chatGptSubscription: false };

export default function SettingsDialog(props: Props) {
  const [settings, setSettings] = useState<ConnectionSettings>(props.settings);
  const [dirty, setDirty] = useState(false);
  // 接続先ごとの状態。接続先を切り替えても消さず、新しい値が届いたときだけ差し替える（画面のちらつき防止）。
  const [checks, setChecks] = useState<PerProvider<{ ok: boolean; message: string } | null>>(NONE);
  const [checking, setChecking] = useState<PerProvider<boolean>>(OFF);
  const [catalogs, setCatalogs] = useState<PerProvider<CachedCatalog | null>>(NONE);
  const [loadingModels, setLoadingModels] = useState<PerProvider<boolean>>(OFF);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  // モデル ID 欄は入力中の文字をそのまま持つ（毎回整形すると、行末の改行が消えて次の行を入力できない）。
  const [modelIdsText, setModelIdsText] = useState(props.settings.bedrock.modelIds.join("\n"));
  // 為替レート・単価欄も入力中の文字をそのまま持つ（毎回整形すると入力しづらい）。
  const [usdJpyText, setUsdJpyText] = useState(String(props.settings.bedrock.usdJpy ?? DEFAULT_USDJPY));
  const [priceTexts, setPriceTexts] = useState<Record<string, PriceText>>(() => priceTextsFrom(props.settings.bedrock.prices ?? []));
  // 登録されたモデルごとの初期の単価（null は初期値なし）。取得中は前の値を残す（表がちらつかないように）。
  const [defPrices, setDefPrices] = useState<Record<string, ModelPrice | null>>({});
  const modelIds = useMemo(() => Array.from(new Set(parseModelIds(modelIdsText))), [modelIdsText]);
  const modelIdsKey = modelIds.join("\n");

  // モデル ID の一覧が変わったら（入力が落ち着いてから）初期の単価を取り直す。
  useEffect(() => {
    if (modelIds.length === 0) return;
    let alive = true;
    const t = window.setTimeout(() => {
      api
        .defaultPrices(modelIds)
        .then((list) => {
          if (!alive) return;
          setDefPrices((cur) => {
            const next = { ...cur };
            modelIds.forEach((id, i) => {
              next[id] = list[i] ?? null;
            });
            return next;
          });
        })
        .catch(() => undefined);
    }, 200);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [modelIdsKey]);

  const setPriceText = (id: string, patch: Partial<PriceText>) => {
    setPriceTexts((cur) => ({ ...cur, [id]: { ...(cur[id] ?? { inp: "", out: "" }), ...patch } }));
    setDirty(true);
  };
  const priceInvalid = modelIds.some((id) => {
    const t = priceTexts[id];
    return t !== undefined && (parsePrice(t.inp) === "invalid" || parsePrice(t.out) === "invalid");
  });
  const usdJpyValue = parseUsdJpy(usdJpyText);

  // 保存済みのモデル一覧を読み込む。Bedrock はプロファイル／リージョンが変わったら（入力が落ち着いてから）読み直す。
  const { profile, region } = settings.bedrock;
  useEffect(() => {
    let alive = true;
    const t = window.setTimeout(() => {
      for (const p of PROVIDERS) {
        api
          .cachedModels({ ...settings, provider: p })
          .then((c) => alive && setCatalogs((cur) => ({ ...cur, [p]: c })))
          .catch(() => undefined);
      }
    }, 200);
    return () => {
      alive = false;
      window.clearTimeout(t);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [profile, region]);

  const set = (patch: Partial<ConnectionSettings>) => {
    setSettings((s) => ({ ...s, ...patch }));
    setDirty(true);
  };
  const setBedrock = (patch: Partial<ConnectionSettings["bedrock"]>) => {
    setSettings((s) => ({ ...s, bedrock: { ...s.bedrock, ...patch } }));
    setDirty(true);
  };
  const setDefault = (p: Provider, model: string | null, effort: string | null) => {
    setSettings((s) => ({ ...s, defaults: { ...s.defaults, [p]: { model, effort } } }));
    setDirty(true);
  };

  const doCheck = async (p: Provider) => {
    setChecking((c) => ({ ...c, [p]: true }));
    try {
      const r = await api.checkConnection({ ...settings, provider: p });
      setChecks((c) => ({ ...c, [p]: r }));
      if (!r.ok) props.onMessage({ kind: "error", title: "接続できません", text: `${PROVIDER_LABELS[p]}\n${r.message}` });
    } catch (e) {
      props.onMessage({ kind: "error", title: "ログインの確認", text: `ログイン確認に失敗しました。\n${errorMessage(e)}` });
    } finally {
      setChecking((c) => ({ ...c, [p]: false }));
    }
  };

  const doLoadModels = async (p: Provider) => {
    setLoadingModels((c) => ({ ...c, [p]: true }));
    try {
      const fetched = await api.loadModels({ ...settings, provider: p });
      setCatalogs((c) => ({ ...c, [p]: fetched }));
      setStatus(`${PROVIDER_LABELS[p]}: モデル一覧を取得しました（${fetched.catalog.models.length} 件）。`);
      const cur = settings.defaults[p];
      if (cur.model && !fetched.catalog.models.some((m) => m.id === cur.model)) {
        props.onMessage({
          kind: "warn",
          title: "モデルが一覧にありません",
          text: `前に選んでいたモデル「${cur.model}」は一覧に無くなったため、既定のモデルに戻しました。\n必要ならモデルを選び直して、OK か適用を押してください。`,
        });
        setDefault(p, null, null);
      }
    } catch (e) {
      props.onMessage({ kind: "error", title: "モデル一覧の取得", text: `モデル一覧を取得できませんでした。\n${errorMessage(e)}` });
    } finally {
      setLoadingModels((c) => ({ ...c, [p]: false }));
    }
  };

  const valid =
    [settings.timeoutSecs, settings.maxChars, settings.maxImages, settings.concurrency].every(Number.isInteger) &&
    settings.timeoutSecs >= 10 &&
    settings.timeoutSecs <= 1800 &&
    settings.maxChars >= 500 &&
    settings.maxChars <= 100000 &&
    settings.maxImages >= 0 &&
    settings.maxImages <= 10 &&
    settings.concurrency >= 1 &&
    settings.concurrency <= 8 &&
    usdJpyValue !== null &&
    !priceInvalid;

  /** 入力欄の内容から、保存する上書き単価の一覧を作る（空欄・未登録のモデルは含めない）。 */
  const buildPrices = (): ModelPrice[] => {
    const out: ModelPrice[] = [];
    for (const id of modelIds) {
      const t = priceTexts[id];
      if (!t) continue;
      const a = parsePrice(t.inp);
      const b = parsePrice(t.out);
      if (a === "invalid" || b === "invalid" || (a === "empty" && b === "empty")) continue;
      // 片方だけ入力したときは、もう片方を初期値で補う（初期値がなければ 0）
      const d = defPrices[id];
      out.push({
        modelId: id,
        inputUsd: a === "empty" ? (d?.inputUsd ?? 0) : a,
        outputUsd: b === "empty" ? (d?.outputUsd ?? 0) : b,
      });
    }
    return out;
  };

  const apply = async (): Promise<boolean> => {
    setSaving(true);
    try {
      // 「今回の実行で使う値」も、起動時の接続先の規定に合わせて保存する
      const d = settings.defaults[settings.provider];
      const bedrock = { ...settings.bedrock, usdJpy: usdJpyValue ?? DEFAULT_USDJPY, prices: buildPrices() };
      await props.onApply({ ...settings, bedrock, model: d.model, effort: d.effort });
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

  return (
    <Dialog
      title="接続の設定"
      width={700}
      height={700}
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
        <div className="hint settings-intro">
          起動時に使う接続先を選び、接続先ごとに「起動時に選ばれるモデルと推論強度（規定）」を決めます。
        </div>
        {PROVIDERS.map((p) => {
          const cached = catalogs[p];
          const catalog = cached?.catalog ?? null;
          const d = settings.defaults[p];
          const efforts = effortsFor(catalog, d.model);
          return (
            <fieldset className="group provider-group" key={p}>
              <legend>
                <label className="check">
                  <input type="radio" name="provider" checked={settings.provider === p} onChange={() => set({ provider: p })} />
                  {PROVIDER_LABELS[p]}（起動時の接続先）
                </label>
              </legend>
              <div className="hint">{PROVIDER_HINT[p]}</div>
              {p === "claudeBedrock" && (
                <div className="form-grid bedrock-grid">
                  <label htmlFor="b-profile">AWS プロファイル</label>
                  <input id="b-profile" className="input" value={settings.bedrock.profile} onChange={(e) => setBedrock({ profile: e.target.value })} />
                  <label htmlFor="b-region">リージョン</label>
                  <input id="b-region" className="input" placeholder="ap-northeast-1" value={settings.bedrock.region} onChange={(e) => setBedrock({ region: e.target.value })} />
                  <label htmlFor="b-models">利用できるモデル ID</label>
                  <div>
                    <textarea
                      id="b-models"
                      className="textarea mono"
                      value={modelIdsText}
                      onChange={(e) => {
                        setModelIdsText(e.target.value);
                        setBedrock({ modelIds: parseModelIds(e.target.value) });
                      }}
                    />
                    <div className="hint">1 行に 1 つ。推論プロファイル ID や ARN も指定できます。</div>
                  </div>
                  <label htmlFor="b-usdjpy">為替レート</label>
                  <div>
                    1 ドル ={" "}
                    <input
                      id="b-usdjpy"
                      className="input short"
                      type="number"
                      min={0}
                      max={USDJPY_MAX}
                      step="any"
                      value={usdJpyText}
                      aria-invalid={usdJpyValue === null || undefined}
                      aria-describedby="b-usdjpy-hint"
                      onChange={(e) => {
                        setUsdJpyText(e.target.value);
                        setDirty(true);
                      }}
                    />{" "}
                    円{" "}
                    <span id="b-usdjpy-hint" className={usdJpyValue === null ? "error-text" : "hint"}>
                      {usdJpyValue === null ? `0 より大きく ${USDJPY_MAX} 以下の数値を入力してください` : "概算の円換算に使います"}
                    </span>
                  </div>
                  <span id="b-prices-label">単価（100 万トークンあたり、ドル）</span>
                  <div>
                    <table className="price-table" aria-labelledby="b-prices-label">
                      <thead>
                        <tr>
                          <th>モデル ID</th>
                          <th>入力</th>
                          <th>出力</th>
                        </tr>
                      </thead>
                      <tbody>
                        {modelIds.length === 0 && (
                          <tr>
                            <td colSpan={3} className="dim">
                              モデル ID が登録されていません。
                            </td>
                          </tr>
                        )}
                        {modelIds.map((id) => {
                          const t = priceTexts[id] ?? { inp: "", out: "" };
                          const d = defPrices[id];
                          const ph = (v: number | undefined) => (d ? String(v) : id in defPrices ? "未設定" : "");
                          return (
                            <tr key={id}>
                              <td className="mono break" title={id}>
                                {id}
                              </td>
                              <td>
                                <input
                                  className="input mono"
                                  type="number"
                                  min={0}
                                  step="any"
                                  aria-label={`${id} の入力単価`}
                                  placeholder={ph(d?.inputUsd)}
                                  value={t.inp}
                                  aria-invalid={parsePrice(t.inp) === "invalid" || undefined}
                                  onChange={(e) => setPriceText(id, { inp: e.target.value })}
                                />
                              </td>
                              <td>
                                <input
                                  className="input mono"
                                  type="number"
                                  min={0}
                                  step="any"
                                  aria-label={`${id} の出力単価`}
                                  placeholder={ph(d?.outputUsd)}
                                  value={t.out}
                                  aria-invalid={parsePrice(t.out) === "invalid" || undefined}
                                  onChange={(e) => setPriceText(id, { out: e.target.value })}
                                />
                              </td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                    <div className="hint">
                      空欄は初期値（薄い文字）を使います。初期値は Claude の定価を基準にした概算で、us.・jp. などの地域限定の推論プロファイルは 1.1 倍しています。
                    </div>
                  </div>
                </div>
              )}
              <div className="btn-row">
                <button type="button" className="btn" onClick={() => void doCheck(p)} disabled={checking[p]}>
                  ログインを確認
                </button>
                <button type="button" className="btn" onClick={() => void doLoadModels(p)} disabled={loadingModels[p]}>
                  モデル一覧を取得
                </button>
                <span className="inline-result" role="status">
                  {/* ボタンの文字は変えず、進み具合はここに出す（ボタンの幅が変わらないように） */}
                  {checking[p] ? (
                    "ログインを確認しています…"
                  ) : loadingModels[p] ? (
                    "モデル一覧を取得しています…"
                  ) : checks[p]?.ok && (
                    <>
                      <Icon name="info" /> 接続できます
                    </>
                  )}
                </span>
              </div>
              <div className="form-grid">
                <label htmlFor={`s-model-${p}`}>規定のモデル</label>
                <select
                  id={`s-model-${p}`}
                  className="select"
                  value={d.model ?? ""}
                  onChange={(e) => {
                    const id = e.target.value || null;
                    const m = catalog?.models.find((x) => x.id === id);
                    const keep = d.effort && m && m.efforts.includes(d.effort);
                    setDefault(p, id, keep ? d.effort : null);
                  }}
                >
                  <option value="">既定のモデル</option>
                  {d.model && !catalog?.models.some((m) => m.id === d.model) && (
                    <option value={d.model}>{catalog ? `${d.model}（一覧にありません）` : d.model}</option>
                  )}
                  {catalog?.models.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </select>
                <label htmlFor={`s-effort-${p}`}>規定の推論強度</label>
                <select id={`s-effort-${p}`} className="select" value={d.effort ?? ""} onChange={(e) => setDefault(p, d.model, e.target.value || null)}>
                  <option value="">モデルの既定</option>
                  {d.effort && !efforts.includes(d.effort) && <option value={d.effort}>{d.effort}</option>}
                  {efforts.map((x) => (
                    <option key={x} value={x}>
                      {x}
                    </option>
                  ))}
                </select>
              </div>
              <div className="hint slot">
                {cached
                  ? `モデル一覧の前回取得: ${new Date(cached.fetchedAt).toLocaleString("ja-JP")}`
                  : "モデル一覧が未取得です。「モデル一覧を取得」を押すと、モデルと推論強度を選べます。"}
              </div>
            </fieldset>
          );
        })}

        <fieldset className="group provider-group">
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
