import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage } from "./api";
import type { ConnectionSettings, RulePreset } from "./types";
import { Banner } from "./components/ui";
import RenameView from "./components/RenameView";
import RulesView from "./components/RulesView";
import SettingsView from "./components/SettingsView";
import HistoryView from "./components/HistoryView";

type Tab = "rename" | "rules" | "settings" | "history";

const TABS: Array<{ id: Tab; label: string }> = [
  { id: "rename", label: "リネーム" },
  { id: "rules", label: "ルール" },
  { id: "settings", label: "接続設定" },
  { id: "history", label: "履歴" },
];

export default function App() {
  const [tab, setTab] = useState<Tab>("rename");
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [settings, setSettings] = useState<ConnectionSettings | null>(null);
  const [presets, setPresets] = useState<RulePreset[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [settingsDirty, setSettingsDirty] = useState(false);
  const [presetsDirty, setPresetsDirty] = useState(false);
  const [historyKey, setHistoryKey] = useState(0);
  const tabRefs = useRef<Record<Tab, HTMLButtonElement | null>>({ rename: null, rules: null, settings: null, history: null });

  const load = useCallback(async () => {
    try {
      setLoadError(null);
      const s = await api.getState();
      setSettings(s.settings);
      setPresets(s.presets);
      setSelectedId(s.selectedPresetId || s.presets[0]?.id || "");
      setVersion(s.version);
      setLoaded(true);
    } catch (e) {
      setLoadError(`設定を読み込めませんでした: ${errorMessage(e)}`);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // タブ間のキーボード移動（← → Home End）
  const onTabKey = (e: React.KeyboardEvent, index: number) => {
    let next = -1;
    if (e.key === "ArrowRight") next = (index + 1) % TABS.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + TABS.length) % TABS.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = TABS.length - 1;
    if (next >= 0) {
      e.preventDefault();
      setTab(TABS[next].id);
      tabRefs.current[TABS[next].id]?.focus();
    }
  };

  const savePresets = async () => {
    await api.savePresets(presets, selectedId);
    setPresetsDirty(false);
  };
  const saveSettings = async () => {
    if (!settings) return;
    await api.saveSettings(settings);
    setSettingsDirty(false);
  };

  const changePresets = (next: RulePreset[], id: string) => {
    // 選択だけの変更では「未保存」にしない
    if (next !== presets) setPresetsDirty(true);
    setPresets(next);
    setSelectedId(id);
  };

  const selectPresetFromRename = (id: string) => {
    setSelectedId(id);
    if (!presetsDirty) api.savePresets(presets, id).catch(() => undefined);
  };

  return (
    <div className="app">
      <header className="app-header">
        <h1 className="app-title">LLMFileRename</h1>
        <div role="tablist" aria-label="画面の切り替え" className="tabs">
          {TABS.map((t, i) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              id={`tab-${t.id}`}
              aria-selected={tab === t.id}
              aria-controls={`panel-${t.id}`}
              tabIndex={tab === t.id ? 0 : -1}
              className="tab"
              ref={(el) => {
                tabRefs.current[t.id] = el;
              }}
              onClick={() => setTab(t.id)}
              onKeyDown={(e) => onTabKey(e, i)}
            >
              {t.label}
              {((t.id === "rules" && presetsDirty) || (t.id === "settings" && settingsDirty)) && (
                <span aria-label="（未保存）"> ●</span>
              )}
            </button>
          ))}
        </div>
        {version && <span className="app-version">v{version}</span>}
      </header>

      <main className="app-main">
        {loadError && (
          <div className="stack" style={{ marginBottom: 16 }}>
            <Banner kind="error" title="読み込みエラー">
              {loadError}
            </Banner>
            <div>
              <button type="button" className="btn outline" onClick={load}>
                再読み込み
              </button>
            </div>
          </div>
        )}
        {loaded && settings && (
          <>
            <div role="tabpanel" id="panel-rename" aria-labelledby="tab-rename" className="view" hidden={tab !== "rename"}>
              <RenameView
                active={tab === "rename"}
                settings={settings}
                presets={presets}
                selectedPresetId={selectedId}
                onSelectPreset={selectPresetFromRename}
                onOpenSettings={() => setTab("settings")}
                onHistoryChanged={() => setHistoryKey((k) => k + 1)}
              />
            </div>
            <div role="tabpanel" id="panel-rules" aria-labelledby="tab-rules" className="view" hidden={tab !== "rules"}>
              <RulesView presets={presets} selectedId={selectedId} dirty={presetsDirty} onChange={changePresets} onSave={savePresets} />
            </div>
            <div role="tabpanel" id="panel-settings" aria-labelledby="tab-settings" className="view view-narrow" hidden={tab !== "settings"}>
              <SettingsView
                settings={settings}
                dirty={settingsDirty}
                onChange={(s) => {
                  setSettings(s);
                  setSettingsDirty(true);
                }}
                onSave={saveSettings}
              />
            </div>
            <div role="tabpanel" id="panel-history" aria-labelledby="tab-history" className="view view-narrow" hidden={tab !== "history"}>
              <HistoryView active={tab === "history"} refreshKey={historyKey} />
            </div>
          </>
        )}
        {!loaded && !loadError && <p>読み込み中…</p>}
      </main>
    </div>
  );
}
