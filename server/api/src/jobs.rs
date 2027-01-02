//! 구직 REST API: 지원 기록, 사이트 동기화, 이력서 버전, 구직 대화와 모델 선택.

use agent::{RoleOption, RouterControl};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::ids::SessionId;
use jobs::{ApplicationChange, NewApplication, Site};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// 성공하면 JSON, 실패하면 사람이 읽을 글과 400.
fn reply<T: Serialize>(result: Result<T, String>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

fn done(result: Result<(), String>) -> Response {
    match result {
        Ok(()) => Json(()).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

/// 구직 화면 전체에 필요한 값.
pub async fn overview(State(state): State<AppState>) -> Response {
    reply(state.jobs.store().overview())
}

#[derive(Serialize)]
struct Item {
    #[serde(flatten)]
    application: jobs::Application,
    events: Vec<jobs::Event>,
}

/// 지원 한 건과 상태 변경 이력.
pub async fn item(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let store = state.jobs.store();
    reply(store.application(id).and_then(|application| {
        let events = store.events(id)?;
        Ok(Item { application, events })
    }))
}

#[derive(Deserialize)]
pub struct AddRequest {
    /// 공고 주소만 있으면 회사와 직무를 사이트에서 읽어 채운다.
    posting: Option<String>,
    new: Option<NewApplication>,
    /// 같은 회사가 있어도 더한다.
    #[serde(default)]
    force: bool,
}

/// 후보나 지원 기록을 더한다. 같은 회사가 이미 있으면 409.
pub async fn add(State(state): State<AppState>, Json(input): Json<AddRequest>) -> Response {
    let new = match (input.new, input.posting) {
        (Some(new), _) => new,
        (None, Some(posting)) => match state.jobs.from_posting(posting.trim()).await {
            Ok(new) => new,
            Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
        },
        (None, None) => return (StatusCode::BAD_REQUEST, "공고 주소나 회사 이름이 필요합니다").into_response(),
    };
    let store = state.jobs.store();
    if !input.force
        && let Ok(Some(found)) = store.duplicate(&new.company, new.site, new.external_id.as_deref())
    {
        return (StatusCode::CONFLICT, Json(found)).into_response();
    }
    reply(store.add(new, "user", input.force))
}

pub async fn change(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(change): Json<ApplicationChange>,
) -> Response {
    reply(state.jobs.store().change(id, change, "user"))
}

pub async fn remove(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    done(state.jobs.store().remove(id))
}

pub async fn undo(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    reply(state.jobs.store().undo(id))
}

/// 공고를 내장 브라우저에 연다.
pub async fn open(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let url = state
        .jobs
        .store()
        .application(id)
        .and_then(|item| item.url.ok_or_else(|| "공고 주소가 없습니다".to_owned()));
    match url {
        Ok(url) => done(state.jobs.open(&url).await),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

/// 열려 있는 지원 화면의 빈 입력란을 채운다. 동의 체크와 제출은 하지 않는다.
pub async fn fill(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    match state.jobs.store().application(id) {
        Ok(item) => reply(state.jobs.fill(&item).await),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

#[derive(Default, Deserialize)]
pub struct SyncRequest {
    site: Option<Site>,
}

/// 사이트의 지원 현황을 읽어 기록을 맞춘다. 모델을 쓰지 않는다.
pub async fn sync(State(state): State<AppState>, Json(input): Json<SyncRequest>) -> Response {
    // 브라우저가 화면을 옮겨 다니는 동안 연결이 끊겨도 끝까지 하고 원래 화면으로 돌아온다.
    let service = std::sync::Arc::clone(&state.jobs);
    match tokio::spawn(async move { service.sync(input.site).await }).await {
        Ok(result) => reply(result),
        Err(error) => {
            tracing::error!(%error, "job sync task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// 로그인이 필요한 사이트의 지원 현황 화면을 내장 브라우저에 연다. 로그인은 사람이 한다.
pub async fn login(State(state): State<AppState>, Path(site): Path<Site>) -> Response {
    match site.applied_url() {
        Some(url) => done(state.jobs.open(url).await),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
pub struct SiteResumeRequest {
    resume: i64,
}

/// 사이트에 올린 이력서 버전을 적는다.
pub async fn set_site_resume(
    State(state): State<AppState>,
    Path(site): Path<Site>,
    Json(input): Json<SiteResumeRequest>,
) -> Response {
    done(state.jobs.store().set_site_resume(site, Some(input.resume), None))
}

#[derive(Deserialize)]
pub struct ScanRequest {
    /// 주면 이력서 폴더를 이것으로 바꾸고 훑는다.
    folder: Option<String>,
}

pub async fn scan_resumes(
    State(state): State<AppState>,
    Json(input): Json<ScanRequest>,
) -> Response {
    if let Some(folder) = &input.folder
        && let Err(error) = state.jobs.set_resume_dir(folder)
    {
        return reply::<()>(Err(error));
    }
    reply(state.jobs.scan_resumes().await)
}

#[derive(Deserialize)]
pub struct ResumeRequest {
    #[serde(default)]
    current: bool,
    note: Option<String>,
}

pub async fn change_resume(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<ResumeRequest>,
) -> Response {
    done(state.jobs.store().change_resume(id, input.current, input.note))
}

#[derive(Deserialize)]
pub struct InsightRequest {
    state: String,
}

pub async fn change_insight(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<InsightRequest>,
) -> Response {
    done(state.jobs.store().set_insight(id, &input.state))
}

#[derive(Deserialize)]
pub struct UsageQuery {
    days: Option<i64>,
}

/// 사이트 도구별 호출 수와 토큰.
pub async fn usage(State(state): State<AppState>, Query(query): Query<UsageQuery>) -> Response {
    reply(state.jobs.store().site_use(query.days.unwrap_or(7).clamp(1, 90)))
}

#[derive(Serialize)]
struct Talk {
    session_id: SessionId,
}

/// 구직 대화를 새로 연다.
pub async fn talk(State(state): State<AppState>) -> Response {
    if state.jobs_model.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match state.sessions.create_jobs() {
        Ok(session) => {
            session.set_title("구직 대화");
            Json(Talk { session_id: session.id().clone() }).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "failed to start the job talk");
            (StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response()
        }
    }
}

/// 기본 조합: 고치기는 Hydrogen, 상담은 Neon.
const AUTO: &str = "auto";
const AUTO_THINK: &str = "gemini:gemini-4-neon-medium";
const AUTO_CODE: &str = "gemini:gemini-4-hydrogen-medium";

#[derive(Serialize)]
struct Models {
    /// `auto` 또는 고른 모델의 id.
    choice: String,
    options: Vec<RoleOption>,
}

fn models(control: &dyn RouterControl) -> Models {
    let roles = control.roles();
    Models {
        choice: if roles.think == AUTO_THINK && roles.code == AUTO_CODE { AUTO.into() } else { roles.think },
        options: roles.options,
    }
}

pub async fn model(State(state): State<AppState>) -> Response {
    match &state.jobs_model {
        Some(control) => Json(models(control.as_ref())).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
pub struct ModelChoice {
    choice: String,
}

/// 대화에 쓸 모델을 고른다. 다음 메시지부터 적용된다.
pub async fn set_model(State(state): State<AppState>, Json(input): Json<ModelChoice>) -> Response {
    let Some(control) = &state.jobs_model else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (think, code) = if input.choice == AUTO {
        (AUTO_THINK, AUTO_CODE)
    } else {
        (input.choice.as_str(), input.choice.as_str())
    };
    match control.select("think", think).and_then(|_| control.select("code", code)) {
        Ok(_) => Json(models(control.as_ref())).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

#[derive(Deserialize)]
pub struct AnswerRequest {
    choice: String,
    /// 고쳐 쓴 바뀐 점처럼 함께 보내는 글.
    text: Option<String>,
}

/// Peter가 물은 것에 답한다. 화면에 띄울 한 줄을 돌려준다.
pub async fn answer(State(state): State<AppState>, Path(key): Path<String>, Json(input): Json<AnswerRequest>) -> Response {
    reply(state.jobs.store().answer(&key, &input.choice, input.text.as_deref()))
}
