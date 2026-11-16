//! 컴포지션 루트: 설정을 읽고 의존성을 조립해 서버를 띄운다.

mod config;

use std::net::{Ipv4Addr, SocketAddr};

use anyhow::Context;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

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

    tracing::info!("listening on http://{address}");
    tracing::info!("web UI: {}/#token={}", config.web_origin, config.token);

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    api::serve(listener, config.guard(), shutdown)
        .await
        .context("server error")
}
