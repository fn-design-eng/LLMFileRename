import type { ModelCatalog, RulePreset } from "../types";
import { effortsFor } from "./ui";
import { Icon, type IconName } from "./Icon";

export interface ToolAction {
  id: string;
  label: string;
  icon: IconName;
  title: string;
  disabled?: boolean;
  onClick: () => void;
}

/** 区切り線は null で表す。2 段目にモデル・強度・ルールのドロップダウンを左詰めで置く。 */
export default function Toolbar(props: {
  actions: Array<ToolAction | null>;
  presets: RulePreset[];
  presetId: string;
  presetDisabled: boolean;
  onPreset: (id: string) => void;
  /** 現在の接続先の保存済みモデル一覧（未取得なら null） */
  catalog: ModelCatalog | null;
  model: string | null;
  effort: string | null;
  onModel: (id: string | null) => void;
  onEffort: (e: string | null) => void;
  onOpenSettings: () => void;
}) {
  const efforts = effortsFor(props.catalog, props.model);
  return (
    <>
    <div className="toolbar" role="toolbar" aria-label="ツールバー">
      {props.actions.map((a, i) =>
        a === null ? (
          <span key={`sep${i}`} className="tb-sep" role="separator" aria-orientation="vertical" />
        ) : (
          <button
            key={a.id}
            type="button"
            className="tb-btn"
            title={a.title}
            aria-label={a.label}
            disabled={a.disabled}
            // クリックしても一覧からフォーカスを奪わない（Tab キーでは通常どおり移動できる）
            onMouseDown={(e) => e.preventDefault()}
            onClick={a.onClick}
          >
            <Icon name={a.icon} />
            <span className="tb-label">{a.label}</span>
          </button>
        ),
      )}
    </div>
    <div className="toolbar2" role="toolbar" aria-label="モデルとルール">
        <div className="tb-combo tb-model">
          <label htmlFor="tb-model">モデル:</label>
          <select
            id="tb-model"
            className="select"
            value={props.model ?? ""}
            disabled={props.presetDisabled || !props.catalog}
            onChange={(e) => props.onModel(e.target.value || null)}
          >
            {!props.catalog ? (
              <option value="">（モデル一覧を取得してください）</option>
            ) : (
              <>
                <option value="">既定のモデル</option>
                {props.model && !props.catalog.models.some((m) => m.id === props.model) && (
                  <option value={props.model}>{props.model}</option>
                )}
                {props.catalog.models.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name}
                  </option>
                ))}
              </>
            )}
          </select>
          <button
            type="button"
            className="tb-fetch"
            title={props.catalog ? "接続の設定を開く" : "接続の設定を開いてモデル一覧を取得する"}
            aria-label="接続の設定を開く"
            onMouseDown={(e) => e.preventDefault()}
            onClick={props.onOpenSettings}
          >
            …
          </button>
        </div>
        <div className="tb-combo tb-effort">
          <label htmlFor="tb-effort">強度:</label>
          <select
            id="tb-effort"
            className="select"
            value={props.effort ?? ""}
            disabled={props.presetDisabled}
            onChange={(e) => props.onEffort(e.target.value || null)}
          >
            <option value="">既定</option>
            {props.effort && !efforts.includes(props.effort) && <option value={props.effort}>{props.effort}</option>}
            {efforts.map((x) => (
              <option key={x} value={x}>
                {x}
              </option>
            ))}
          </select>
        </div>
        <div className="tb-combo tb-rule">
          <label htmlFor="tb-preset">ルール:</label>
          <select id="tb-preset" className="select" value={props.presetId} disabled={props.presetDisabled} onChange={(e) => props.onPreset(e.target.value)}>
            {props.presets.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </div>
    </div>
    </>
  );
}
