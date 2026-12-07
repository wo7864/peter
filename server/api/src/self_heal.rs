//! 셀프힐링 상태 조회·수동 트리거·서킷브레이커 해제·드레인 안전 재시작 REST API.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use self_heal::{
    TriggerRequest,
    state::{EXIT_ROLLBACK_RESTART, EXIT_SIMPLE_RESTART, EXIT_UPGRADE_RESTART},
};
use serde::{Deserialize, Serialize};

use crate::AppState;

pub async fn status(State(state): State<AppState>) -> Response {
    let Some(service) = &state.self_heal else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "self-heal service is not configured",
        )
            .into_response();
    };
    Json(service.status()).into_response()
}

#[derive(Debug, Serialize)]
struct ReportResponse {
    incident_id: String,
    markdown: String,
}

pub async fn report(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(service) = &state.self_heal else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "self-heal service is not configured",
        )
            .into_response();
    };
    match service.read_report(&id) {
        Ok(markdown) => Json(ReportResponse {
            incident_id: id,
            markdown,
        })
        .into_response(),
        Err(error) => (StatusCode::NOT_FOUND, error).into_response(),
    }
}

pub async fn trigger(State(state): State<AppState>, Json(req): Json<TriggerRequest>) -> Response {
    let Some(service) = &state.self_heal else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "self-heal service is not configured",
        )
            .into_response();
    };
    match service.trigger_manual(req).await {
        Ok(res) => Json(res).into_response(),
        Err(error) => (StatusCode::CONFLICT, error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct ResetRequest {
    pub incident_key: Option<String>,
}

#[derive(Debug, Serialize)]
struct OkResponse {
    ok: bool,
    message: String,
}

pub async fn reset(State(state): State<AppState>, Json(req): Json<ResetRequest>) -> Response {
    let Some(service) = &state.self_heal else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "self-heal service is not configured",
        )
            .into_response();
    };
    match service.reset_circuit(req.incident_key.as_deref()) {
        Ok(()) => Json(OkResponse {
            ok: true,
            message: match req.incident_key {
                Some(key) => format!("서킷브레이커 `{key}`를 해제했습니다."),
                None => "모든 서킷브레이커를 해제했습니다.".into(),
            },
        })
        .into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct DrainRestartRequest {
    /// `upgrade`(42) | `rollback`(43) | `restart`(44). 기본 `upgrade`.
    #[serde(default = "default_mode")]
    pub mode: String,
    pub reason: Option<String>,
}

fn default_mode() -> String {
    "upgrade".into()
}

pub async fn drain_restart(
    State(state): State<AppState>,
    Json(req): Json<DrainRestartRequest>,
) -> Response {
    let Some(service) = &state.self_heal else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "self-heal service is not configured",
        )
            .into_response();
    };
    let exit_code = match req.mode.as_str() {
        "upgrade" => EXIT_UPGRADE_RESTART,
        "rollback" => EXIT_ROLLBACK_RESTART,
        "restart" => EXIT_SIMPLE_RESTART,
        other => {
            return (
                StatusCode::BAD_REQUEST,
                format!("mode는 upgrade, rollback, restart 중 하나여야 합니다(받은 값: {other})."),
            )
                .into_response();
        }
    };
    let reason = req
        .reason
        .unwrap_or_else(|| format!("API drain-restart ({})", req.mode));
    state.schedules.set_draining(true);
    let accepted = service.drain().request_restart(exit_code, reason.clone());
    if !accepted {
        return (
            StatusCode::CONFLICT,
            "이미 안전 종료(드레인)가 진행 중입니다.",
        )
            .into_response();
    }
    tracing::info!(exit_code, reason, "accepted drain-restart request");
    (
        StatusCode::ACCEPTED,
        Json(OkResponse {
            ok: true,
            message: format!(
                "드레인 모드로 전환했습니다(exit_code={exit_code}). 진행 중인 턴과 기기 잠금이 끝나면 종료합니다."
            ),
        }),
    )
        .into_response()
}
