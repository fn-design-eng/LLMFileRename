import { useEffect, useMemo, useState, type ReactNode } from "react";
import { api, errorMessage } from "../api";
import type { CachedCatalog, ConnectionSettings, ModelPrice, Provider } from "../types";
import { Dialog, type MessageSpec } from "./Dialog";
import { Icon } from "./Icon";
import { PROVIDER_LABELS, effortsFor } from "./ui";
import { BUSINESS, PROVIDERS } from "../edition";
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

/** 単価欄の入力文字（空欄は初期値を使う） */
interface PriceText {
  inp: string;
  out: string;
  cache: string;
}
const EMPTY_PRICE_TEXT: PriceText = { inp: "", out: "", cache: "" };

/** 単価欄の文字を数値にする。空欄は "empty"、0 以上の数値でなければ "invalid"。 */
function parsePrice(text: string): number | "empty" | "invalid" {
  if (text.trim() === "") return "empty";
  const v = Number(text);
  return Number.isFinite(v) && v >= 0 ? v : "invalid";
}

const numText = (v: number | null | undefined): string => (v === null || v === undefined ? "" : String(v));

/** 保存済みの上書き単価を、入力欄の文字にする（モデル ID が constructor などでも壊れないよう Map で持つ）。 */
function priceTextsFrom(prices: ModelPrice[]): Map<string, PriceText> {
  const m = new Map<string, PriceText>();
  for (const p of prices) {
    m.set(p.modelId.trim(), { inp: numText(p.inputUsd), out: numText(p.outputUsd), cache: numText(p.cacheReadUsd) });
  }
  return m;
}

function priceTextInvalid(t: PriceText | undefined): boolean {
  return t !== undefined && [t.inp, t.out, t.cache].some((x) => parsePrice(x) === "invalid");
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
  const [usdJpyText, setUsdJpyText] = useState(String(props.settings.pricing?.usdJpy ?? DEFAULT_USDJPY));
  const [priceTexts, setPriceTexts] = useState<Map<string, PriceText>>(() => priceTextsFrom(props.settings.pricing?.prices ?? []));
  // モデルごとの初期の単価（null は初期値なし）。取得中は前の値を残す（表がちらつかないように）。
  const [defPrices, setDefPrices] = useState<Map<string, ModelPrice | null>>(() => new Map());
  const [claudeModels, setClaudeModels] = useState<string[]>([]);
  const modelIds = useMemo(() => Array.from(new Set(parseModelIds(modelIdsText))), [modelIdsText]);
  const chatGptModels = catalogs.chatGptSubscription?.catalog.models;
  const chatGptIds = useMemo(() => Array.from(new Set((chatGptModels ?? []).map((m) => m.id.trim()).filter(Boolean))), [chatGptModels]);
  // Claude サブスクの行: 初期値のあるモデル ＋ モデル一覧にある正式名 ＋ 保存済みの上書き ＋ 利用者が追加したもの。
  // （アダプターが新しいモデルを報告しても、単価を入れる行を作れるように）
  const [addedClaude, setAddedClaude] = useState<string[]>([]);
  const [newClaude, setNewClaude] = useState("");
  const claudeCatalog = catalogs.claudeSubscription?.catalog.models;
  const claudeRows = useMemo(() => {
    const fromCatalog = (claudeCatalog ?? []).map((m) => m.id.split("[")[0].trim()).filter((id) => id.startsWith("claude-"));
    const saved = (props.settings.pricing?.prices ?? []).map((p) => p.modelId.trim()).filter((id) => id.startsWith("claude-"));
    return Array.from(new Set([...claudeModels, ...fromCatalog, ...saved, ...addedClaude]));
  }, [claudeModels, claudeCatalog, props.settings.pricing, addedClaude]);
  const addClaudeRow = () => {
    const id = newClaude.trim();
    if (id === "" || claudeRows.includes(id)) return;
    setAddedClaude((cur) => [...cur, id]);
    setNewClaude("");
  };
  // 版ごとに表に出す行: 通常版はサブスク（Claude・ChatGPT）、Business 版は Bedrock だけ。
  const bedrockRows = useMemo(() => (BUSINESS ? modelIds : []), [modelIds]);
  const subscriptionRows = useMemo(() => (BUSINESS ? [] : claudeRows), [claudeRows]);
  const defIds = useMemo(() => Array.from(new Set([...bedrockRows, ...subscriptionRows])), [bedrockRows, subscriptionRows]);
  const defIdsKey = defIds.join("\n");

  useEffect(() => {
    let alive = true;
    api
      .claudePriceModels()
      .then((list) => {
        if (alive) setClaudeModels(list);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  // モデル名の一覧が変わったら（入力が落ち着いてから）初期の単価を取り直す。
  useEffect(() => {
    if (defIds.length === 0) return;
    let alive = true;
    const t = window.setTimeout(() => {
      api
        .defaultPrices(defIds)
        .then((list) => {
          if (!alive) return;
          setDefPrices((cur) => {
            const next = new Map(cur);
            defIds.forEach((id, i) => next.set(id, list[i] ?? null));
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
  }, [defIdsKey]);

  const setPriceText = (id: string, patch: Partial<PriceText>) => {
    setPriceTexts((cur) => {
      const next = new Map(cur);
      next.set(id, { ...(cur.get(id) ?? EMPTY_PRICE_TEXT), ...patch });
      return next;
    });
    setDirty(true);
  };
  // 表に出ているモデル（通常版は Claude・ChatGPT、Business 版は Bedrock）
  const shownIds = useMemo(
    () => new Set([...bedrockRows, ...subscriptionRows, ...(BUSINESS ? [] : chatGptIds)]),
    [bedrockRows, subscriptionRows, chatGptIds],
  );
  const priceInvalid = Array.from(shownIds).some((id) => priceTextInvalid(priceTexts.get(id)));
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

  /** 入力欄の内容から、保存する上書き単価の一覧を作る。欄ごとに空欄は null（初期値を使う）。3 つとも空欄の行は含めない。
   * 今の表に出ていないモデルの上書きは、元の設定から残す。 */
  const buildPrices = (): ModelPrice[] => {
    const out: ModelPrice[] = [];
    for (const old of props.settings.pricing?.prices ?? []) {
      if (!shownIds.has(old.modelId.trim())) out.push(old);
    }
    for (const id of shownIds) {
      const t = priceTexts.get(id);
      if (!t) continue;
      const v = [t.inp, t.out, t.cache].map(parsePrice);
      if (v.some((x) => x === "invalid") || v.every((x) => x === "empty")) continue;
      const n = (x: number | "empty" | "invalid") => (typeof x === "number" ? x : null);
      out.push({ modelId: id, inputUsd: n(v[0]), outputUsd: n(v[1]), cacheReadUsd: n(v[2]) });
    }
    return out;
  };

  const apply = async (): Promise<boolean> => {
    setSaving(true);
    try {
      // 「今回の実行で使う値」も、起動時の接続先の規定に合わせて保存する
      const d = settings.defaults[settings.provider];
      const pricing = { usdJpy: usdJpyValue ?? DEFAULT_USDJPY, prices: buildPrices() };
      await props.onApply({ ...settings, pricing, model: d.model, effort: d.effort });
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

  const renderPriceSection = (title: string, ids: string[], empty: string, noDefaults = false, extra?: ReactNode) => (
    <>
      <tr>
        <th colSpan={4} className="section">
          {title}
        </th>
      </tr>
      {ids.length === 0 && empty !== "" && (
        <tr>
          <td colSpan={4} className="dim">
            {empty}
          </td>
        </tr>
      )}
      {ids.map((id) => {
        const t = priceTexts.get(id) ?? EMPTY_PRICE_TEXT;
        const d = defPrices.get(id);
        const ph = (v: number | null | undefined) =>
          noDefaults ? "未設定" : d ? (v === null || v === undefined ? "未設定" : String(v)) : defPrices.has(id) ? "未設定" : "";
        // キャッシュ読込は、初期値が無ければ入力単価の 0.1 倍で計算する（そのことを薄い文字で示す）。
        const cachePh = () => {
          const v = noDefaults ? null : d?.cacheReadUsd;
          return v === null || v === undefined ? (noDefaults || defPrices.has(id) ? "入力×0.1" : "") : String(v);
        };
        const field = (key: keyof PriceText, label: string, dv: number | null | undefined) => (
          <td>
            <input
              className="input mono"
              type="number"
              min={0}
              step="any"
              aria-label={`${id} の${label}`}
              placeholder={key === "cache" ? cachePh() : ph(dv)}
              value={t[key]}
              aria-invalid={parsePrice(t[key]) === "invalid" || undefined}
              onChange={(e) => setPriceText(id, { [key]: e.target.value })}
            />
          </td>
        );
        return (
          <tr key={`${title}:${id}`}>
            <td className="mono break" title={id}>
              {id}
            </td>
            {field("inp", "入力単価", d?.inputUsd)}
            {field("out", "出力単価", d?.outputUsd)}
            {field("cache", "キャッシュ読込単価", d?.cacheReadUsd)}
          </tr>
        );
      })}
      {extra}
    </>
  );

  return (
    <Dialog
      title="接続の設定"
      helpTopic="connect"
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
          {BUSINESS
            ? "Amazon Bedrock の接続と「起動時に選ばれるモデルと推論強度（規定）」を決めます。この版の接続先は Amazon Bedrock だけです。"
            : "起動時に使う接続先を選び、接続先ごとに「起動時に選ばれるモデルと推論強度（規定）」を決めます。"}
        </div>
        {PROVIDERS.map((p) => {
          const cached = catalogs[p];
          const catalog = cached?.catalog ?? null;
          const d = settings.defaults[p];
          const efforts = effortsFor(catalog, d.model);
          return (
            <fieldset className="group provider-group" key={p}>
              <legend>
                {BUSINESS ? (
                  PROVIDER_LABELS[p]
                ) : (
                  <label className="check">
                    <input type="radio" name="provider" checked={settings.provider === p} onChange={() => set({ provider: p })} />
                    {PROVIDER_LABELS[p]}（起動時の接続先）
                  </label>
                )}
              </legend>
              <div className="hint">{PROVIDER_HINT[p]}</div>
              {p === "claudeBedrock" && (
                <div className="form-grid bedrock-grid">
                  <label htmlFor="b-profile">AWS プロファイル</label>
                  <input id="b-profile" className="input" value={settings.bedrock.profile} onChange={(e) => setBedrock({ profile: e.target.value })} />
                  <label htmlFor="b-region">リージョン</label>
                  <input id="b-region" className="input" value={settings.bedrock.region} onChange={(e) => setBedrock({ region: e.target.value })} />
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
          <legend>料金の表示</legend>
          <div className="form-grid">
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
                {usdJpyValue === null ? `0 より大きく ${USDJPY_MAX} 以下の数値を入力してください` : "円換算に使います"}
              </span>
            </div>
            <span id="b-prices-label">単価（100 万トークンあたり、ドル）</span>
            <div>
              <table className="price-table" aria-labelledby="b-prices-label">
                <thead>
                  <tr>
                    <th>モデル</th>
                    <th>入力</th>
                    <th>出力</th>
                    <th>キャッシュ読込</th>
                  </tr>
                </thead>
                <tbody>
                  {BUSINESS && renderPriceSection("Amazon Bedrock（概算料金）", modelIds, "モデル ID が登録されていません。")}
                  {!BUSINESS &&
                    renderPriceSection(
                      "Claude サブスク（API 換算）",
                      claudeRows,
                      "",
                      false,
                      <tr>
                        <td>
                          <input
                            className="input mono"
                            aria-label="単価を入れる Claude のモデル名"
                            placeholder="モデル名を追加"
                            value={newClaude}
                            onChange={(e) => setNewClaude(e.target.value)}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") {
                                e.preventDefault();
                                e.stopPropagation();
                                addClaudeRow();
                              }
                            }}
                          />
                        </td>
                        <td colSpan={3}>
                          <button type="button" className="btn" onClick={addClaudeRow} disabled={newClaude.trim() === "" || claudeRows.includes(newClaude.trim())}>
                            追加
                          </button>
                        </td>
                      </tr>,
                    )}
                  {!BUSINESS &&
                    renderPriceSection(
                      "ChatGPT サブスク（API 換算）",
                      chatGptIds,
                      chatGptModels ? "モデルがありません。" : "モデル一覧が未取得です。",
                      true,
                    )}
                </tbody>
              </table>
              <div className="hint">
                {BUSINESS
                  ? "空欄は初期値（薄い文字）を使います。キャッシュ読込が空欄で初期値もないときは入力単価の 0.1 倍、キャッシュ作成は入力単価の 1.25 倍で計算します。Bedrock の初期値は、us.・jp. などの地域限定の推論プロファイルを 1.1 倍しています。"
                  : "空欄は初期値（薄い文字）を使います。サブスクの金額は、同じ量を API で使った場合の参考額で、実際の請求ではありません。ChatGPT のモデルは初期値がないので、入力と出力を入れたモデルだけ計算します。キャッシュ読込が空欄で初期値もないときは入力単価の 0.1 倍、キャッシュ作成は入力単価の 1.25 倍で計算します。"}
              </div>
            </div>
          </div>
        </fieldset>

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
