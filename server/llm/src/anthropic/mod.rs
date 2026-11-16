//! Anthropic Messages API 어댑터. 공식 Rust SDK가 없어 HTTP와 SSE로 직접 호출한다.

mod assemble;
mod wire;

use std::time::Duration;

use domain::provider::{ChatRequest, Provider, ProviderError, ProviderStream};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::{Response, StatusCode, header::HeaderMap};

use self::assemble::Assembler;

const API_VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
const MAX_ATTEMPTS: u32 = 5;
const MAX_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct AnthropicConfig {
    pub api_key: Option<String>,
    pub base_url: String,
    pub model: String,
    /// `low` | `medium` | `high` | `xhigh` | `max`
    pub effort: String,
    pub max_tokens: u32,
}

impl AnthropicConfig {
    pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
    pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
}

pub struct AnthropicProvider {
    client: reqwest::Client,
    config: AnthropicConfig,
}

impl AnthropicProvider {
    pub fn new(config: AnthropicConfig) -> Self {
        Self {
            client: reqwest::Client::new(),
            config,
        }
    }
}

impl Provider for AnthropicProvider {
    fn stream(&self, request: ChatRequest) -> ProviderStream {
        let client = self.client.clone();
        let config = self.config.clone();

        Box::pin(async_stream::stream! {
            let Some(api_key) = config.api_key.clone() else {
                yield Err(ProviderError::NotConfigured("ANTHROPIC_API_KEY가 설정되지 않았습니다.".into()));
                return;
            };
            let body = wire::request_body(&config, &request);
            let response = match send_with_retry(&client, &config, &api_key, &body).await {
                Ok(response) => response,
                Err(error) => {
                    yield Err(error);
                    return;
                }
            };

            let mut events = response.bytes_stream().eventsource();
            let mut assembler = Assembler::default();
            while let Some(event) = events.next().await {
                let outputs = match event {
                    Ok(event) => assembler.on_event(&event.data),
                    Err(error) => Err(ProviderError::Stream(error.to_string())),
                };
                match outputs {
                    Ok(outputs) => {
                        for output in outputs {
                            let completed = matches!(output, domain::provider::StreamEvent::Completed { .. });
                            yield Ok(output);
                            if completed {
                                return;
                            }
                        }
                    }
                    Err(error) => {
                        yield Err(error);
                        return;
                    }
                }
            }
            yield Err(ProviderError::Stream("message_stop 전에 스트림이 끝났습니다.".into()));
        })
    }
}

/// 연결 실패와 재시도 가능한 상태 코드(408, 409, 429, 5xx)는 지수 백오프로 다시 보낸다.
async fn send_with_retry(
    client: &reqwest::Client,
    config: &AnthropicConfig,
    api_key: &str,
    body: &serde_json::Value,
) -> Result<Response, ProviderError> {
    let url = format!("{}/v1/messages", config.base_url.trim_end_matches('/'));
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut request = client
            .post(&url)
            .header("x-api-key", api_key)
            .header("anthropic-version", API_VERSION)
            .json(body);
        if wire::uses_server_fallback(&config.model) {
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }

        let (error, delay) = match request.send().await {
            Ok(response) if response.status().is_success() => return Ok(response),
            Ok(response) => {
                let status = response.status();
                let delay = retry_after(response.headers());
                let error = ProviderError::Http {
                    status: status.as_u16(),
                    message: error_message(response).await,
                };
                if !is_retryable(status) {
                    return Err(error);
                }
                (error, delay)
            }
            Err(error) if error.is_connect() || error.is_timeout() => {
                (ProviderError::Network(error.to_string()), None)
            }
            Err(error) => return Err(ProviderError::Network(error.to_string())),
        };

        if attempt >= MAX_ATTEMPTS {
            return Err(error);
        }
        let delay = delay.unwrap_or_else(|| backoff(attempt));
        tracing::warn!(%error, attempt, ?delay, "retrying Anthropic request");
        tokio::time::sleep(delay).await;
    }
}

fn is_retryable(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 409 | 429) || status.is_server_error()
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds: f64 = headers.get("retry-after")?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs_f64(
        seconds.clamp(0.0, MAX_BACKOFF.as_secs_f64()),
    ))
}

fn backoff(attempt: u32) -> Duration {
    let millis = 500u64.saturating_mul(1 << attempt.min(6));
    Duration::from_millis(millis).min(MAX_BACKOFF)
}

/// API 오류 본문 `{"error": {"message": ...}}`에서 메시지를 꺼낸다.
async fn error_message(response: Response) -> String {
    let text = response.text().await.unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|json| json["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or(text)
}
