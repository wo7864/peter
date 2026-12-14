//! 토큰 대시보드 REST API: 기간별 집계, 상담 대화와 모델 선택.

use agent::{RoleOption, RouterControl};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::ids::SessionId;
use langfuse::service::Range;
use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Debug, Deserialize)]
pub struct SummaryQuery {
    /// `today`, `7d`, `30d`(기본 7d).
    range: Option<String>,
    /// 켜면 간직한 집계를 쓰지 않고 Langfuse에서 다시 받는다.
    refresh: Option<bool>,
}

/// 기간별 토큰 집계. 키와 기록 본문은 내보내지 않는다.
pub async fn summary(State(state): State<AppState>, Query(query): Query<SummaryQuery>) -> Response {
    let Some(stats) = &state.tokens else {
        return (StatusCode::NOT_FOUND, "Langfuse 키(LANGFUSE_PUBLIC_KEY·LANGFUSE_SECRET_KEY)가 없어 토큰 집계를 쓸 수 없습니다").into_response();
    };
    let range = match query.range.as_deref() {
        None => Range::Week,
        Some(text) => match Range::parse(text) {
            Some(range) => range,
            None => return (StatusCode::BAD_REQUEST, format!("없는 range입니다: {text}")).into_response(),
        },
    };
    match stats.summary(range, query.refresh.unwrap_or(false)).await {
        Ok(report) => Json(report).into_response(),
        Err(message) => {
            tracing::warn!(%message, "token summary failed");
            (StatusCode::BAD_GATEWAY, message).into_response()
        }
    }
}

#[derive(Serialize)]
struct Talk {
    session_id: SessionId,
}

/// 토큰 상담을 새로 연다.
pub async fn talk(State(state): State<AppState>) -> Response {
    if state.tokens_model.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match state.sessions.create_tokens() {
        Ok(session) => {
            session.set_title("토큰 상담");
            Json(Talk { session_id: session.id().clone() }).into_response()
        }
        Err(error) => {
            tracing::error!(%error, "failed to start the token talk");
            (StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response()
        }
    }
}

/// 기본은 Gemini Neon 하나로 생각·가벼운 질문을 모두 맡는다.
const AUTO: &str = "auto";
const AUTO_MODEL: &str = "gemini:gemini-4-neon-medium";

#[derive(Serialize)]
struct Models {
    /// `auto` 또는 고른 모델의 id.
    choice: String,
    options: Vec<RoleOption>,
}

fn models(control: &dyn RouterControl) -> Models {
    let roles = control.roles();
    Models {
        choice: if roles.think == AUTO_MODEL && roles.code == AUTO_MODEL { AUTO.into() } else { roles.think },
        options: roles.options,
    }
}

pub async fn model(State(state): State<AppState>) -> Response {
    match &state.tokens_model {
        Some(control) => Json(models(control.as_ref())).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
pub struct ModelChoice {
    choice: String,
}

/// 상담에 쓸 모델을 고른다. 다음 메시지부터 적용된다.
pub async fn set_model(State(state): State<AppState>, Json(input): Json<ModelChoice>) -> Response {
    let Some(control) = &state.tokens_model else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let id = if input.choice == AUTO { AUTO_MODEL } else { input.choice.as_str() };
    match control.select("think", id).and_then(|_| control.select("code", id)) {
        Ok(_) => Json(models(control.as_ref())).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}
