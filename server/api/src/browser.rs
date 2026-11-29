//! 내장 브라우저 REST API. 화면 패널의 실행 버튼과 주소 입력란·이동 버튼이 쓴다.

use std::sync::Arc;

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::device::{BrowserControl, BrowserNavigation, DeviceError};
use serde::Deserialize;

use crate::{AppState, devices::error_response};

fn browser(state: &AppState) -> Result<&Arc<dyn BrowserControl>, Box<Response>> {
    state.browser.as_ref().ok_or_else(|| {
        Box::new(error_response(&DeviceError::NotFound(
            "the browser toolset is not enabled (AGENT_TOOLSETS)".into(),
        )))
    })
}

pub async fn status(State(state): State<AppState>) -> Response {
    match browser(&state) {
        Ok(browser) => Json(browser.status().await).into_response(),
        Err(response) => *response,
    }
}

pub async fn start(State(state): State<AppState>) -> Response {
    let browser = match browser(&state) {
        Ok(browser) => browser,
        Err(response) => return *response,
    };
    match browser.start().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(&error),
    }
}

pub async fn navigate(
    State(state): State<AppState>,
    Json(navigation): Json<BrowserNavigation>,
) -> Response {
    let browser = match browser(&state) {
        Ok(browser) => browser,
        Err(response) => return *response,
    };
    match browser.navigate(navigation).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(&error),
    }
}

#[derive(Deserialize)]
pub struct ResizeRequest {
    pub width: u32,
    pub height: u32,
}

pub async fn focus(State(state): State<AppState>) -> Response {
    let browser = match browser(&state) {
        Ok(browser) => browser,
        Err(response) => return *response,
    };
    match browser.focus().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(&error),
    }
}

pub async fn resize(
    State(state): State<AppState>,
    Json(size): Json<ResizeRequest>,
) -> Response {
    let browser = match browser(&state) {
        Ok(browser) => browser,
        Err(response) => return *response,
    };
    match browser.resize(size.width, size.height).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(&error),
    }
}
