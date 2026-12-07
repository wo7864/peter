//! 서비스 오류를 HTTP 응답으로 바꾸는 규칙. 엔드포인트마다 따로 매핑하지 않고 여기서 한 번만 정한다.

use agent::{ProjectError, ScheduleError, calendar::CalendarError};
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{device::DeviceError, session::StoreError};

/// HTTP 상태를 정할 수 있는 오류.
pub trait HttpError: std::fmt::Display {
    fn status(&self) -> StatusCode;

    /// 서버 쪽 잘못(5xx)이면 남겨 둘 로그 문구.
    fn log_context(&self) -> Option<&'static str> {
        None
    }
}

/// 오류를 `status + 메시지` 응답으로 만든다. 서버 오류는 로그도 남긴다.
pub fn failed(error: &impl HttpError) -> Response {
    if let Some(context) = error.log_context() {
        tracing::error!(%error, "{context}");
    }
    (error.status(), error.to_string()).into_response()
}

impl HttpError for CalendarError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
        }
    }

    fn log_context(&self) -> Option<&'static str> {
        matches!(self, Self::Store(_)).then_some("calendar store failed")
    }
}

impl HttpError for ScheduleError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Busy => StatusCode::CONFLICT,
        }
    }

    fn log_context(&self) -> Option<&'static str> {
        matches!(self, Self::Store(_)).then_some("schedule store failed")
    }
}

impl HttpError for ProjectError {
    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Store(_) | Self::NotReady => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn log_context(&self) -> Option<&'static str> {
        matches!(self, Self::Store(_) | Self::NotReady).then_some("project request failed")
    }
}

impl HttpError for DeviceError {
    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::InvalidInput(_) => StatusCode::BAD_REQUEST,
            Self::Failed(_) => StatusCode::BAD_GATEWAY,
            Self::Unsupported(_) => StatusCode::NOT_IMPLEMENTED,
        }
    }
}

impl HttpError for StoreError {
    fn status(&self) -> StatusCode {
        StatusCode::INTERNAL_SERVER_ERROR
    }

    fn log_context(&self) -> Option<&'static str> {
        Some("session store failed")
    }
}
