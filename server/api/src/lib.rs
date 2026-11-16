//! 인바운드 어댑터: REST, WebSocket (이후 MCP).

mod guard;
mod ws;

use std::{future::Future, sync::Arc};

use axum::{Json, Router, middleware, routing::get};
use serde::Serialize;
use tokio::net::TcpListener;

pub use guard::GuardConfig;
pub use ws::{ClientMessage, ServerMessage, WS_PROTOCOL};

/// `shutdown`이 끝날 때까지 요청을 처리한다.
pub async fn serve(
    listener: TcpListener,
    guard: GuardConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(guard))
        .with_graceful_shutdown(shutdown)
        .await
}

/// 서버 전체 라우터. 모든 경로는 Host/Origin 검증과 토큰 인증을 거친다.
pub fn router(guard: GuardConfig) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/ws/events", get(ws::events))
        .layer(middleware::from_fn_with_state(
            Arc::new(guard),
            guard::check,
        ))
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}
