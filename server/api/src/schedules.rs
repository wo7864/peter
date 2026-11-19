//! 예약 실행 REST API.

use agent::{ScheduleError, ScheduleStatus};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    ids::ScheduleId,
    schedule::{Schedule, ScheduleDraft, ScheduleUpdate},
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::AppState;

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScheduleInfo {
    #[serde(flatten)]
    pub schedule: Schedule,
    /// 마지막 실행 세션이 아직 진행 중인지.
    pub running: bool,
}

impl From<ScheduleStatus> for ScheduleInfo {
    fn from(status: ScheduleStatus) -> Self {
        Self {
            schedule: status.schedule,
            running: status.running,
        }
    }
}

pub async fn list(State(state): State<AppState>) -> Response {
    match state.schedules.list() {
        Ok(list) => {
            Json(list.into_iter().map(ScheduleInfo::from).collect::<Vec<_>>()).into_response()
        }
        Err(error) => failed(&error),
    }
}

pub async fn create(State(state): State<AppState>, Json(draft): Json<ScheduleDraft>) -> Response {
    match state.schedules.create(draft) {
        Ok(status) => (StatusCode::CREATED, Json(ScheduleInfo::from(status))).into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<ScheduleUpdate>,
) -> Response {
    match state.schedules.update(&ScheduleId::new(id), update) {
        Ok(status) => Json(ScheduleInfo::from(status)).into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.schedules.delete(&ScheduleId::new(id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.schedules.run_now(&ScheduleId::new(id)) {
        Ok(status) => Json(ScheduleInfo::from(status)).into_response(),
        Err(error) => failed(&error),
    }
}

fn failed(error: &ScheduleError) -> Response {
    let status = match error {
        ScheduleError::Store(_) => {
            tracing::error!(%error, "schedule store failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
        ScheduleError::NotFound => StatusCode::NOT_FOUND,
        ScheduleError::Invalid(_) => StatusCode::BAD_REQUEST,
        ScheduleError::Busy => StatusCode::CONFLICT,
    };
    (status, error.to_string()).into_response()
}
