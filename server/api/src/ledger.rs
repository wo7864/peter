//! 가계부 REST API: 월별 내역, 내역 수정·삭제, 지금 읽기, 읽기 상태, 달 요약, 변경 묶음과 되돌리기, 대화와 모델 선택.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use ::ledger::Update;
use agent::{RoleOption, RouterControl};
use chrono::Local;
use domain::ids::SessionId;
use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Debug, Deserialize)]
pub struct MonthQuery {
    /// `YYYY-MM`. 없으면 이번 달.
    month: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScanQuery {
    /// 위로 스크롤하며 읽을 쪽 수(기본 1).
    pages: Option<u32>,
}

fn bad(message: String) -> Response {
    (StatusCode::BAD_REQUEST, message).into_response()
}

pub async fn month(State(state): State<AppState>, Query(query): Query<MonthQuery>) -> Response {
    let month = query.month.unwrap_or_else(|| Local::now().format("%Y-%m").to_string());
    match state.ledger.month(&month) {
        Ok(view) => Json(view).into_response(),
        Err(message) => bad(message),
    }
}

pub async fn status(State(state): State<AppState>) -> Response {
    Json(state.ledger.status()).into_response()
}

/// 채팅방을 지금 읽는다(수십 초 걸릴 수 있다).
pub async fn scan(State(state): State<AppState>, Query(query): Query<ScanQuery>) -> Response {
    Json(state.ledger.scan(query.pages.unwrap_or(1).clamp(1, ledger::BACKFILL_PAGES)).await).into_response()
}

/// 삼성카드 방을 연다. 가계부 화면의 "열기" 버튼에서만 부른다(포커스가 카카오톡으로 넘어간다).
pub async fn open_chat(State(state): State<AppState>) -> Response {
    match state.ledger.open_chat().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(message) => bad(message),
    }
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<Update>,
) -> Response {
    match state.ledger.update(&id, update) {
        Ok(item) => Json(item).into_response(),
        Err(message) => bad(message),
    }
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.ledger.delete(&id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(message) => bad(message),
    }
}

pub async fn summary(State(state): State<AppState>, Query(query): Query<MonthQuery>) -> Response {
    let month = query.month.unwrap_or_else(|| Local::now().format("%Y-%m").to_string());
    match state.ledger.summary(&month) {
        Ok(summary) => Json(summary).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Debug, Deserialize)]
pub struct IdsQuery {
    /// 쉼표로 이은 내역 id(줄여 써도 된다).
    ids: String,
}

pub async fn transactions(State(state): State<AppState>, Query(query): Query<IdsQuery>) -> Response {
    let ids: Vec<&str> = query.ids.split(',').collect();
    match state.ledger.by_ids(&ids) {
        Ok(items) => Json(items).into_response(),
        Err(message) => bad(message),
    }
}

/// 한 번에 저장한 변경 묶음(고치기 전후).
pub async fn batch(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.ledger.batch(&id) {
        Ok(batch) => Json(batch).into_response(),
        Err(message) => (StatusCode::NOT_FOUND, message).into_response(),
    }
}

pub async fn undo(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.ledger.undo(&id) {
        Ok(undone) => Json(undone).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Serialize)]
struct Talk {
    session_id: SessionId,
}

/// 가계부 대화를 새로 연다.
pub async fn talk(State(state): State<AppState>) -> Response {
    match state.sessions.create_ledger() {
        Ok(session) => {
            session.set_title("가계부 대화");
            Json(Talk { session_id: session.id().clone() }).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "failed to start the ledger talk");
            (StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response()
        }
    }
}

/// 고치기는 Hydrogen, 상담은 Neon이 맡는 기본 조합.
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
        choice: if roles.think == AUTO_THINK && roles.code == AUTO_CODE {
            AUTO.into()
        } else {
            roles.think
        },
        options: roles.options,
    }
}

pub async fn model(State(state): State<AppState>) -> Response {
    match &state.ledger_model {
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
    let Some(control) = &state.ledger_model else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (think, code) = if input.choice == AUTO {
        (AUTO_THINK, AUTO_CODE)
    } else {
        (input.choice.as_str(), input.choice.as_str())
    };
    match control.select("think", think).and_then(|_| control.select("code", code)) {
        Ok(_) => Json(models(control.as_ref())).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Debug, Deserialize)]
pub struct ReportsQuery {
    /// 가져올 보고서 수(기본 30, 최대 120).
    limit: Option<usize>,
}

/// 하루 정산 보고서(최근 날짜부터).
pub async fn reports(State(state): State<AppState>, Query(query): Query<ReportsQuery>) -> Response {
    match state.ledger.reports(query.limit.unwrap_or(30).clamp(1, 120)) {
        Ok(list) => Json(list).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Debug, Deserialize)]
pub struct GenerateQuery {
    /// `YYYY-MM-DD`. 없으면 어제. 끝난 날만 정산한다.
    date: Option<String>,
}

/// 하루 정산을 지금 다시 만들고 푸시로 알린다(시험용). 모델이 쓰는 동안 응답이 늦을 수 있다.
pub async fn generate_report(State(state): State<AppState>, Query(query): Query<GenerateQuery>) -> Response {
    let today = ::ledger::seoul_today();
    let date = match query.date.as_deref() {
        None => today.pred_opt().unwrap_or(today),
        Some(text) => match chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d") {
            Ok(date) => date,
            Err(_) => return bad(format!("날짜 형식이 잘못됐습니다: {text}")),
        },
    };
    if date >= today {
        return bad("끝난 날만 정산할 수 있습니다".to_owned());
    }
    match crate::ledger_settle::generate(&state.ledger, &state.sessions, state.push.as_ref(), date, true, true).await {
        Ok(report) => Json(report).into_response(),
        Err(message) => bad(message),
    }
}
