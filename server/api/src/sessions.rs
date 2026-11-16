//! 세션 REST API.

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
    pub running: bool,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SendMessageRequest {
    pub text: String,
}

pub async fn list(State(state): State<AppState>) -> Json<Vec<SessionInfo>> {
    Json(
        state
            .sessions
            .list()
            .into_iter()
            .map(|summary| SessionInfo {
                id: summary.id,
                running: summary.running,
            })
            .collect(),
    )
}

pub async fn create(State(state): State<AppState>) -> (StatusCode, Json<SessionInfo>) {
    let session = state.sessions.create();
    (
        StatusCode::CREATED,
        Json(SessionInfo {
            id: session.id().clone(),
            running: false,
        }),
    )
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

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "session not found").into_response()
}
