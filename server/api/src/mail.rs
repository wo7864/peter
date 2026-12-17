//! Gmail 연동 REST API: 연결, 설정, 제안 처리. 메일 본문은 어디에도 내려 주지 않는다.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use mail::{ApplyRequest, MailService, Settings};
use serde::{Deserialize, Serialize};

use crate::{AppState, GuardConfig, guard};

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/mail/status", get(status))
        .route("/api/mail/settings", axum::routing::put(settings))
        .route("/api/mail/connect", post(connect))
        .route("/api/mail/disconnect", post(disconnect))
        .route("/api/mail/sync", post(sync))
        .route("/api/mail/rules", get(rules))
        .route("/api/mail/rules/{id}", delete(remove_rule))
        .route("/api/mail/suggestions", get(suggestions))
        .route("/api/mail/suggestions/{id}/apply", post(apply))
        .route("/api/mail/suggestions/{id}/link", post(link))
        .route("/api/mail/suggestions/{id}/dismiss", post(dismiss))
        .route("/api/mail/suggestions/{id}/briefed", post(briefed))
}

fn service(state: &AppState) -> Result<&Arc<MailService>, Response> {
    state.mail.as_ref().ok_or_else(|| StatusCode::NOT_FOUND.into_response())
}

fn reply<T: Serialize>(result: Result<T, String>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

/// 서비스가 있으면 일을 하고 결과를 돌려준다.
fn with<T: Serialize>(state: &AppState, job: impl FnOnce(&MailService) -> Result<T, String>) -> Response {
    match service(state) {
        Ok(mail) => reply(job(mail)),
        Err(response) => response,
    }
}

async fn status(State(state): State<AppState>) -> Response {
    with(&state, MailService::status)
}

async fn settings(State(state): State<AppState>, Json(input): Json<Settings>) -> Response {
    with(&state, |mail| mail.set_settings(input))
}

#[derive(Serialize)]
struct Consent {
    url: String,
    /// 서버 PC의 기본 브라우저를 열었는지.
    opened: bool,
}

/// 동의 화면 주소를 만들고 서버 PC의 기본 브라우저로 연다(돌아오는 주소가 그 PC의 루프백이다).
async fn connect(State(state): State<AppState>) -> Response {
    with(&state, |mail| {
        let url = mail.connect_url()?;
        let opened = open_in_browser(&url);
        Ok(Consent { url, opened })
    })
}

fn open_in_browser(url: &str) -> bool {
    if !cfg!(windows) || cfg!(test) {
        return false;
    }
    let mut command = std::process::Command::new("rundll32");
    command.args(["url.dll,FileProtocolHandler", url]);
    domain::sys::hide_window(&mut command);
    command.spawn().is_ok()
}

async fn disconnect(State(state): State<AppState>) -> Response {
    match service(&state) {
        Ok(mail) => reply(mail.disconnect().await),
        Err(response) => response,
    }
}

async fn sync(State(state): State<AppState>) -> Response {
    let mail = match service(&state) {
        Ok(mail) => Arc::clone(mail),
        Err(response) => return response,
    };
    // 화면이 닫혀도 끝까지 읽는다.
    match tokio::spawn(async move { mail.sync().await }).await {
        Ok(result) => reply(result),
        Err(error) => {
            tracing::error!(%error, "mail sync task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn rules(State(state): State<AppState>) -> Response {
    with(&state, MailService::rules)
}

async fn remove_rule(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    with(&state, |mail| mail.remove_rule(id))
}

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    state: Option<String>,
    /// `peter`면 보고 탭용(설정에서 끄면 비어 있다).
    #[serde(rename = "for")]
    reader: Option<String>,
}

async fn suggestions(State(state): State<AppState>, Query(query): Query<ListQuery>) -> Response {
    with(&state, |mail| {
        if query.reader.as_deref() == Some("peter") {
            mail.for_brief()
        } else {
            mail.suggestions(query.state.as_deref().unwrap_or("suggested"))
        }
    })
}

async fn apply(State(state): State<AppState>, Path(id): Path<i64>, Json(input): Json<ApplyRequest>) -> Response {
    with(&state, |mail| mail.apply(id, input))
}

#[derive(Deserialize)]
struct LinkRequest {
    application_id: i64,
}

async fn link(State(state): State<AppState>, Path(id): Path<i64>, Json(input): Json<LinkRequest>) -> Response {
    with(&state, |mail| mail.link(id, input.application_id))
}

#[derive(Deserialize)]
struct DismissRequest {
    /// 같은 메일은 다시 묻지 않는다("아니에요").
    #[serde(default)]
    rule: bool,
}

async fn dismiss(State(state): State<AppState>, Path(id): Path<i64>, Json(input): Json<DismissRequest>) -> Response {
    with(&state, |mail| mail.dismiss(id, input.rule))
}

async fn briefed(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    with(&state, |mail| mail.briefed(id))
}

#[derive(Deserialize)]
struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

/// Google 동의 화면이 돌아오는 곳. 브라우저 이동이라 토큰 헤더가 없어서 Host와 한 번 쓰는 `state`로 지킨다.
pub(crate) fn callback_routes(guard: Arc<GuardConfig>, mail: Option<Arc<MailService>>) -> Router {
    Router::new()
        .route("/api/mail/oauth/callback", get(callback))
        .with_state((guard, mail))
}

type CallbackState = (Arc<GuardConfig>, Option<Arc<MailService>>);

async fn callback(
    State((guard, mail)): State<CallbackState>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Response {
    if !guard::host_allowed(&guard, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(mail) = mail else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let result = match (query.error, query.state, query.code) {
        (None, Some(state), Some(code)) => mail.connected(&state, &code).await,
        (Some(_), _, _) => Err("동의를 취소했어요".to_owned()),
        _ => Err("필요한 값이 없어요".to_owned()),
    };
    let text = match result {
        Ok(email) => format!("{email} Gmail을 읽기 전용으로 연결했어요. 이 창은 닫아도 됩니다."),
        Err(message) => format!("연결하지 못했어요. {message}"),
    };
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Html(format!(
        "<!doctype html><meta charset=utf-8><title>Peter Gmail 연결</title><body style='font-family:sans-serif;background:#121316;color:#e6e6e6;padding:40px'><p>{escaped}</p>"
    ))
    .into_response()
}
