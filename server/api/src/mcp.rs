//! MCP 서버(Streamable HTTP). 에이전트와 같은 도구 레지스트리를 외부 MCP 클라이언트에 노출한다.
//! 인증과 Host/Origin 검증은 라우터의 guard 미들웨어가 맡는다.

use std::sync::Arc;

use agent::ToolRegistry;
use domain::{
    event::{AgentEvent, EventSink},
    message::ToolResultContent,
    tool::{ToolContext, ToolKind, ToolOutput},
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

pub type McpService = StreamableHttpService<McpServer, LocalSessionManager>;

/// 세션 없이(요청마다 독립) JSON으로 응답하는 MCP 서비스.
pub fn service(tools: ToolRegistry, allowed_hosts: Vec<String>) -> McpService {
    let server = McpServer {
        tools: Arc::new(tools),
    };
    let mut config = StreamableHttpServerConfig::default().with_allowed_hosts(allowed_hosts);
    config.legacy_session_mode = false;
    config.json_response = true;
    StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(LocalSessionManager::default()),
        config,
    )
}

#[derive(Clone)]
pub struct McpServer {
    tools: Arc<ToolRegistry>,
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "agent-server",
                env!("CARGO_PKG_VERSION"),
            ));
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
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = self
            .tools
            .toolsets()
            .iter()
            .flat_map(|toolset| &toolset.tools)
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
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(tool) = self.tools.get(&request.name) else {
            return Err(ErrorData::invalid_params(
                format!("unknown tool `{}`", request.name),
                None,
            ));
        };
        let input = Value::Object(request.arguments.unwrap_or_default());
        tracing::info!(tool = %request.name, %input, "mcp tool call");
        let ctx = ToolContext {
            sink: &NoSink,
            session_id: None,
        };
        let output = tool.call(input, &ctx).await;
        tracing::info!(tool = %request.name, is_error = output.is_error, "mcp tool done");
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

/// MCP 호출에는 이벤트를 받을 세션 UI가 없다.
struct NoSink;

impl EventSink for NoSink {
    fn emit(&self, _event: AgentEvent) {}
}
