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
        settings
    }

    pub fn save_settings(&self, settings: &ConnectionSettings) -> Result<(), String> {
        write_json(&self.path("settings.json"), settings)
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
