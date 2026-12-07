//! 프로젝트·아티팩트 REST API.

use agent::{NewProject, ProjectDetail, ProjectError, ProjectPatch, ThreadSummary};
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

use crate::AppState;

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
            created_at: thread.created_at,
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
    pub work_dir: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub instructions: Option<String>,
}

/// 준 것만 바꾼다. `work_dir`를 빈 글로 주면 없앤다.
#[derive(Debug, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UpdateProjectRequest {
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub work_dir: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub instructions: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub memory: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StartThreadRequest {
    #[serde(default)]
    #[ts(optional)]
    pub title: Option<String>,
    pub brief: String,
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

fn failed(error: ProjectError) -> Response {
    let status = match &error {
        ProjectError::NotFound => StatusCode::NOT_FOUND,
        ProjectError::Invalid(_) => StatusCode::BAD_REQUEST,
        ProjectError::Store(_) | ProjectError::NotReady => {
            tracing::error!(%error, "project request failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    (status, error.to_string()).into_response()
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

pub async fn list(State(state): State<AppState>) -> Response {
    match state.projects.list() {
        Ok(list) => Json(list).into_response(),
        Err(error) => failed(error),
    }
}

pub async fn create(
    State(state): State<AppState>,
    Json(request): Json<CreateProjectRequest>,
) -> Response {
    let input = NewProject {
        name: request.name,
        work_dir: request.work_dir,
        instructions: request.instructions.unwrap_or_default(),
    };
    let projects = state.projects.clone();
    let created = tokio::task::spawn_blocking(move || projects.create(input)).await;
    match created {
        Ok(Ok(project)) => (StatusCode::CREATED, Json(project)).into_response(),
        Ok(Err(error)) => failed(error),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

pub async fn get(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.detail(&ProjectId::new(id)) {
        Ok(detail) => Json(detail_info(&state, detail)).into_response(),
        Err(error) => failed(error),
    }
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<UpdateProjectRequest>,
) -> Response {
    let patch = ProjectPatch {
        name: request.name,
        work_dir: request.work_dir.map(Some),
        instructions: request.instructions,
        memory: request.memory,
    };
    match state.projects.update(&ProjectId::new(id), patch) {
        Ok(project) => Json(project).into_response(),
        Err(error) => failed(error),
    }
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.delete(&ProjectId::new(id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(error),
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
                &request.brief,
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
        Ok(Err(error)) => failed(error),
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
        Err(error) => failed(error.into()),
    }
}

pub async fn artifacts(
    State(state): State<AppState>,
    Query(query): Query<ArtifactQuery>,
) -> Response {
    let project = query.project.map(ProjectId::new);
    match state.projects.store().list_artifacts(project.as_ref()) {
        Ok(list) => Json(list).into_response(),
        Err(error) => failed(error.into()),
    }
}

pub async fn artifact(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.store().get_artifact(&ArtifactId::new(id)) {
        Ok(Some(artifact)) => Json(artifact).into_response(),
        Ok(None) => failed(ProjectError::NotFound),
        Err(error) => failed(error.into()),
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
        Ok(None) => failed(ProjectError::NotFound),
        Err(error) => failed(error.into()),
    }
}

pub async fn delete_artifact(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.projects.store().delete_artifact(&ArtifactId::new(id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(error.into()),
    }
}
