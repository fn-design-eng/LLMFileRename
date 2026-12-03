//! 設定・プリセットの保存（アプリの設定フォルダに JSON で置く）。

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::model::{ConnectionSettings, ModelCatalog, Provider, RulePreset};

pub struct Store {
    dir: PathBuf,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PresetFile {
    pub presets: Vec<RulePreset>,
    pub selected_preset_id: String,
}

/// 書き出したプリセットファイルの形式。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresetExport {
    format: String,
    version: u32,
    presets: Vec<RulePreset>,
}

const EXPORT_FORMAT: &str = "LLMFileRename.presets";

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn history_path(&self) -> PathBuf {
        self.path("history.json")
    }

    pub fn load_settings(&self) -> ConnectionSettings {
        let mut settings: ConnectionSettings = read_json(&self.path("settings.json")).unwrap_or_default();
        settings.migrate();
        settings.restrict_to_edition();
        settings
    }

    pub fn save_settings(&self, settings: &ConnectionSettings) -> Result<(), String> {
        let mut settings = settings.clone();
        settings.restrict_to_edition();
        write_json(&self.path("settings.json"), &settings)
    }

    /// Business 版の初回の起動: 通常版の設定フォルダ（`old`）から、Bedrock の設定・料金の設定・
    /// ルール/プリセット・履歴・Bedrock のモデル一覧を取り込む。サブスクの設定は取り込まない。
    /// 自分の settings.json が既にあれば何もしない（取り込みは 1 回だけ。取り込む物が無くても settings.json を作る）。
    /// 戻り値は取り込んだファイル名。
    #[cfg(feature = "bedrock")]
    pub fn import_from_standard(&self, old: &Path) -> Result<Vec<&'static str>, String> {
        if self.path("settings.json").exists() {
            return Ok(Vec::new());
        }
        let _ = fs::create_dir_all(&self.dir);
        let mut imported = Vec::new();
        let mut settings = ConnectionSettings::default();
        let old_settings = old.join("settings.json");
        if old_settings.is_file() {
            // 読めない（壊れた）ときは何も書かずにエラーにする（次回の起動でもう一度取り込みを試す）。
            settings = read_json(&old_settings).ok_or("通常版の settings.json を読み取れませんでした。")?;
            imported.push("settings.json");
        }
        settings.migrate();
        settings.restrict_to_bedrock();
        for name in ["presets.json", "history.json"] {
            let (from, to) = (old.join(name), self.path(name));
            // JSON として読めるものだけ写す（壊れたものは取り込まない）。
            if from.is_file() && !to.exists() && read_json::<serde_json::Value>(&from).is_some() {
                fs::copy(&from, &to).map_err(|e| format!("{name} を取り込めませんでした ({e})"))?;
                imported.push(name);
            }
        }
        if let Some(all) = read_json::<Vec<CachedCatalog>>(&old.join("models.json")) {
            let bedrock: Vec<CachedCatalog> = all.into_iter().filter(|c| c.provider == Provider::ClaudeBedrock).collect();
            if !bedrock.is_empty() && !self.path("models.json").exists() {
                write_json(&self.path("models.json"), &bedrock)?;
                imported.push("models.json");
            }
        }
        // 最後に settings.json を書く（これがあれば次回からは取り込まない）。
        write_json(&self.path("settings.json"), &settings)?;
        Ok(imported)
    }

    /// 保存済みのプリセット。初回は同梱プリセットを返す。
    pub fn load_presets(&self) -> PresetFile {
        let mut file: PresetFile = read_json(&self.path("presets.json")).unwrap_or_default();
        if file.presets.is_empty() {
            file.presets = crate::rules::builtin_presets();
        }
        if !file.presets.iter().any(|p| p.id == file.selected_preset_id) {
            file.selected_preset_id = file.presets[0].id.clone();
        }
        file
    }

    pub fn save_presets(&self, file: &PresetFile) -> Result<(), String> {
        write_json(&self.path("presets.json"), file)
    }
}

/// 取得済みのモデル一覧（接続先ごと）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedCatalog {
    pub provider: Provider,
    /// Bedrock はプロファイル・リージョンごとに一覧が違うので区別する（サブスクは空）。
    #[serde(default)]
    pub scope: String,
    pub catalog: ModelCatalog,
    /// 取得日時（RFC 3339）。
    pub fetched_at: String,
}

pub fn catalog_scope(settings: &ConnectionSettings) -> String {
    match settings.provider {
        Provider::ClaudeBedrock => format!("{}|{}", settings.bedrock.profile, settings.bedrock.region),
        _ => String::new(),
    }
}

impl Store {
    pub fn cached_catalog(&self, settings: &ConnectionSettings) -> Option<CachedCatalog> {
        let scope = catalog_scope(settings);
        read_json::<Vec<CachedCatalog>>(&self.path("models.json"))?
            .into_iter()
            .find(|c| c.provider == settings.provider && c.scope == scope)
    }

    pub fn save_catalog(&self, settings: &ConnectionSettings, catalog: &ModelCatalog) -> Result<CachedCatalog, String> {
        let entry = CachedCatalog {
            provider: settings.provider,
            scope: catalog_scope(settings),
            catalog: catalog.clone(),
            fetched_at: chrono::Local::now().to_rfc3339(),
        };
        let mut all: Vec<CachedCatalog> = read_json(&self.path("models.json")).unwrap_or_default();
        all.retain(|c| !(c.provider == entry.provider && c.scope == entry.scope));
        all.push(entry.clone());
        write_json(&self.path("models.json"), &all)?;
        Ok(entry)
    }
}

pub fn export_presets(path: &Path, presets: &[RulePreset]) -> Result<(), String> {
    write_json(
        path,
        &PresetExport { format: EXPORT_FORMAT.into(), version: 1, presets: presets.to_vec() },
    )
}

/// 書き出したファイル、またはプリセットの配列・単体の JSON を読み込む。
/// 読み込んだプリセットには新しい ID を付ける（既存と重ならないように）。
pub fn import_presets(path: &Path) -> Result<Vec<RulePreset>, String> {
    let bytes = fs::read(path).map_err(|e| format!("ファイルを読めませんでした: {e}"))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("JSON として読めませんでした: {e}"))?;
    let list = if let Some(presets) = value.get("presets") {
        presets.clone()
    } else if value.is_array() {
        value
    } else {
        serde_json::Value::Array(vec![value])
    };
    let mut presets: Vec<RulePreset> = serde_json::from_value(list)
        .map_err(|e| format!("プリセットの形式が正しくありません: {e}"))?;
    presets.retain(|p| !p.name.trim().is_empty() || !p.template.trim().is_empty());
    if presets.is_empty() {
        return Err("プリセットが含まれていません。".into());
    }
    for preset in &mut presets {
        preset.id = uuid::Uuid::new_v4().to_string();
        if preset.name.trim().is_empty() {
            preset.name = "読み込んだプリセット".into();
        }
    }
    Ok(presets)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// 一時ファイルに書いてから置き換える（書き込み途中で壊れないように）。
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("保存先フォルダを作れませんでした: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, bytes).map_err(|e| format!("保存できませんでした: {e}"))?;
    fs::rename(&temp, path).map_err(|e| format!("保存できませんでした: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_uses_builtin_presets_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf());
        let mut file = store.load_presets();
        assert!(file.presets.len() >= 3);
        assert_eq!(file.selected_preset_id, file.presets[0].id);
        file.selected_preset_id = file.presets[1].id.clone();
        store.save_presets(&file).unwrap();
        assert_eq!(store.load_presets().selected_preset_id, file.presets[1].id);

        let mut settings = store.load_settings();
        settings.max_chars = 1234;
        store.save_settings(&settings).unwrap();
        assert_eq!(store.load_settings().max_chars, 1234);
    }

    #[test]
    fn catalogs_are_cached_per_provider() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf());
        let claude = ConnectionSettings::default();
        assert!(store.cached_catalog(&claude).is_none());
        let catalog = ModelCatalog { models: vec![], default_model: Some("sonnet".into()) };
        store.save_catalog(&claude, &catalog).unwrap();
        let codex = ConnectionSettings { provider: Provider::ChatGptSubscription, ..ConnectionSettings::default() };
        store.save_catalog(&codex, &ModelCatalog::default()).unwrap();
        assert_eq!(store.cached_catalog(&claude).unwrap().catalog.default_model.as_deref(), Some("sonnet"));
        assert!(store.cached_catalog(&codex).unwrap().catalog.default_model.is_none());
    }

    #[cfg(feature = "bedrock")]
    #[test]
    fn business_imports_bedrock_settings_once() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let old_store = Store::new(old.path().to_path_buf());
        let mut settings = ConnectionSettings { provider: Provider::ChatGptSubscription, ..ConnectionSettings::default() };
        settings.model = Some("gpt-x".into());
        settings.bedrock.profile = "user1".into();
        settings.defaults.claude_bedrock.model = Some("jp.anthropic.m".into());
        settings.defaults.chat_gpt_subscription.model = Some("gpt-x".into());
        settings.max_chars = 1234;
        crate::settings::write_json(&old.path().join("settings.json"), &settings).unwrap();
        let mut presets = old_store.load_presets();
        presets.selected_preset_id = presets.presets[1].id.clone();
        old_store.save_presets(&presets).unwrap();
        fs::write(old.path().join("history.json"), "[]").unwrap();
        let codex = ConnectionSettings { provider: Provider::ChatGptSubscription, ..ConnectionSettings::default() };
        old_store.save_catalog(&codex, &ModelCatalog::default()).unwrap();
        let bedrock = ConnectionSettings { provider: Provider::ClaudeBedrock, ..settings.clone() };
        old_store.save_catalog(&bedrock, &ModelCatalog { models: vec![], default_model: Some("m".into()) }).unwrap();

        let store = Store::new(new.path().to_path_buf());
        let imported = store.import_from_standard(old.path()).unwrap();
        assert_eq!(imported, ["settings.json", "presets.json", "history.json", "models.json"]);
        let loaded: ConnectionSettings = read_json(&new.path().join("settings.json")).unwrap();
        assert_eq!(loaded.provider, Provider::ClaudeBedrock);
        assert_eq!(loaded.model.as_deref(), Some("jp.anthropic.m"));
        assert_eq!(loaded.bedrock.profile, "user1");
        assert_eq!(loaded.max_chars, 1234);
        assert!(loaded.defaults.chat_gpt_subscription.model.is_none());
        assert_eq!(store.load_presets().selected_preset_id, presets.selected_preset_id);
        let models: Vec<CachedCatalog> = read_json(&new.path().join("models.json")).unwrap();
        assert!(models.iter().all(|c| c.provider == Provider::ClaudeBedrock));

        // 2 回目は何もしない。
        assert!(store.import_from_standard(old.path()).unwrap().is_empty());
        // 壊れた settings.json は取り込まず、settings.json も作らない（次回もう一度試す）。
        let broken = tempfile::tempdir().unwrap();
        fs::write(broken.path().join("settings.json"), "{").unwrap();
        fs::write(broken.path().join("history.json"), "[").unwrap();
        let target = tempfile::tempdir().unwrap();
        let store2 = Store::new(target.path().to_path_buf());
        assert!(store2.import_from_standard(broken.path()).is_err());
        assert!(!target.path().join("settings.json").exists());
        fs::remove_file(broken.path().join("settings.json")).unwrap();
        assert!(store2.import_from_standard(broken.path()).unwrap().is_empty());
        assert!(!target.path().join("history.json").exists());
        assert!(store.import_from_standard(old.path()).unwrap().is_empty());
        // 取り込む物が無くても settings.json を作り、次回からは取り込まない。
        let empty = tempfile::tempdir().unwrap();
        let fresh = Store::new(empty.path().join("new"));
        assert!(fresh.import_from_standard(&empty.path().join("none")).unwrap().is_empty());
        assert!(empty.path().join("new").join("settings.json").is_file());
    }

    /// 通常版: 接続先が Bedrock の設定は Claude サブスクに切り替える（Bedrock の欄は残す）。
    #[cfg(feature = "subscription")]
    #[test]
    fn standard_switches_bedrock_to_subscription_and_keeps_bedrock_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf());
        let mut settings = ConnectionSettings { provider: Provider::ClaudeBedrock, model: Some("jp.anthropic.m".into()), ..ConnectionSettings::default() };
        settings.bedrock.profile = "user1".into();
        settings.defaults.claude_subscription.model = Some("sonnet".into());
        write_json(&dir.path().join("settings.json"), &settings).unwrap();
        let loaded = store.load_settings();
        assert_eq!(loaded.provider, Provider::ClaudeSubscription);
        assert_eq!(loaded.model.as_deref(), Some("sonnet"));
        store.save_settings(&settings).unwrap();
        let saved: ConnectionSettings = read_json(&dir.path().join("settings.json")).unwrap();
        assert_eq!(saved.provider, Provider::ClaudeSubscription);
        assert_eq!(saved.bedrock.profile, "user1");
    }

    #[test]
    fn export_and_import_assign_new_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.json");
        let presets = crate::rules::builtin_presets();
        export_presets(&path, &presets).unwrap();
        let imported = import_presets(&path).unwrap();
        assert_eq!(imported.len(), presets.len());
        assert!(imported.iter().all(|p| presets.iter().all(|q| q.id != p.id)));
        assert_eq!(imported[0].template, presets[0].template);

        fs::write(&path, r#"{"name":"単体","template":"{件名}"}"#).unwrap();
        let single = import_presets(&path).unwrap();
        assert_eq!(single[0].name, "単体");
        assert_eq!(single[0].max_length, 80);
    }
}
