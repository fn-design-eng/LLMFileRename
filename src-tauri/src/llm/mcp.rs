//! ループバックの MCP サーバー。LLM が命名案を登録する `propose_filename` ツールと、
//! 画像ファイル・PDF のときだけ、画像を見るツール（`view_region`、PDF は `view_page` も）を公開する。
//! 1 ファイルごとに専用のサーバー（ポートとトークンは毎回新規）を立てる。

use std::sync::{Arc, Mutex};

use axum::{
    extract::Request,
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use rmcp::{
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    },
    service::{RequestContext, RoleServer},
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ErrorData, ServerHandler,
};
use base64::Engine as _;

use crate::extract::{VisualSource, MAX_VIEW_CALLS};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SERVER_NAME: &str = "llmfr";
pub const TOOL_NAME: &str = "propose_filename";
/// Claude Code 系アダプターが権限要求に載せる、MCP ツールの完全名。
pub const QUALIFIED_TOOL: &str = "mcp__llmfr__propose_filename";
/// 画像・PDF のページの一部を高い解像度で返すツール（読み取りだけ。ファイルは変えない）。
pub const REGION_TOOL: &str = "view_region";
pub const QUALIFIED_REGION_TOOL: &str = "mcp__llmfr__view_region";
/// PDF のページ全体を画像で返すツール（読み取りだけ）。
pub const PAGE_TOOL: &str = "view_page";
pub const QUALIFIED_PAGE_TOOL: &str = "mcp__llmfr__view_page";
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

#[derive(Clone, Default)]
struct ProposalServer {
    result: Arc<Mutex<Option<Proposed>>>,
    /// 画像を見るツールの元（画像ファイル・PDF）。無ければツールを出さない。
    visual: Option<Arc<VisualSource>>,
}

impl ProposalServer {
    fn record(&self, proposed: Proposed) -> Result<(), &'static str> {
        let mut slot = self.result.lock().map_err(|_| "The result is unavailable.")?;
        match slot.as_ref() {
            Some(previous) if previous == &proposed => Ok(()),
            Some(_) => Err("A file name was already registered for this file. Do not call the tool again; just finish."),
            None => {
                *slot = Some(proposed);
                Ok(())
            }
        }
    }
}

impl ProposalServer {
    async fn view(&self, tool: &str, arguments: serde_json::Map<String, Value>) -> CallToolResult {
        match view_image(self.visual.clone(), tool, arguments).await {
            Ok(view) => CallToolResult::success(vec![
                ContentBlock::text(view.description),
                ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(&view.png), "image/png"),
            ]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
        }
    }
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

/// 画像を見るツールの定義（PDF では `view_page` と、ページを指定する `view_region`）。
fn view_tools(pdf: bool) -> Vec<Tool> {
    view_tool_specs(pdf)
        .into_iter()
        .map(|(name, description, schema)| {
            Tool::new(name, description, Arc::new(schema.as_object().expect("object schema").clone()))
        })
        .collect()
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

impl ServerHandler for ProposalServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tool = Tool::new(
            TOOL_NAME,
            PROPOSE_DESCRIPTION,
            Arc::new(propose_schema().as_object().expect("object schema").clone()),
        );
        let mut tools = vec![tool];
        if let Some(source) = &self.visual {
            tools.extend(view_tools(source.is_pdf()));
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name == REGION_TOOL || request.name == PAGE_TOOL {
            return Ok(self.view(&request.name, request.arguments.unwrap_or_default()).await.into());
        }
        let outcome: Result<(), String> = if request.name == TOOL_NAME {
            let arguments = request.arguments.unwrap_or_default();
            validate(&arguments).and_then(|proposed| self.record(proposed).map_err(str::to_owned))
        } else {
            Err("Unknown tool.".into())
        };
        Ok(match outcome {
            Ok(()) => CallToolResult::success(vec![ContentBlock::text("Recorded. Finish now without further tool calls.")]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
        }
        .into())
    }
}

/// 1 ファイル分の MCP エンドポイント。Drop で停止する。
pub struct ProposalEndpoint {
    pub url: String,
    /// `Authorization` ヘッダーの値（`Bearer ...`）。
    pub authorization: String,
    server: ProposalServer,
    stop: CancellationToken,
}

impl ProposalEndpoint {
    /// `visual` があれば画像を見るツールを出す（画像ファイル・PDF）。それ以外のファイルは None。
    pub async fn start(visual: Option<Arc<VisualSource>>) -> Result<Self, String> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| format!("ローカル MCP サーバーを起動できませんでした ({error})"))?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let authorization = format!("Bearer {}", Uuid::new_v4());
        let expected = authorization.clone();
        let server = ProposalServer { visual, ..ProposalServer::default() };
        let handler = server.clone();
        let stop = CancellationToken::new();
        let service_stop = stop.clone();
        let config = StreamableHttpServerConfig::default()
            .with_allowed_hosts([address.to_string()])
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_cancellation_token(stop.clone());
        let service = StreamableHttpService::new(
            move || Ok(handler.clone()),
            LocalSessionManager::default().into(),
            config,
        );
        let router = Router::new().nest_service("/mcp", service).layer(middleware::from_fn(
            move |request: Request, next: Next| -> _ {
                let expected = expected.clone();
                async move { require_token(request, next, &expected).await }
            },
        ));
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(service_stop.cancelled_owned())
                .await;
        });
        Ok(Self { url: format!("http://{address}/mcp"), authorization, server, stop })
    }

    /// 登録済みの命名案。
    pub fn result(&self) -> Option<Proposed> {
        self.server.result.lock().ok().and_then(|slot| slot.clone())
    }
}

impl Drop for ProposalEndpoint {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn require_token(request: Request, next: Next, expected: &str) -> Response {
    if std::env::var_os("LLMFR_ACP_TRACE").is_some() {
        eprintln!(
            "[mcp] {} {} origin={} auth_ok={}",
            request.method(),
            request.uri().path(),
            request.headers().contains_key(header::ORIGIN),
            request.headers().get(header::AUTHORIZATION).is_some_and(|v| v.as_bytes() == expected.as_bytes())
        );
    }
    // ブラウザー経由（Origin 付き）の要求は受け付けない。
    if request.headers().contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if request
        .headers()
        .get(header::AUTHORIZATION)
        .is_none_or(|value| value.as_bytes() != expected.as_bytes())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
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

    #[test]
    fn view_tools_for_images_and_pdfs() {
        let names = |pdf| view_tools(pdf).iter().map(|t| t.name.to_string()).collect::<Vec<_>>();
        assert_eq!(names(false), [REGION_TOOL]);
        assert_eq!(names(true), [PAGE_TOOL, REGION_TOOL]);
        let region = view_tools(true).pop().unwrap();
        assert_eq!(region.input_schema["required"][0], "page");
    }

    #[test]
    fn keeps_first_result_and_accepts_identical_repeat() {
        let server = ProposalServer::default();
        let first = Proposed { name: "a".into(), reason: "r".into(), confidence: 0.5 };
        server.record(first.clone()).unwrap();
        server.record(first).unwrap();
        let other = Proposed { name: "b".into(), reason: "r".into(), confidence: 0.5 };
        assert!(server.record(other).is_err());
    }
}
