//! 세션 REST API.

use std::path::PathBuf;

use agent::{
    DeleteOutcome, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS_PER_MESSAGE, SessionSummary, git,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine as _;
use domain::{
    event::{AgentEvent, EventSink},
    ids::{ProjectId, SessionId},
    project::ProjectRole,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{AppState, error::failed};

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
    /// 속한 프로젝트. 서버가 막 만든 대화는 기본 프로젝트에 들어가기 전이라 잠깐 없을 수 있다.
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

#[derive(Debug, Default, Deserialize)]
pub struct DeleteQuery {
    /// 세션 워크트리에 커밋하지 않은 변경이 있어도 지운다.
    #[serde(default)]
    pub force: bool,
}

/// 클라이언트가 메시지와 함께 올리는 이미지 페이로드.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ImageUpload {
    /// MIME 타입(`image/png`, `image/jpeg`, `image/webp`, `image/gif`).
    pub media_type: String,
    /// base64로 인코딩된 이미지 바이트.
    pub data: String,
    /// 원본 파일명(선택).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SendMessageRequest {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<ImageUpload>>", optional)]
    pub images: Vec<ImageUpload>,
    /// 음성으로 보낸 메시지면 녹음 길이(ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub voice_ms: Option<u64>,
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
        Err(error) => failed(&error),
    }
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Response {
    let id = SessionId::new(id);
    let link = state.projects.link(&id);
    match state.sessions.delete(&id, query.force) {
        Ok(DeleteOutcome::Deleted) => {
            if let Some(link) = link {
                state.projects.forget_session(&link.project, &id);
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(DeleteOutcome::NotFound) => not_found(),
        Ok(DeleteOutcome::Dirty) => (
            StatusCode::CONFLICT,
            "the session worktree has uncommitted changes",
        )
            .into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn send_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<SendMessageRequest>,
) -> Response {
    if request.text.trim().is_empty() && request.images.is_empty() {
        return (StatusCode::BAD_REQUEST, "text or images must not be empty").into_response();
    }
    if request.images.len() > MAX_ATTACHMENTS_PER_MESSAGE {
        return (
            StatusCode::BAD_REQUEST,
            format!(
                "이미지는 한 번에 최대 {MAX_ATTACHMENTS_PER_MESSAGE}장까지 첨부할 수 있습니다."
            ),
        )
            .into_response();
    }
    let session_id = SessionId::new(id);
    let Some(session) = state.sessions.get(&session_id) else {
        return not_found();
    };
    let mut saved = Vec::with_capacity(request.images.len());
    for image in request.images {
        let raw = image
            .data
            .split_once(";base64,")
            .map_or(image.data.as_str(), |(_, rest)| rest);
        // base64 길이를 먼저 확인해 과도한 디코딩 메모리 할당을 막는다.
        if raw.len() > (MAX_ATTACHMENT_BYTES / 3 + 4) * 4 {
            cleanup_files(&saved);
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                format!(
                    "이미지 크기는 최대 {}MB까지 지원합니다.",
                    MAX_ATTACHMENT_BYTES / (1024 * 1024)
                ),
            )
                .into_response();
        }
        let bytes = match base64::engine::general_purpose::STANDARD.decode(raw.trim()) {
            Ok(bytes) => bytes,
            Err(_) => {
                cleanup_files(&saved);
                return (
                    StatusCode::BAD_REQUEST,
                    "잘못된 base64 이미지 데이터입니다.",
                )
                    .into_response();
            }
        };
        match state
            .sessions
            .save_attachment(&session_id, &image.media_type, image.name, &bytes)
        {
            Ok(record) => saved.push(record),
            Err(message) => {
                cleanup_files(&saved);
                return (StatusCode::BAD_REQUEST, message).into_response();
            }
        }
    }
    state
        .projects
        .send_from_user(&session, request.text, saved, request.voice_ms);
    StatusCode::ACCEPTED.into_response()
}

fn cleanup_files(records: &[domain::session::StoredAttachment]) {
    for record in records {
        let _ = std::fs::remove_file(&record.path);
    }
}

pub async fn attachment(
    State(state): State<AppState>,
    Path((id, attachment_id)): Path<(String, String)>,
) -> Response {
    let record = match state
        .sessions
        .get_attachment(&SessionId::new(id), &attachment_id)
    {
        Ok(Some(record)) => record,
        Ok(None) => return (StatusCode::NOT_FOUND, "attachment not found").into_response(),
        Err(error) => return failed(&error),
    };
    let bytes = match tokio::fs::read(&record.path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (StatusCode::NOT_FOUND, "attachment file not found").into_response();
        }
        Err(error) => {
            tracing::error!(%error, path = %record.path, "failed to read attachment file");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to read attachment",
            )
                .into_response();
        }
    };
    let content_type = HeaderValue::from_str(&record.attachment.media_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    (
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=31536000, immutable"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        bytes,
    )
        .into_response()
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

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "session not found").into_response()
}
