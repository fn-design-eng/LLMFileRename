//! LLM に渡すツールの定義と検証（サブスク版の MCP サーバーと、Bedrock 直結で共通）。
//! ツールは `propose_filename`・`view_page`・`view_region` の 3 つだけで、名前の完全一致で扱う。

use std::sync::Arc;

use serde_json::{json, Value};

use crate::extract::{VisualSource, MAX_VIEW_CALLS};

pub const TOOL_NAME: &str = "propose_filename";
/// 画像・PDF のページの一部を高い解像度で返すツール（読み取りだけ。ファイルは変えない）。
pub const REGION_TOOL: &str = "view_region";
/// PDF のページ全体を画像で返すツール（読み取りだけ）。
pub const PAGE_TOOL: &str = "view_page";
const MAX_NAME_CHARS: usize = 200;
const MAX_REASON_CHARS: usize = 1000;

/// LLM が登録した命名案（検証済み）。
#[derive(Clone, Debug, PartialEq)]
pub struct Proposed {
    pub name: String,
    pub reason: String,
    pub confidence: f32,
}

/// ツール引数を検証する。エラー文は LLM に返され、再試行の手がかりになる。
pub(crate) fn validate(arguments: &serde_json::Map<String, Value>) -> Result<Proposed, String> {
    let name = arguments
        .get("name")
        .and_then(Value::as_str)
        .ok_or("`name` (string, file name without extension) is required.")?
        .trim()
        .to_owned();
    if name.is_empty() {
        return Err("`name` must not be empty. Call propose_filename again with a file name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "`name` is too long (max {MAX_NAME_CHARS} characters). Shorten it and call propose_filename again."
        ));
    }
    let reason = arguments
        .get("reason")
        .and_then(Value::as_str)
        .ok_or("`reason` (string) is required.")?
        .trim()
        .to_owned();
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err(format!("`reason` is too long (max {MAX_REASON_CHARS} characters)."));
    }
    let mut confidence = arguments
        .get("confidence")
        .and_then(Value::as_f64)
        .ok_or("`confidence` (number between 0 and 1) is required.")?;
    // 0〜100 のパーセントで答えてきた場合は 0〜1 に直す。
    if confidence > 1.0 && confidence <= 100.0 {
        confidence /= 100.0;
    }
    if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
        return Err("`confidence` must be a number between 0 and 1.".into());
    }
    Ok(Proposed { name, reason, confidence: confidence as f32 })
}

/// `view_page`・`view_region` の中身（MCP と Bedrock 直結で共通）。回数はファイル単位で数える（聞き直しでも増えない）。
/// エラー文は LLM に返す。
pub(crate) async fn view_image(
    visual: Option<Arc<VisualSource>>,
    tool: &str,
    arguments: serde_json::Map<String, Value>,
) -> Result<crate::extract::View, String> {
    {
        let Some(source) = visual else {
            return Err("Unknown tool.".into());
        };
        if tool == PAGE_TOOL && !source.is_pdf() {
            return Err("Unknown tool.".into());
        }
        if !source.take_call() {
            return Err(format!(
                "view_page and view_region can be used at most {MAX_VIEW_CALLS} times in total. Decide the name now and call propose_filename."
            ));
        }
        let number = |key: &str| arguments.get(key).and_then(Value::as_f64).unwrap_or(f64::NAN);
        let page = arguments
            .get("page")
            .and_then(Value::as_f64)
            .filter(|p| p.is_finite() && p.fract() == 0.0 && *p >= 1.0 && *p <= f64::from(u32::MAX))
            .map(|p| p as u32);
        let rect = (number("x"), number("y"), number("width"), number("height"));
        let is_page = tool == PAGE_TOOL;
        // 画像の展開・PDF の描画は時間がかかるので、別スレッドで行う。
        let made = tokio::task::spawn_blocking(move || {
            if is_page {
                source.page(page.ok_or("`page` (1-based page number) is required.")?)
            } else {
                source.region(page, rect)
            }
        })
        .await;
        match made {
            Ok(result) => result.map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// `propose_filename` の説明と入力の形。
pub(crate) const PROPOSE_DESCRIPTION: &str = "Register the proposed file name for the current file. Call this exactly once.";

pub(crate) fn propose_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["name", "reason", "confidence"],
        "properties": {
            "name": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_NAME_CHARS,
                "description": "Proposed file name WITHOUT the extension."
            },
            "reason": {
                "type": "string",
                "description": "Short explanation of why this name was chosen, based only on the provided content."
            },
            "confidence": {
                "type": "number",
                "minimum": 0,
                "maximum": 1,
                "description": "How sure you are, from 0 to 1."
            }
        }
    })
}

/// 画像を見るツールの（名前, 説明, 入力の形）。MCP と Bedrock 直結で共通。
pub(crate) fn view_tool_specs(pdf: bool) -> Vec<(&'static str, &'static str, Value)> {
    let fraction = |what: &str| json!({"type": "number", "minimum": 0, "maximum": 1, "description": what});
    let target = if pdf { "page" } else { "image" };
    let mut properties = serde_json::Map::new();
    let mut required = vec![json!("x"), json!("y"), json!("width"), json!("height")];
    if pdf {
        properties.insert("page".into(), json!({"type": "integer", "minimum": 1, "description": "Page number (1-based)."}));
        required.insert(0, json!("page"));
    }
    properties.insert("x".into(), fraction(&format!("Left edge, as a fraction of the whole {target} width (0 = left).")));
    properties.insert("y".into(), fraction(&format!("Top edge, as a fraction of the whole {target} height (0 = top).")));
    properties.insert("width".into(), fraction(&format!("Width as a fraction of the whole {target} width.")));
    properties.insert("height".into(), fraction(&format!("Height as a fraction of the whole {target} height.")));
    let region_schema = json!({"type": "object", "additionalProperties": false, "required": required, "properties": properties});
    let region_text = if pdf {
        "Return a part of a PDF page rendered at high resolution, to read small text such as a drawing title block. Coordinates are fractions (0 to 1) of the whole page, origin at the top-left. Values typed into PDF form fields are not drawn here (view_page shows them). Use only when needed."
    } else {
        "Return a part of the attached image at its original resolution, to read small text such as a drawing title block. Coordinates are fractions (0 to 1) of the whole image, origin at the top-left. Use only when needed."
    };
    let mut tools = Vec::new();
    if pdf {
        let page_schema = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["page"],
            "properties": {"page": {"type": "integer", "minimum": 1, "description": "Page number (1-based)."}}
        });
        tools.push((
            PAGE_TOOL,
            "Return one page of the PDF as an image. Use only when the extracted text is not enough to decide the name (for example a title block, stamps, or layout that the text does not show).",
            page_schema,
        ));
    }
    tools.push((REGION_TOOL, region_text, region_schema));
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(value: Value) -> serde_json::Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn validates_name_reason_and_confidence() {
        let ok = validate(&args(json!({"name":" 20240101_見積書 ","reason":"表題","confidence":0.8}))).unwrap();
        assert_eq!(ok.name, "20240101_見積書");
        assert!((ok.confidence - 0.8).abs() < 1e-6);
        // パーセント表記は 0..1 に直す。
        let pct = validate(&args(json!({"name":"a","reason":"r","confidence":85}))).unwrap();
        assert!((pct.confidence - 0.85).abs() < 1e-6);
        assert!(validate(&args(json!({"name":"  ","reason":"r","confidence":0.5}))).is_err());
        let long = "あ".repeat(201);
        assert!(validate(&args(json!({"name":long,"reason":"r","confidence":0.5}))).is_err());
        assert!(validate(&args(json!({"name":"a","reason":"r","confidence":-1}))).is_err());
        assert!(validate(&args(json!({"name":"a","reason":"r"}))).is_err());
    }
}
