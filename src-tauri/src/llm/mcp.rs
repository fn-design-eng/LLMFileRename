//! ループバックの MCP サーバー。LLM が命名案を登録する `propose_filename` ツールと、
//! 画像ファイルのときだけ、範囲を切り出して見る `view_region` ツールを公開する。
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
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SERVER_NAME: &str = "llmfr";
pub const TOOL_NAME: &str = "propose_filename";
/// Claude Code 系アダプターが権限要求に載せる、MCP ツールの完全名。
pub const QUALIFIED_TOOL: &str = "mcp__llmfr__propose_filename";
/// 画像の一部を元の解像度で切り出して返すツール（読み取りだけ。ファイルは変えない）。
pub const REGION_TOOL: &str = "view_region";
pub const QUALIFIED_REGION_TOOL: &str = "mcp__llmfr__view_region";
/// 1 ファイルあたりの `view_region` の呼び出し回数の上限。
pub const MAX_REGION_CALLS: u32 = 6;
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
    /// 画像ファイルのときの元画像（`view_region` 用）。無ければツールを出さない。
    region: Option<Arc<crate::extract::RegionSource>>,
    region_calls: Arc<Mutex<u32>>,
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
    async fn view_region(&self, arguments: serde_json::Map<String, Value>) -> CallToolResult {
        let Some(source) = self.region.clone() else {
            return CallToolResult::error(vec![ContentBlock::text("Unknown tool.")]);
        };
        {
            let Ok(mut calls) = self.region_calls.lock() else {
                return CallToolResult::error(vec![ContentBlock::text("Unavailable.")]);
            };
            if *calls >= MAX_REGION_CALLS {
                return CallToolResult::error(vec![ContentBlock::text(format!(
                    "view_region can be used at most {MAX_REGION_CALLS} times. Decide the name now and call propose_filename."
                ))]);
            }
            *calls += 1;
        }
        let number = |key: &str| arguments.get(key).and_then(Value::as_f64).unwrap_or(f64::NAN);
        let (x, y, w, h) = (number("x"), number("y"), number("width"), number("height"));
        // 大きな画像の読み込み・切り出しは時間がかかるので、別スレッドで行う。
        match tokio::task::spawn_blocking(move || source.crop(x, y, w, h)).await {
            Ok(Ok(region)) => CallToolResult::success(vec![
                ContentBlock::text(region.description),
                ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(&region.png), "image/png"),
            ]),
            Ok(Err(error)) => CallToolResult::error(vec![ContentBlock::text(error)]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
        }
    }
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
        let schema = json!({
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
        });
        let tool = Tool::new(
            TOOL_NAME,
            "Register the proposed file name for the current file. Call this exactly once.",
            Arc::new(schema.as_object().expect("object schema").clone()),
        );
        let mut tools = vec![tool];
        if self.region.is_some() {
            let schema = json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["x", "y", "width", "height"],
                "properties": {
                    "x": {"type": "number", "minimum": 0, "maximum": 1, "description": "Left edge, as a fraction of the whole image width (0 = left)."},
                    "y": {"type": "number", "minimum": 0, "maximum": 1, "description": "Top edge, as a fraction of the whole image height (0 = top)."},
                    "width": {"type": "number", "exclusiveMinimum": 0, "maximum": 1, "description": "Width as a fraction of the whole image width."},
                    "height": {"type": "number", "exclusiveMinimum": 0, "maximum": 1, "description": "Height as a fraction of the whole image height."}
                }
            });
            tools.push(Tool::new(
                REGION_TOOL,
                "Return a part of the attached image at its original resolution, to read small text such as a drawing title block. Coordinates are fractions (0 to 1) of the whole image, origin at the top-left. Use only when needed.",
                Arc::new(schema.as_object().expect("object schema").clone()),
            ));
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name == REGION_TOOL {
            return Ok(self.view_region(request.arguments.unwrap_or_default()).await.into());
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
    /// `region` は画像ファイルのパス（`view_region` を出す）。それ以外のファイルは None。
    pub async fn start(region: Option<&std::path::Path>) -> Result<Self, String> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| format!("ローカル MCP サーバーを起動できませんでした ({error})"))?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let authorization = format!("Bearer {}", Uuid::new_v4());
        let expected = authorization.clone();
        let server = ProposalServer {
            region: region.map(|path| Arc::new(crate::extract::RegionSource::new(path))),
            ..ProposalServer::default()
        };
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
    fn keeps_first_result_and_accepts_identical_repeat() {
        let server = ProposalServer::default();
        let first = Proposed { name: "a".into(), reason: "r".into(), confidence: 0.5 };
        server.record(first.clone()).unwrap();
        server.record(first).unwrap();
        let other = Proposed { name: "b".into(), reason: "r".into(), confidence: 0.5 };
        assert!(server.record(other).is_err());
    }
}
