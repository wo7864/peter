//! Web Push 구독 REST API. 아이폰 PWA 등이 구독을 등록하면 비서 알림을 OS 알림으로 받는다.

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::push::{PushMessage, PushSubscription};
use serde::Deserialize;

use crate::AppState;

/// 브라우저 `PushSubscription.toJSON()` 형식에 기기 이름을 더한 것.
#[derive(Debug, Deserialize)]
pub struct SubscribeRequest {
    pub endpoint: String,
    pub keys: SubscriptionKeys,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Deserialize)]
pub struct SubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, Deserialize)]
pub struct EndpointRequest {
    #[serde(default)]
    pub endpoint: Option<String>,
}

fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "web push is not available").into_response()
}

pub async fn key(State(state): State<AppState>) -> Response {
    match state.push.as_deref() {
        Some(push) => Json(serde_json::json!({ "key": push.public_key() })).into_response(),
        None => unavailable(),
    }
}

pub async fn subscribe(
    State(state): State<AppState>,
    Json(request): Json<SubscribeRequest>,
) -> Response {
    let Some(push) = state.push.as_deref() else {
        return unavailable();
    };
    if !request.endpoint.starts_with("https://") {
        return (StatusCode::BAD_REQUEST, "endpoint must be https").into_response();
    }
    let subscription = PushSubscription {
        endpoint: request.endpoint,
        p256dh: request.keys.p256dh,
        auth: request.keys.auth,
        label: request.label.chars().take(80).collect(),
        created_at: now_millis(),
    };
    match push.subscribe(&subscription) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    Json(request): Json<EndpointRequest>,
) -> Response {
    let Some(push) = state.push.as_deref() else {
        return unavailable();
    };
    let Some(endpoint) = request.endpoint else {
        return (StatusCode::BAD_REQUEST, "endpoint is required").into_response();
    };
    match push.unsubscribe(&endpoint) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

/// 테스트 알림. `endpoint`가 있으면 그 기기에만 보낸다. 받은 기기 수를 돌려준다.
pub async fn test(State(state): State<AppState>, Json(request): Json<EndpointRequest>) -> Response {
    let Some(push) = state.push.as_deref() else {
        return unavailable();
    };
    let message = PushMessage {
        title: "Peter 테스트 알림".to_owned(),
        body: "아이폰 알림이 잘 동작합니다. 누르면 캘린더가 열립니다.".to_owned(),
        tag: format!("test-{}", now_millis()),
        url: "/#calendar".to_owned(),
    };
    let sent = push.notify(&message, request.endpoint.as_deref()).await;
    Json(serde_json::json!({ "sent": sent })).into_response()
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
