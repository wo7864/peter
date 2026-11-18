//! 제공자 어댑터가 함께 쓰는 HTTP 재시도 규칙.

use std::time::Duration;

use reqwest::{Response, StatusCode, header::HeaderMap};

pub const MAX_ATTEMPTS: u32 = 5;
const MAX_BACKOFF: Duration = Duration::from_secs(30);

pub fn is_retryable(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 409 | 429) || status.is_server_error()
}

pub fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds: f64 = headers.get("retry-after")?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs_f64(
        seconds.clamp(0.0, MAX_BACKOFF.as_secs_f64()),
    ))
}

pub fn backoff(attempt: u32) -> Duration {
    let millis = 500u64.saturating_mul(1 << attempt.min(6));
    Duration::from_millis(millis).min(MAX_BACKOFF)
}

/// API 오류 본문 `{"error": {"message": ...}}`에서 메시지를 꺼낸다.
pub async fn error_message(response: Response) -> String {
    let text = response.text().await.unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|json| json["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or(text)
}
