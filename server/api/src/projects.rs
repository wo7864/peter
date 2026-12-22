//! 프로젝트·아티팩트 REST API.

use agent::{
    NewProject, ProjectDetail, ProjectError, ProjectOverview, ProjectPatch, ThreadSummary,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    ids::{ArtifactId, ProjectId, SessionId},
    project::{Artifact, Project},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{AppState, error::failed};

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ThreadInfo {
    pub id: SessionId,
    pub title: Option<String>,
    pub running: bool,
    pub resolved: bool,
    /// 동시 실행 한도에 걸려 대기열에 있는지.
    pub queued: bool,
    pub branch: Option<String>,
    pub work_dir: Option<String>,
    /// 턴 중이면 지금 하는 일.
    pub activity: Option<String>,
    #[ts(type = "number | null")]
    pub last_at: Option<u64>,
    #[ts(type = "number")]
    pub created_at: u64,
}

impl From<ThreadSummary> for ThreadInfo {
    fn from(thread: ThreadSummary) -> Self {
        Self {
            id: thread.session,
            title: thread.title,
            running: thread.running,
            resolved: thread.resolved,
            queued: thread.queued,
            branch: thread.branch,
            work_dir: thread.work_dir,
            activity: thread.activity,
            last_at: thread.last_at,
            created_at: thread.created_at,
        }
    }
}

/// 프로젝트 목록 한 줄: 프로젝트와 그 상태.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProjectSummary {
    pub project: Project,
    /// 진행 중인 스레드 수.
    pub running: u32,
    /// 대기열의 스레드 수.
    pub queued: u32,
    pub coordinator_running: bool,
    /// 진행 중인 스레드 하나가 지금 하는 일.
    pub activity: Option<String>,
    /// 사용자 답을 기다리는 질문.
    pub question: Option<String>,
    /// 사용자 답을 기다리는 대화 수(코디네이터와 해결하지 않은 스레드).
    pub waiting: u32,
    /// 마지막으로 끝난 일: 스레드면 제목, 코디네이터 턴이면 답의 첫 줄.
    pub last_title: Option<String>,
    #[ts(type = "number | null")]
    pub last_at: Option<u64>,
}

impl From<ProjectOverview> for ProjectSummary {
    fn from(item: ProjectOverview) -> Self {
        Self {
            project: item.project,
            running: u32::try_from(item.running).unwrap_or(u32::MAX),
            queued: u32::try_from(item.queued).unwrap_or(u32::MAX),
            coordinator_running: item.coordinator_running,
            activity: item.activity,
            question: item.question,
            waiting: u32::try_from(item.waiting).unwrap_or(u32::MAX),
            last_title: item.last_title,
            last_at: item.last_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProjectDetailInfo {
    pub project: Project,
    /// 코디네이터가 턴 중인지.
    pub coordinator_running: bool,
    pub threads: Vec<ThreadInfo>,
    pub artifacts: Vec<Artifact>,
}

#[derive(Debug, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateProjectRequest {
    pub name: String,
    #[serde(default)]
    #[ts(optional)]
    pub folders: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub instructions: Option<String>,
}

/// 준 것만 바꾼다. `folders`는 목록 전체를 바꾼다.
#[derive(Debug, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdateProjectRequest {
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub folders: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub instructions: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub memory: Option<String>,
    /// 아이콘 이름. 빈 문자열이면 지운다.
    #[serde(default)]
    #[ts(optional)]
    pub icon: Option<String>,
    /// `#rrggbb`. 빈 문자열이면 지운다.
    #[serde(default)]
    #[ts(optional)]
    pub color: Option<String>,
}

/// 메모리 항목 하나에 대한 동작: `pin` | `unpin` | `demote`(검색 기록으로 내리기) | `delete`.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MemoryActionRequest {
    pub action: String,
}

/// 컨텍스트 탭에서 검색 결과를 다음 새로 시작에서 빼거나 다시 넣는다.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExcludeRequest {
    pub id: String,
    pub excluded: bool,
}

/// 검색 결과를 메모리 항목으로 올린다.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PromoteRequest {
    pub text: String,
    #[serde(default)]
    #[ts(optional)]
    pub kind: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub key: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StartThreadRequest {
    #[serde(default)]
    #[ts(optional)]
    pub title: Option<String>,
    /// 첫 지시. 비우면 사용자가 직접 지시할 빈 스레드를 만든다.
    #[serde(default)]
    #[ts(optional)]
    pub brief: Option<String>,
    /// 스레드가 일할 폴더. 없으면 프로젝트의 첫 폴더.
    #[serde(default)]
    #[ts(optional)]
    pub folder: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ResolveRequest {
    pub resolved: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct ArtifactQuery {
    #[serde(default)]
    pub project: Option<String>,
}

fn detail_info(state: &AppState, detail: ProjectDetail) -> ProjectDetailInfo {
    let coordinator_running = detail
        .project
        .coordinator
        .as_ref()
        .is_some_and(|id| state.sessions.is_running(id));
    ProjectDetailInfo {
        project: detail.project,
        coordinator_running,
        threads: detail.threads.into_iter().map(ThreadInfo::from).collect(),
        artifacts: detail.artifacts,
    }
}

/// 모든 프로젝트와 한 줄 상태. 답을 기다리는 것, 진행 중인 것, 최근 것 순이다.
pub async fn list(State(state): State<AppState>) -> Response {
    if let Err(error) = state.projects.adopt_orphans() {
        tracing::error!(%error, "failed to move loose conversations into the default project");
    }
    match state.projects.overview() {
        Ok(list) => Json(
            list.into_iter()
                .map(ProjectSummary::from)
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => failed(&error),
    }
}

/// Peter 섹션의 총책임자 대화. 없으면 만든다.
pub async fn chief(State(state): State<AppState>) -> Response {
    let projects = state.projects.clone();
    match tokio::task::spawn_blocking(move || projects.chief_project()).await {
        Ok(Ok(project)) => Json(serde_json::json!({
            "project": project.id,
            "session": project.coordinator,
        }))
        .into_response(),
        Ok(Err(error)) => failed(&error),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

pub async fn create(
    State(state): State<AppState>,
    Json(request): Json<CreateProjectRequest>,
) -> Response {
    let input = NewProject {
        name: request.name,
        folders: request.folders.unwrap_or_default(),
        instructions: request.instructions.unwrap_or_default(),
    };
    let projects = state.projects.clone();
    let created = tokio::task::spawn_blocking(move || projects.create(input)).await;
    match created {
        Ok(Ok(project)) => (StatusCode::CREATED, Json(project)).into_response(),
        Ok(Err(error)) => failed(&error),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

pub async fn get(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.detail(&ProjectId::new(id)) {
        Ok(detail) => Json(detail_info(&state, detail)).into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<UpdateProjectRequest>,
) -> Response {
    let patch = ProjectPatch {
        name: request.name,
        folders: request.folders,
        instructions: request.instructions,
        memory: request.memory,
        icon: request.icon,
        color: request.color,
    };
    match state.projects.update(&ProjectId::new(id), patch) {
        Ok(project) => Json(project).into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.delete(&ProjectId::new(id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(&error),
    }
}

/// 코디네이터 대화를 비우고 새 코디네이터 세션으로 교체한다. 지침·메모리·스레드·아티팩트는 유지한다.
pub async fn clear_coordinator(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let projects = state.projects.clone();
    let cleared =
        tokio::task::spawn_blocking(move || projects.clear_coordinator(&ProjectId::new(id))).await;
    match cleared {
        Ok(Ok(project)) => Json(project).into_response(),
        Ok(Err(error)) => failed(&error),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

/// 사용자가 코디네이터를 거치지 않고 스레드를 직접 띄운다.
pub async fn start_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<StartThreadRequest>,
) -> Response {
    let projects = state.projects.clone();
    let started = tokio::task::spawn_blocking(move || {
        projects
            .start_thread(
                &ProjectId::new(id),
                request.title.as_deref().unwrap_or(""),
                request.brief.as_deref().unwrap_or(""),
                request.folder.as_deref(),
            )
            .map(|session| session.id().clone())
    })
    .await;
    match started {
        Ok(Ok(session)) => (
            StatusCode::CREATED,
            Json(serde_json::json!({ "id": session })),
        )
            .into_response(),
        Ok(Err(error)) => failed(&error),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

pub async fn resolve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ResolveRequest>,
) -> Response {
    match state
        .projects
        .store()
        .set_resolved(&SessionId::new(id), request.resolved)
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(&ProjectError::from(error)),
    }
}

pub async fn artifacts(
    State(state): State<AppState>,
    Query(query): Query<ArtifactQuery>,
) -> Response {
    let project = query.project.map(ProjectId::new);
    match state.projects.store().list_artifacts(project.as_ref()) {
        Ok(list) => Json(list).into_response(),
        Err(error) => failed(&ProjectError::from(error)),
    }
}

pub async fn artifact(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.store().get_artifact(&ArtifactId::new(id)) {
        Ok(Some(artifact)) => Json(artifact).into_response(),
        Ok(None) => failed(&ProjectError::NotFound),
        Err(error) => failed(&ProjectError::from(error)),
    }
}

/// 판 목록(내용 없이), 최근 판이 먼저.
pub async fn artifact_versions(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state
        .projects
        .store()
        .artifact_versions(&ArtifactId::new(id))
    {
        Ok(list) => Json(list).into_response(),
        Err(error) => failed(&ProjectError::from(error)),
    }
}

/// `version`은 숫자 또는 `latest`.
pub async fn artifact_version(
    State(state): State<AppState>,
    Path((id, version)): Path<(String, String)>,
) -> Response {
    let version = match version.as_str() {
        "latest" => None,
        number => match number.parse::<u32>() {
            Ok(number) => Some(number),
            Err(_) => return (StatusCode::BAD_REQUEST, "bad version").into_response(),
        },
    };
    match state
        .projects
        .store()
        .artifact_version(&ArtifactId::new(id), version)
    {
        Ok(Some(found)) => Json(found).into_response(),
        Ok(None) => failed(&ProjectError::NotFound),
        Err(error) => failed(&ProjectError::from(error)),
    }
}

pub async fn delete_artifact(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.delete_artifact(&ArtifactId::new(id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(&error),
    }
}

/// 검색·임베딩이 막을 수 있으므로 블로킹 스레드에서 돌린다.
async fn blocking<T: Serialize + Send + 'static>(
    job: impl FnOnce() -> Result<T, ProjectError> + Send + 'static,
) -> Response {
    match tokio::task::spawn_blocking(job).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => failed(&error),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

/// 컨텍스트 탭: 대화 하나의 맥락 구성.
pub async fn context(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let projects = state.projects.clone();
    blocking(move || projects.context(&SessionId::new(id))).await
}

/// 다음 입력에서 요약으로 새로 시작한다.
pub async fn request_fresh(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let projects = state.projects.clone();
    let id = SessionId::new(id);
    blocking(move || {
        projects.request_fresh(&id)?;
        projects.context(&id)
    })
    .await
}

pub async fn exclude(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ExcludeRequest>,
) -> Response {
    let projects = state.projects.clone();
    let id = SessionId::new(id);
    blocking(move || {
        projects.exclude(&id, &request.id, request.excluded)?;
        projects.context(&id)
    })
    .await
}

pub async fn promote(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<PromoteRequest>,
) -> Response {
    let projects = state.projects.clone();
    let id = SessionId::new(id);
    blocking(move || {
        projects.promote(
            &id,
            &request.text,
            request.kind.as_deref(),
            request.key.as_deref(),
        )?;
        projects.context(&id)
    })
    .await
}

/// 메모리 항목을 고정·풀기·내리기·삭제한다.
pub async fn memory_action(
    State(state): State<AppState>,
    Path((id, item)): Path<(String, String)>,
    Json(request): Json<MemoryActionRequest>,
) -> Response {
    let projects = state.projects.clone();
    blocking(move || projects.memory_action(&ProjectId::new(id), &item, &request.action)).await
}

#[derive(Deserialize)]
pub struct MemoryBudgetRequest {
    pub tokens: u64,
}

/// 프로젝트의 메모리 예산을 바꾼다.
pub async fn memory_budget(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<MemoryBudgetRequest>,
) -> Response {
    let projects = state.projects.clone();
    blocking(move || projects.set_memory_budget(&ProjectId::new(id), request.tokens)).await
}
