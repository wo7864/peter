//! 가계부 REST API: 월별 내역, 내역 수정·삭제, 지금 읽기, 읽기 상태.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::Local;
use ::ledger::Update;
use serde::Deserialize;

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
