//! `session/new` の応答から、モデル・推論強度の選択肢を作る。

use serde_json::Value;

#[cfg(feature = "bedrock")]
use crate::model::ConnectionSettings;
use crate::model::{ModelCatalog, ModelChoice};

/// `configOptions` から id が一致するものを探す。
pub(crate) fn find_option<'a>(result: &'a Value, id: &str) -> Option<&'a Value> {
    result["configOptions"]
        .as_array()?
        .iter()
        .find(|option| option["id"] == id)
}

/// `configOptions` にある設定の現在値。
pub(crate) fn option_value<'a>(result: &'a Value, id: &str) -> Option<&'a str> {
    find_option(result, id)?["currentValue"].as_str()
}

/// `configOptions` にある設定の選択肢の値。
pub(crate) fn option_values(result: &Value, id: &str) -> Vec<String> {
    find_option(result, id)
        .and_then(|option| option["options"].as_array())
        .map(|options| options.iter().filter_map(|o| o["value"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Claude: `model` と `effort` の configOptions から作る。
/// 推論強度の選択肢はセッションの現在のモデル向けのもので、全モデルに同じ一覧を付ける
/// （実際に使えるかは、選択時に `set_config_option` の応答で確認する）。
pub(crate) fn claude_catalog(result: &Value) -> ModelCatalog {
    let efforts: Vec<String> = option_values(result, "effort")
        .into_iter()
        .filter(|value| value != "default")
        .collect();
    let models = find_option(result, "model")
        .and_then(|option| option["options"].as_array())
        .map(|options| {
            options
                .iter()
                .filter_map(|option| {
                    let id = option["value"].as_str()?.to_owned();
                    Some(ModelChoice {
                        name: option["name"].as_str().unwrap_or(&id).to_owned(),
                        description: option["description"].as_str().unwrap_or("").to_owned(),
                        efforts: efforts.clone(),
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    ModelCatalog { models, default_model: option_value(result, "model").map(str::to_owned) }
}

/// `gpt-x[high]` を (`gpt-x`, Some(`high`)) に分ける。
pub(crate) fn split_model_id(model_id: &str) -> (&str, Option<&str>) {
    if let Some(stripped) = model_id.strip_suffix(']') {
        if let Some((base, effort)) = stripped.rsplit_once('[') {
            return (base, Some(effort));
        }
    }
    (model_id, None)
}

/// Codex: `models.availableModels[].modelId`（`モデル[強度]`）を、モデルごとに強度をまとめる。
pub(crate) fn codex_catalog(result: &Value) -> ModelCatalog {
    let mut models: Vec<ModelChoice> = Vec::new();
    // 表示名・説明・順序は configOptions の model を優先する。
    if let Some(options) = find_option(result, "model").and_then(|o| o["options"].as_array()) {
        for option in options {
            if let Some(id) = option["value"].as_str() {
                models.push(ModelChoice {
                    id: id.to_owned(),
                    name: option["name"].as_str().unwrap_or(id).to_owned(),
                    description: option["description"].as_str().unwrap_or("").to_owned(),
                    efforts: Vec::new(),
                });
            }
        }
    }
    if let Some(available) = result["models"]["availableModels"].as_array() {
        for entry in available {
            let Some(model_id) = entry["modelId"].as_str() else { continue };
            let (base, effort) = split_model_id(model_id);
            let index = match models.iter().position(|m| m.id == base) {
                Some(index) => index,
                None => {
                    let name = entry["name"].as_str().unwrap_or(base);
                    // 「6.1 Terra (low)」の末尾の強度表記を外す。
                    let name = name.rsplit_once(" (").map_or(name, |(head, _)| head);
                    models.push(ModelChoice {
                        id: base.to_owned(),
                        name: name.to_owned(),
                        description: entry["description"].as_str().unwrap_or("").to_owned(),
                        efforts: Vec::new(),
                    });
                    models.len() - 1
                }
            };
            if let Some(effort) = effort {
                if !models[index].efforts.iter().any(|e| e == effort) {
                    models[index].efforts.push(effort.to_owned());
                }
            }
        }
    }
    let default_model = result["models"]["currentModelId"]
        .as_str()
        .map(|id| split_model_id(id).0.to_owned())
        .or_else(|| option_value(result, "model").map(str::to_owned));
    ModelCatalog { models, default_model }
}

/// Bedrock で選べる推論強度。
#[cfg(feature = "bedrock")]
pub(crate) fn bedrock_efforts() -> Vec<String> {
    super::bedrock::EFFORTS.iter().map(|e| (*e).to_owned()).collect()
}

/// Bedrock: 設定のモデル ID 一覧から作る。推論強度は全モデルに同じ選択肢を付ける
/// （モデルが対応していない値を選ぶと、Bedrock のエラーとして案内する）。
#[cfg(feature = "bedrock")]
pub(crate) fn bedrock_catalog(settings: &ConnectionSettings) -> ModelCatalog {
    let models: Vec<ModelChoice> = settings
        .bedrock
        .model_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
        .map(|id| ModelChoice {
            id: id.to_owned(),
            name: id.to_owned(),
            description: String::new(),
            efforts: bedrock_efforts(),
        })
        .collect();
    let default_model = models.first().map(|m| m.id.clone());
    ModelCatalog { models, default_model }
}

/// Bedrock で使うモデル ID（設定の選択 → 登録の先頭）。
#[cfg(feature = "bedrock")]
pub(crate) fn bedrock_model(settings: &ConnectionSettings) -> Option<String> {
    settings
        .model
        .clone()
        .filter(|m| !m.is_empty())
        .or_else(|| settings.bedrock.model_ids.iter().find(|id| !id.trim().is_empty()).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splits_codex_model_ids() {
        assert_eq!(split_model_id("gpt-6.1-terra[high]"), ("gpt-6.1-terra", Some("high")));
        assert_eq!(split_model_id("gpt-6.1-terra"), ("gpt-6.1-terra", None));
    }

    #[test]
    fn codex_efforts_are_grouped_per_model() {
        let result = json!({
            "models": {
                "currentModelId": "gpt-b[high]",
                "availableModels": [
                    {"modelId":"gpt-a[low]","name":"A (low)","description":"d"},
                    {"modelId":"gpt-a[high]","name":"A (high)","description":"d"},
                    {"modelId":"gpt-b[low]","name":"B (low)","description":"d2"},
                    {"modelId":"gpt-b[high]","name":"B (high)","description":"d2"}
                ]
            },
            "configOptions": [{"id":"model","currentValue":"gpt-b","options":[
                {"value":"gpt-b","name":"B","description":"model b"},
                {"value":"gpt-a","name":"A","description":null}
            ]}]
        });
        let catalog = codex_catalog(&result);
        assert_eq!(catalog.default_model.as_deref(), Some("gpt-b"));
        assert_eq!(catalog.models.len(), 2);
        assert_eq!(catalog.models[0].id, "gpt-b");
        assert_eq!(catalog.models[0].name, "B");
        assert_eq!(catalog.models[0].efforts, vec!["low", "high"]);
        assert_eq!(catalog.models[1].efforts, vec!["low", "high"]);
    }

    #[test]
    fn claude_catalog_reads_model_and_effort_options() {
        let result = json!({"configOptions":[
            {"id":"model","currentValue":"default","options":[
                {"value":"default","name":"Default","description":"x"},
                {"value":"haiku","name":"Haiku","description":"y"}]},
            {"id":"effort","currentValue":"default","options":[
                {"value":"default"},{"value":"low"},{"value":"high"}]}
        ]});
        let catalog = claude_catalog(&result);
        assert_eq!(catalog.models.len(), 2);
        assert_eq!(catalog.models[1].efforts, vec!["low", "high"]);
        assert_eq!(catalog.default_model.as_deref(), Some("default"));
    }

    #[test]
    #[cfg(feature = "bedrock")]
    fn bedrock_catalog_uses_configured_ids() {
        let mut settings = ConnectionSettings::default();
        settings.bedrock.model_ids = vec!["m1".into(), " ".into(), "m2".into()];
        let catalog = bedrock_catalog(&settings);
        assert_eq!(catalog.models.len(), 2);
        assert_eq!(catalog.default_model.as_deref(), Some("m1"));
        assert_eq!(catalog.models[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
    }
}
