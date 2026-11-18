//! 컴포지션 루트: 설정을 읽고 의존성을 조립해 서버를 띄운다.

mod config;

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

use agent::{
    AgentConfig, AgentRuntime, BackendInfo, SessionManager, ToolRegistry, system_prompt, tools,
};
use anyhow::Context;
use codex::CodexBackend;
use device_android::{AndroidCatalog, AndroidSdk};
use domain::{session::SessionStore, usage::UsageSource};
use llm::anthropic::AnthropicProvider;
use store_sqlite::SqliteStore;
use tracing_subscriber::EnvFilter;

use crate::config::{Backend, Config};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, config.port));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("failed to bind {address}"))?;

    match &config.backend {
        Backend::Codex(codex) => tracing::info!(
            model = %codex.model,
            effort = %codex.effort,
            program = %codex.program.display(),
            home = %codex.home.display(),
            "agent backend: codex app-server"
        ),
        Backend::Anthropic(anthropic) => {
            if anthropic.api_key.is_none() {
                tracing::warn!("ANTHROPIC_API_KEY is not set; chat requests will fail until it is");
            }
            tracing::info!(model = %anthropic.model, effort = %anthropic.effort, "agent backend: anthropic");
        }
    }
    tracing::info!("listening on http://{address}");
    tracing::info!("web UI: {}/#token={}", config.web_origin, config.token);

    let guard = config.guard();
    let sdk = AndroidSdk::locate();
    tracing::info!(adb = %sdk.adb.display(), emulator = %sdk.emulator.display(), "android sdk");
    let android = Arc::new(AndroidCatalog::new(sdk));
    let store: Arc<dyn SessionStore> = Arc::new(
        SqliteStore::open(&config.db)
            .with_context(|| format!("failed to open the session DB {}", config.db.display()))?,
    );
    tracing::info!(path = %config.db.display(), "session db");
    let tools = build_tools(&config, &android)?;
    let mcp_tools = mcp_tools(&tools)?;
    tracing::info!(tools = mcp_tools.specs().len(), "mcp endpoint: /mcp");
    let (sessions, usage) = build_sessions(config, tools, Arc::clone(&store))?;
    let services = api::Services {
        sessions: Arc::new(sessions),
        devices: Arc::clone(&android) as _,
        emulators: android as _,
        usage,
        mcp_tools,
    };
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let result = api::serve(listener, guard, services, shutdown)
        .await
        .context("server error");
    store.flush();
    result
}

fn build_sessions(
    config: Config,
    tools: ToolRegistry,
    store: Arc<dyn SessionStore>,
) -> anyhow::Result<(SessionManager, Option<Arc<dyn UsageSource>>)> {
    let instructions = system_prompt(&tools);
    Ok(match config.backend {
        Backend::Codex(codex) => {
            let home = codex.home.clone();
            let backend = CodexBackend::new(codex, tools, instructions)
                .with_context(|| format!("failed to prepare CODEX_HOME {}", home.display()))?;
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Anthropic(anthropic) => {
            let info = BackendInfo {
                backend: "anthropic".into(),
                model: anthropic.model.clone(),
            };
            let runtime = AgentRuntime {
                provider: Arc::new(AnthropicProvider::new(anthropic)),
                tools,
                config: AgentConfig {
                    system_prompt: instructions,
                    max_iterations: config.max_iterations,
                },
                info,
            };
            (SessionManager::new(runtime, store), None)
        }
    })
}

/// MCP로 노출할 도구. `agent` 툴셋(할 일, 서브에이전트)은 에이전트 세션 안에서만 의미가 있어 뺀다.
fn mcp_tools(tools: &ToolRegistry) -> anyhow::Result<ToolRegistry> {
    let mut registry = ToolRegistry::new();
    for toolset in tools.toolsets() {
        if toolset.id != "agent" {
            registry = registry.with_toolset(toolset.clone())?;
        }
    }
    Ok(registry)
}

/// 설정에서 켠 툴셋만 등록한다.
fn build_tools(config: &Config, android: &Arc<AndroidCatalog>) -> anyhow::Result<ToolRegistry> {
    let playbooks = playbooks::load(&config.playbooks)
        .with_context(|| format!("failed to read playbooks in {}", config.playbooks.display()))?;
    tracing::info!(dir = %config.playbooks.display(), count = playbooks.len(), "playbooks");
    let available = [
        device_android::toolset(Arc::clone(android)),
        playbooks::toolset(config.playbooks.clone(), &playbooks),
        rankingdak::toolset(Arc::clone(android)),
        tools::agent_toolset(),
        tools::debug_toolset(),
    ];
    let mut registry = ToolRegistry::new();
    for id in &config.toolsets {
        let toolset = available
            .iter()
            .find(|toolset| &toolset.id == id)
            .with_context(|| {
                let ids: Vec<&str> = available
                    .iter()
                    .map(|toolset| toolset.id.as_str())
                    .collect();
                format!(
                    "unknown toolset `{id}` in AGENT_TOOLSETS (available: {})",
                    ids.join(", ")
                )
            })?;
        registry = registry.with_toolset(toolset.clone())?;
    }
    Ok(registry)
}
