//! Ollama 어댑터. 대화는 OpenAI 호환 엔드포인트(`/v1/chat/completions`)로 하고,
//! 모델 능력(비전·도구)은 Ollama 고유 API `/api/show`로 확인한다.

use domain::provider::{ChatRequest, Provider, ProviderStream};
use serde_json::json;

use crate::openai::{OpenAiConfig, OpenAiProvider};

#[derive(Debug, Clone)]
pub struct OllamaConfig {
    /// Ollama 서버 주소(`/v1` 없이).
    pub base_url: String,
    pub model: String,
    /// 비전 지원 여부. `None`이면 `/api/show`로 확인한다.
    pub vision: Option<bool>,
}

impl OllamaConfig {
    pub const DEFAULT_BASE_URL: &str = "http://localhost:11434";
}

/// 모델이 할 수 있는 일. `/api/show`의 `capabilities`에서 읽는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelCaps {
    pub vision: bool,
    pub tools: bool,
}

pub struct OllamaProvider {
    inner: OpenAiProvider,
}

impl OllamaProvider {
    /// 비전 지원 여부가 설정에 없으면 서버에 물어본다. 확인하지 못하면 비전 없음으로 본다.
    pub async fn new(config: OllamaConfig) -> Self {
        let base_url = config.base_url.trim_end_matches('/').to_owned();
        let vision = match config.vision {
            Some(vision) => vision,
            None => match capabilities(&base_url, &config.model).await {
                Ok(caps) => {
                    if !caps.tools {
                        tracing::warn!(model = %config.model, "this Ollama model does not report tool support");
                    }
                    caps.vision
                }
                Err(error) => {
                    tracing::warn!(%error, model = %config.model, "cannot read Ollama model capabilities; assuming no vision");
                    false
                }
            },
        };
        Self {
            inner: OpenAiProvider::compatible(OpenAiConfig {
                api_key: None,
                base_url: format!("{base_url}/v1"),
                model: config.model,
                effort: None,
                max_tokens: None,
                vision,
            }),
        }
    }

    pub fn vision(&self) -> bool {
        self.inner.vision()
    }
}

impl Provider for OllamaProvider {
    fn stream(&self, request: ChatRequest) -> ProviderStream {
        self.inner.stream(request)
    }
}

/// `POST /api/show`로 모델 능력을 읽는다.
pub async fn capabilities(base_url: &str, model: &str) -> Result<ModelCaps, String> {
    let url = format!("{}/api/show", base_url.trim_end_matches('/'));
    let response = reqwest::Client::new()
        .post(&url)
        .json(&json!({ "model": model }))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.map_err(|error| error.to_string())?;
    if !status.is_success() {
        return Err(format!("HTTP {status}: {}", body["error"]));
    }
    let has = |name: &str| {
        body["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|cap| cap == name))
    };
    Ok(ModelCaps {
        vision: has("vision"),
        tools: has("tools"),
    })
}
