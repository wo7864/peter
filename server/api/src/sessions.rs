//! 세션 REST API.

use std::path::PathBuf;

use agent::{ConversationOptions, DeleteOutcome, SessionSummary};
use axum::{
    Json,
    extract::{Path, Query, State},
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
    /// 에이전트가 일하는 폴더. 없으면 백엔드의 기본 폴더.
    pub work_dir: Option<String>,
    /// 세션 전용 워크트리를 만든 원래 저장소. 이때 `work_dir`은 워크트리 폴더다.
    pub repo: Option<String>,
    /// 세션 전용 워크트리의 브랜치.
    pub branch: Option<String>,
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
            work_dir: meta.work_dir,
            repo: meta.repo,
            branch: meta.branch,
            running: summary.running,
        }
    }
}

/// 세션 생성 요청. 본문 없이 보내도 된다.
#[derive(Debug, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateSessionRequest {
    /// 에이전트가 일할 폴더(절대 경로, 이미 있어야 한다). 세션을 만든 뒤에는 바꿀 수 없다.
    #[serde(default)]
    #[ts(optional)]
    pub work_dir: Option<String>,
    /// 작업 폴더가 git 저장소면 세션 전용 워크트리·브랜치를 만들어 그곳에서 일한다. 기본은 참.
    #[serde(default)]
    #[ts(optional)]
    pub worktree: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub struct DeleteQuery {
    /// 세션 워크트리에 커밋하지 않은 변경이 있어도 지운다.
    #[serde(default)]
    pub force: bool,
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

pub async fn create(
    State(state): State<AppState>,
    request: Option<Json<CreateSessionRequest>>,
) -> Response {
    let request = request.map(|Json(request)| request).unwrap_or_default();
    let created = match request.work_dir.as_deref().map(str::trim) {
        None | Some("") => state
            .sessions
            .create(ConversationOptions::default())
            .map_err(|error| store_failed(&error)),
        Some(dir) => {
            if !state.sessions.supports_work_dir() {
                return (
                    StatusCode::BAD_REQUEST,
                    "this backend does not support a work folder",
                )
                    .into_response();
            }
            let dir = match work_dir(dir) {
                Ok(dir) => dir,
                Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
            };
            state
                .sessions
                .create_in(&dir, request.worktree.unwrap_or(true))
                .map_err(|message| {
                    tracing::warn!(%message, "failed to create a work-folder session");
                    (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
                })
        }
    };
    match created {
        Ok(session) => {
            let info = SessionInfo::from(SessionSummary {
                meta: session.meta(),
                running: false,
            });
            (StatusCode::CREATED, Json(info)).into_response()
        }
        Err(response) => response,
    }
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Response {
    match state.sessions.delete(&SessionId::new(id), query.force) {
        Ok(DeleteOutcome::Deleted) => StatusCode::NO_CONTENT.into_response(),
        Ok(DeleteOutcome::NotFound) => not_found(),
        Ok(DeleteOutcome::Dirty) => (
            StatusCode::CONFLICT,
            "the session worktree has uncommitted changes",
        )
            .into_response(),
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

/// 절대 경로이고 이미 있는 폴더여야 한다. 끝의 경로 구분자는 뗀다.
fn work_dir(dir: &str) -> Result<PathBuf, String> {
    let trimmed = dir.trim_end_matches(['/', '\\']);
    // `C:\`처럼 뿌리만 남는 경로는 그대로 둔다.
    let path = PathBuf::from(if trimmed.ends_with(':') || trimmed.is_empty() {
        dir
    } else {
        trimmed
    });
    if !path.is_absolute() {
        return Err(format!("work_dir must be an absolute path: {dir}"));
    }
    if !path.is_dir() {
        return Err(format!("work_dir is not an existing folder: {dir}"));
    }
    Ok(path)
}

fn store_failed(error: &domain::session::StoreError) -> Response {
    tracing::error!(%error, "session store failed");
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "session not found").into_response()
}
