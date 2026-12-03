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

use crate::extract::VisualSource;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) use super::tools::{
    propose_schema, validate, view_image, view_tool_specs, Proposed, PAGE_TOOL, PROPOSE_DESCRIPTION, REGION_TOOL, TOOL_NAME,
};

pub const SERVER_NAME: &str = "llmfr";
/// Claude Code 系アダプターが権限要求に載せる、MCP ツールの完全名。
pub const QUALIFIED_TOOL: &str = "mcp__llmfr__propose_filename";
pub const QUALIFIED_REGION_TOOL: &str = "mcp__llmfr__view_region";
pub const QUALIFIED_PAGE_TOOL: &str = "mcp__llmfr__view_page";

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

/// 画像を見るツールの定義（PDF では `view_page` と、ページを指定する `view_region`）。
fn view_tools(pdf: bool) -> Vec<Tool> {
    view_tool_specs(pdf)
        .into_iter()
        .map(|(name, description, schema)| {
            Tool::new(name, description, Arc::new(schema.as_object().expect("object schema").clone()))
        })
        .collect()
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
