//! Peter 서버 CLI 진입점.

use app::config::Config;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;
    app::run(config, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}
