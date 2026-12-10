//! CLI 에이전트에게 우리 도구를 MCP(Streamable HTTP)로 빌려주는 다리.
//!
//! - 루프백 주소에 서버 하나를 띄우고, 턴마다 무작위 키로 `/mcp/<키>` 주소를 연다.
//! - CLI가 도구를 부르면 그 키를 가진 턴으로 요청을 넘긴다. 실제 실행은 턴 쪽에서
//!   세션 맥락(`ToolContext`, 이벤트 싱크)을 갖고 한다. 그래야 `agent` 툴셋도 쓰고 UI에 도구 호출이 보인다.
//! - 키는 턴이 끝나면 닫힌다. 키를 모르는 요청은 도구 목록도 받지 못한다.

use domain::sys::lock;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use agent::ToolRegistry;
use domain::{
    message::ToolResultContent,
    tool::{ToolKind, ToolOutput},
};
use rmcp::{
    ErrorData, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
        ToolAnnotations,
    },
    service::{RequestContext, RoleServer},
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde_json::Value;
use tokio::sync::{OnceCell, mpsc, oneshot};

/// MCP 서버 이름. CLI는 도구 이름을 `mcp__peter__<도구>`처럼 이 이름으로 묶는다.
pub const SERVER_NAME: &str = "peter";

/// CLI가 부른 도구 하나. 턴이 실행하고 `reply`로 결과를 돌려준다.
pub struct ToolRequest {
    pub name: String,
    pub input: Value,
    pub reply: oneshot::Sender<ToolOutput>,
}

/// 열린 턴 하나: 도구 요청을 넘길 곳과, 보여 줄 도구 이름(없으면 전부).
#[derive(Clone)]
struct OpenTurn {
    sender: mpsc::UnboundedSender<ToolRequest>,
    allow: Option<Arc<Vec<String>>>,
    hidden: Arc<Vec<String>>,
}

impl OpenTurn {
    fn allows(&self, name: &str) -> bool {
        !self.hidden.iter().any(|hidden| hidden == name)
            && self
                .allow
                .as_ref()
                .is_none_or(|allow| allow.iter().any(|allowed| allowed == name))
    }
}

type Turns = Arc<Mutex<HashMap<String, OpenTurn>>>;

/// 모든 CLI 대화가 공유하는 다리. 서버는 처음 쓸 때 띄운다.
pub struct ToolBridge {
    tools: Arc<ToolRegistry>,
    turns: Turns,
    address: OnceCell<std::net::SocketAddr>,
}

/// 턴 하나에 열린 주소. 떨어뜨리면 닫힌다.
pub struct BridgeTurn {
    pub url: String,
    pub requests: mpsc::UnboundedReceiver<ToolRequest>,
    key: String,
    turns: Turns,
}

impl Drop for BridgeTurn {
    fn drop(&mut self) {
        lock(&self.turns).remove(&self.key);
    }
}

impl ToolBridge {
    pub fn new(tools: ToolRegistry) -> Self {
        Self {
            tools: Arc::new(tools),
            turns: Arc::default(),
            address: OnceCell::new(),
        }
    }

    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    /// `key` 주소를 턴 동안 연다. 서버가 아직 없으면 띄운다.
    /// `allow`가 있으면 그 이름의 도구만 보여 주고 실행한다. `hidden`(도구 이름·툴셋 id)은 뺀다.
    pub async fn open(
        &self,
        key: &str,
        allow: Option<Vec<String>>,
        mut hidden: Vec<String>,
    ) -> Result<BridgeTurn, String> {
        for toolset in self.tools.toolsets() {
            if hidden.contains(&toolset.id) {
                hidden.extend(toolset.tools.iter().map(|tool| tool.spec().name));
            }
        }
        let address = self
            .address
            .get_or_try_init(|| self.serve())
            .await
            .copied()?;
        let key = key.to_owned();
        let (sender, requests) = mpsc::unbounded_channel();
        lock(&self.turns).insert(
            key.clone(),
            OpenTurn {
                sender,
                allow: allow.map(Arc::new),
                hidden: Arc::new(hidden),
            },
        );
        Ok(BridgeTurn {
            url: format!("http://{address}/mcp/{key}"),
            requests,
            key,
            turns: Arc::clone(&self.turns),
        })
    }

    async fn serve(&self) -> Result<std::net::SocketAddr, String> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|error| format!("도구 다리(MCP)를 열지 못했습니다: {error}"))?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let server = BridgeServer {
            tools: Arc::clone(&self.tools),
            turns: Arc::clone(&self.turns),
        };
        let mut config = StreamableHttpServerConfig::default();
        config.legacy_session_mode = false;
        config.json_response = true;
        let service: StreamableHttpService<BridgeServer, LocalSessionManager> =
            StreamableHttpService::new(
                move || Ok(server.clone()),
                Arc::new(LocalSessionManager::default()),
                config,
            );
        let router = axum::Router::new().route_service("/mcp/{key}", service);
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                tracing::error!(%error, "tool bridge stopped");
            }
        });
        tracing::info!(%address, "cli tool bridge listening");
        Ok(address)
    }
}

#[derive(Clone)]
struct BridgeServer {
    tools: Arc<ToolRegistry>,
    turns: Turns,
}

impl BridgeServer {
    /// 요청 주소의 키로 열린 턴을 찾는다.
    fn turn(&self, context: &RequestContext<RoleServer>) -> Result<OpenTurn, ErrorData> {
        let key = context
            .extensions
            .get::<http::request::Parts>()
            .and_then(|parts| parts.uri.path().rsplit('/').next().map(str::to_owned))
            .unwrap_or_default();
        lock(&self.turns)
            .get(&key)
            .cloned()
            .ok_or_else(|| ErrorData::invalid_request("this tool session is closed", None))
    }
}

impl ServerHandler for BridgeServer {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION")));
        let instructions: Vec<&str> = self
            .tools
            .toolsets()
            .iter()
            .filter_map(|toolset| toolset.instructions.as_deref())
            .collect();
        if !instructions.is_empty() {
            config = config.with_instructions(instructions.join("\n\n"));
        }
        config
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let turn = self.turn(&context)?;
        let tools = self
            .tools
            .all_tools()
            .into_iter()
            .filter(|tool| turn.allows(&tool.spec().name))
            .map(|tool| {
                let spec = tool.spec();
                let schema = match spec.input_schema {
                    Value::Object(schema) => schema,
                    _ => serde_json::Map::new(),
                };
                let read_only = tool.kind() == ToolKind::Observe;
                Tool::new(spec.name, spec.description, schema)
                    .with_annotations(ToolAnnotations::new().read_only(read_only))
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let turn = self.turn(&context)?;
        if !turn.allows(&request.name) {
            return Ok(to_result(ToolOutput::error(format!(
                "`{}` 도구는 이 대화에서 쓸 수 없습니다.",
                request.name
            )))
            .into());
        }
        let (reply, result) = oneshot::channel();
        turn.sender
            .send(ToolRequest {
                name: request.name.to_string(),
                input: Value::Object(request.arguments.unwrap_or_default()),
                reply,
            })
            .map_err(|_| ErrorData::invalid_request("this tool session is closed", None))?;
        let output = result
            .await
            .unwrap_or_else(|_| ToolOutput::error("The turn ended before the tool finished."));
        Ok(to_result(output).into())
    }
}

fn to_result(output: ToolOutput) -> CallToolResult {
    let content = output
        .content
        .into_iter()
        .map(|part| match part {
            ToolResultContent::Text { text } => ContentBlock::text(text),
            ToolResultContent::Image { media_type, data } => ContentBlock::image(data, media_type),
        })
        .collect();
    if output.is_error {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    }
}
