//! 세션 REST API.

use agent::SessionSummary;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::ids::SessionId;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::AppState;

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionInfo {
    pub id: SessionId,
    pub title: Option<String>,
    /// 생성 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub created_at: u64,
    pub backend: String,
    pub model: String,
    pub running: bool,
}

impl From<SessionSummary> for SessionInfo {
    fn from(summary: SessionSummary) -> Self {
        let meta = summary.meta;
        Self {
            id: meta.id,
            title: meta.title,
            created_at: meta.created_at,
            backend: meta.backend,
            model: meta.model,
            running: summary.running,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SendMessageRequest {
    pub text: String,
}

pub async fn list(State(state): State<AppState>) -> Response {
    match state.sessions.list() {
        Ok(list) => {
            Json(list.into_iter().map(SessionInfo::from).collect::<Vec<_>>()).into_response()
        }
        Err(error) => store_failed(&error),
    }
}

pub async fn create(State(state): State<AppState>) -> Response {
    match state.sessions.create() {
        Ok(session) => {
            let info = SessionInfo::from(SessionSummary {
                meta: session.meta(),
                running: false,
            });
            (StatusCode::CREATED, Json(info)).into_response()
        }
        Err(error) => store_failed(&error),
    }
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.sessions.delete(&SessionId::new(id)) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => not_found(),
        Err(error) => store_failed(&error),
    }
}

pub async fn send_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<SendMessageRequest>,
) -> Response {
    if request.text.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "text must not be empty").into_response();
    }
    match state.sessions.get(&SessionId::new(id)) {
        Some(session) => {
            session.send(request.text);
            StatusCode::ACCEPTED.into_response()
        }
        None => not_found(),
    }
}

pub async fn cancel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.sessions.get(&SessionId::new(id)) {
        Some(session) => {
            session.cancel();
            StatusCode::ACCEPTED.into_response()
        }
        None => not_found(),
    }
}

fn store_failed(error: &domain::session::StoreError) -> Response {
    tracing::error!(%error, "session store failed");
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "session not found").into_response()
}
