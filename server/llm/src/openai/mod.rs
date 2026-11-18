//! OpenAI Chat Completions 어댑터. 같은 API를 흉내 내는 호환 서버(Ollama 등)에도 쓴다.

mod assemble;
mod wire;

use domain::provider::{ChatRequest, Provider, ProviderError, ProviderStream, StreamEvent};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::Response;

use self::assemble::Assembler;
pub use self::wire::IMAGE_OMITTED;
use crate::http::{MAX_ATTEMPTS, backoff, error_message, is_retryable, retry_after};

#[derive(Debug, Clone)]
pub struct OpenAiConfig {
    /// 없으면 `Authorization` 헤더를 보내지 않는다.
    pub api_key: Option<String>,
    /// `/v1`까지 포함한 주소. 요청은 `{base_url}/chat/completions`로 보낸다.
    pub base_url: String,
    pub model: String,
    /// `reasoning_effort`. 추론 모델이 아니면 `None`으로 둔다.
    pub effort: Option<String>,
    /// `max_completion_tokens`.
    pub max_tokens: Option<u32>,
    /// 모델이 이미지를 볼 수 있는지. `false`면 이미지를 안내 글로 바꿔 보낸다.
    pub vision: bool,
}

impl OpenAiConfig {
    pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
}

pub struct OpenAiProvider {
    client: reqwest::Client,
    config: OpenAiConfig,
    /// 키가 꼭 필요한 제공자면 키를 담는 환경 변수 이름. 키 없이 부르면 이 이름으로 안내한다.
    required_key: Option<&'static str>,
}

impl OpenAiProvider {
    /// OpenAI API용. 키가 없으면 요청할 때 `NotConfigured`를 낸다.
    pub fn new(config: OpenAiConfig) -> Self {
        Self {
            client: reqwest::Client::new(),
            config,
            required_key: Some("OPENAI_API_KEY"),
        }
    }

    /// 키 없이도 동작하는 호환 서버용.
    pub(crate) fn compatible(config: OpenAiConfig) -> Self {
        Self {
            required_key: None,
            ..Self::new(config)
        }
    }

    pub fn vision(&self) -> bool {
        self.config.vision
    }
}

impl Provider for OpenAiProvider {
    fn stream(&self, request: ChatRequest) -> ProviderStream {
        let client = self.client.clone();
        let config = self.config.clone();
        let required_key = self.required_key;

        Box::pin(async_stream::stream! {
            if let (Some(name), None) = (required_key, &config.api_key) {
                yield Err(ProviderError::NotConfigured(format!("{name}가 설정되지 않았습니다.")));
                return;
            }
            let body = wire::request_body(&config, &request);
            let response = match send_with_retry(&client, &config, &body).await {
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
                            let completed = matches!(output, StreamEvent::Completed { .. });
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
            match assembler.finish_without_done() {
                Some(completed) => yield Ok(completed),
                None => yield Err(ProviderError::Stream("[DONE] 전에 스트림이 끝났습니다.".into())),
            }
        })
    }
}

/// 연결 실패와 재시도 가능한 상태 코드(408, 409, 429, 5xx)는 지수 백오프로 다시 보낸다.
async fn send_with_retry(
    client: &reqwest::Client,
    config: &OpenAiConfig,
    body: &serde_json::Value,
) -> Result<Response, ProviderError> {
    let url = format!("{}/chat/completions", config.base_url.trim_end_matches('/'));
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut request = client.post(&url).json(body);
        if let Some(api_key) = &config.api_key {
            request = request.bearer_auth(api_key);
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
        tracing::warn!(%error, attempt, ?delay, url, "retrying chat completions request");
        tokio::time::sleep(delay).await;
    }
}
