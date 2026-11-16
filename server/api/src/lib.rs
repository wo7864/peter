//! 인바운드 어댑터: REST, WebSocket (이후 MCP).

mod guard;
mod sessions;
mod ws;

use std::{future::Future, sync::Arc};

use agent::SessionManager;
use axum::{
    Json, Router, middleware,
    routing::{get, post},
};
use serde::Serialize;
use tokio::net::TcpListener;

pub use guard::GuardConfig;
pub use sessions::{SendMessageRequest, SessionInfo};
pub use ws::{ClientMessage, ServerMessage, WS_PROTOCOL};

/// 핸들러가 공유하는 상태.
#[derive(Clone)]
struct AppState {
    sessions: Arc<SessionManager>,
}

/// `shutdown`이 끝날 때까지 요청을 처리한다.
pub async fn serve(
    listener: TcpListener,
    guard: GuardConfig,
    sessions: Arc<SessionManager>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(guard, sessions))
        .with_graceful_shutdown(shutdown)
        .await
}

/// 서버 전체 라우터. 모든 경로는 Host/Origin 검증과 토큰 인증을 거친다.
pub fn router(guard: GuardConfig, sessions: Arc<SessionManager>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/sessions", get(sessions::list).post(sessions::create))
        .route("/api/sessions/{id}/messages", post(sessions::send_message))
        .route("/api/sessions/{id}/cancel", post(sessions::cancel))
        .route("/ws/events", get(ws::events))
        .with_state(AppState { sessions })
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
