//! 컴포지션 루트: 설정을 읽고 의존성을 조립해 서버를 띄운다.

mod config;

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

use agent::{AgentConfig, AgentRuntime, SYSTEM_PROMPT, SessionManager, ToolRegistry, tools};
use anyhow::Context;
use codex::CodexBackend;
use llm::anthropic::AnthropicProvider;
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
    let sessions = Arc::new(build_sessions(config)?);
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    api::serve(listener, guard, sessions, shutdown)
        .await
        .context("server error")
}

fn build_sessions(config: Config) -> anyhow::Result<SessionManager> {
    // 디바이스 어댑터 전까지는 루프를 검증하기 위한 개발용 도구만 둔다.
    let tools = ToolRegistry::new()
        .with(tools::EchoTool)
        .with(tools::SleepTool);
    Ok(match config.backend {
        Backend::Codex(codex) => {
            let home = codex.home.clone();
            let backend = CodexBackend::new(codex, tools, SYSTEM_PROMPT.to_owned())
                .with_context(|| format!("failed to prepare CODEX_HOME {}", home.display()))?;
            SessionManager::new(backend)
        }
        Backend::Anthropic(anthropic) => SessionManager::new(AgentRuntime {
            provider: Arc::new(AnthropicProvider::new(anthropic)),
            tools,
            config: AgentConfig {
                system_prompt: SYSTEM_PROMPT.to_owned(),
                max_iterations: config.max_iterations,
            },
        }),
    })
}
