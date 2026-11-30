//! 디바이스 REST API. 사람이 화면 패널에서 하는 조작과 에뮬레이터 실행을 다룬다.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    device::{DeviceError, DeviceInfo, Point},
    ids::DeviceId,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::AppState;

const DEFAULT_SWIPE_MS: u32 = 300;

/// 화면 패널에서 보내는 조작. 좌표는 디바이스 픽셀이다.
#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum DeviceInput {
    Tap {
        at: Point,
    },
    Swipe {
        from: Point,
        to: Point,
        #[ts(optional)]
        duration_ms: Option<u32>,
    },
    Key {
        key: String,
    },
    Text {
        text: String,
    },
    Scroll {
        at: Point,
        dx: i32,
        dy: i32,
    },
}

pub async fn list(State(state): State<AppState>) -> Response {
    match state.devices.devices().await {
        Ok(devices) => {
            let infos: Vec<DeviceInfo> = devices.iter().map(|device| device.info()).collect();
            Json(infos).into_response()
        }
        Err(error) => error_response(&error),
    }
}

pub async fn input(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<DeviceInput>,
) -> Response {
    let device = match state.devices.device(&DeviceId::new(id)).await {
        Ok(device) => device,
        Err(error) => return error_response(&error),
    };
    let result = match input {
        DeviceInput::Tap { at } => device.tap(at).await,
        DeviceInput::Swipe {
            from,
            to,
            duration_ms,
        } => {
            device
                .swipe(from, to, duration_ms.unwrap_or(DEFAULT_SWIPE_MS))
                .await
        }
        DeviceInput::Key { key } => device.press_key(&key).await,
        DeviceInput::Text { text } => device.type_text(&text).await,
        DeviceInput::Scroll { at, dx, dy } => device.scroll(at, dx, dy).await,
    };
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(&error),
    }
}

pub async fn emulators(State(state): State<AppState>) -> Response {
    match state.emulators.emulators().await {
        Ok(names) => Json(names).into_response(),
        Err(error) => error_response(&error),
    }
}

pub async fn start_emulator(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    match state.emulators.start_emulator(&name).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(error) => error_response(&error),
    }
}

pub fn error_response(error: &DeviceError) -> Response {
    let status = match error {
        DeviceError::NotFound(_) => StatusCode::NOT_FOUND,
        DeviceError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        DeviceError::Failed(_) => StatusCode::BAD_GATEWAY,
        DeviceError::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
    };
    (status, error.to_string()).into_response()
}
