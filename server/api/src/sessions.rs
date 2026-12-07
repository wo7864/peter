//! 세션 REST API.

use std::path::PathBuf;

use agent::{ConversationOptions, DeleteOutcome, SessionSummary, git};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    event::{AgentEvent, EventSink},
    ids::{ProjectId, SessionId},
    project::ProjectRole,
};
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
    /// 속한 프로젝트. 프로젝트 밖 대화면 없다.
    #[serde(default)]
    pub project: Option<ProjectId>,
    /// 프로젝트 안의 역할(코디네이터·스레드).
    #[serde(default)]
    pub role: Option<ProjectRole>,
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
            project: None,
            role: None,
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
            let links = state.projects.links();
            let infos: Vec<SessionInfo> = list
                .into_iter()
                .map(|summary| {
                    let mut info = SessionInfo::from(summary);
                    if let Some(link) = links.iter().find(|link| link.session == info.id) {
                        info.project = Some(link.project.clone());
                        info.role = Some(link.role);
                    }
                    info
                })
                .collect();
            Json(infos).into_response()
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
            state.projects.send(&session, request.text);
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

/// 작업 폴더의 커밋하지 않은 변경(HEAD 대비, 새 파일 포함).
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionChanges {
    /// 작업 폴더(워크트리).
    pub work_dir: String,
    /// 현재 브랜치. HEAD가 브랜치에 붙어 있지 않으면 없다.
    pub branch: Option<String>,
    pub files: Vec<ChangedFileInfo>,
    /// 통합 diff 글.
    pub patch: String,
    /// diff가 너무 길어 잘렸는지.
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangedFileInfo {
    pub path: String,
    /// `A` | `M` | `D` | `R` 등.
    pub status: String,
    /// 바이너리 파일이면 없다.
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommitRequest {
    pub message: String,
}

/// 변경 버리기. `path`가 없으면 모든 변경을 버린다.
#[derive(Debug, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiscardRequest {
    #[serde(default)]
    #[ts(optional)]
    pub path: Option<String>,
}

/// 세션의 작업 폴더와 턴 진행 여부. 작업 폴더가 없으면 오류 응답.
fn session_folder(state: &AppState, id: &str) -> Result<(PathBuf, bool), (StatusCode, String)> {
    let Some(session) = state.sessions.get(&SessionId::new(id)) else {
        return Err((StatusCode::NOT_FOUND, "session not found".into()));
    };
    match session.meta().work_dir {
        Some(dir) => Ok((PathBuf::from(dir), session.is_running())),
        None => Err((
            StatusCode::BAD_REQUEST,
            "this session has no work folder".into(),
        )),
    }
}

/// git 명령을 막힘 없는 스레드에서 실행한다. git 오류는 409로 돌려준다.
async fn run_git<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, (StatusCode, String)> {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(message)) => Err((StatusCode::CONFLICT, message)),
        Err(error) => Err((StatusCode::INTERNAL_SERVER_ERROR, error.to_string())),
    }
}

pub async fn changes(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let (dir, _) = match session_folder(&state, &id) {
        Ok(found) => found,
        Err(error) => return error.into_response(),
    };
    let result = run_git(move || {
        let found = git::changes(&dir)?;
        let branch = git::git(&dir, &["branch", "--show-current"])
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        Ok(SessionChanges {
            work_dir: dir.to_string_lossy().into_owned(),
            branch,
            files: found
                .files
                .into_iter()
                .map(|file| ChangedFileInfo {
                    path: file.path,
                    status: file.status,
                    additions: file.additions,
                    deletions: file.deletions,
                })
                .collect(),
            patch: found.patch,
            truncated: found.truncated,
        })
    })
    .await;
    match result {
        Ok(changes) => Json(changes).into_response(),
        Err(error) => error.into_response(),
    }
}

pub async fn commit_changes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<CommitRequest>,
) -> Response {
    let message = request.message.trim().to_owned();
    if message.is_empty() {
        return (StatusCode::BAD_REQUEST, "message must not be empty").into_response();
    }
    let (dir, _) = match session_folder(&state, &id) {
        Ok(found) => found,
        Err(error) => return error.into_response(),
    };
    match run_git(move || git::commit_all(&dir, &message)).await {
        Ok(commit) => Json(serde_json::json!({ "commit": commit })).into_response(),
        Err(error) => error.into_response(),
    }
}

pub async fn discard_changes(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Option<Json<DiscardRequest>>,
) -> Response {
    let request = request.map(|Json(request)| request).unwrap_or_default();
    let (dir, running) = match session_folder(&state, &id) {
        Ok(found) => found,
        Err(error) => return error.into_response(),
    };
    if running {
        return (
            StatusCode::CONFLICT,
            "the session is running; cancel the turn first",
        )
            .into_response();
    }
    match run_git(move || git::discard(&dir, request.path.as_deref())).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error.into_response(),
    }
}

/// 작업 폴더를 체크포인트 상태로 되돌린다. 되돌리기 전 상태도 체크포인트로 남겨 이벤트로 알린다.
pub async fn restore_checkpoint(
    State(state): State<AppState>,
    Path((id, commit)): Path<(String, String)>,
) -> Response {
    let (dir, running) = match session_folder(&state, &id) {
        Ok(found) => found,
        Err(error) => return error.into_response(),
    };
    if running {
        return (
            StatusCode::CONFLICT,
            "the session is running; cancel the turn first",
        )
            .into_response();
    }
    let session_id = id.clone();
    let target = commit.clone();
    match run_git(move || git::restore_checkpoint(&dir, &session_id, &target)).await {
        Ok(backup) => {
            if let Some(session) = state.sessions.get(&SessionId::new(id)) {
                session
                    .log()
                    .emit(AgentEvent::CheckpointRestored { commit, backup });
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => error.into_response(),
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
