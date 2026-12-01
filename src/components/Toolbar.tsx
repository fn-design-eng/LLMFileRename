import type { RulePreset } from "../types";
import { Icon, type IconName } from "./Icon";

export interface ToolAction {
  id: string;
  label: string;
  icon: IconName;
  title: string;
  disabled?: boolean;
  onClick: () => void;
}

/** 区切り線は null で表す。右端にルール（プリセット）のコンボボックスを置く。 */
export default function Toolbar(props: {
  actions: Array<ToolAction | null>;
  presets: RulePreset[];
  presetId: string;
  presetDisabled: boolean;
  onPreset: (id: string) => void;
}) {
  return (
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
      <div className="tb-combo">
        <label htmlFor="tb-preset">ルール:</label>
        <select
          id="tb-preset"
          className="select"
          value={props.presetId}
          disabled={props.presetDisabled}
          onChange={(e) => props.onPreset(e.target.value)}
        >
          {props.presets.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      </div>
    </div>
  );
}
