//! Google OAuth 새로고침 토큰으로 액세스 토큰을 받아 두고 만료 전까지 재사용한다.
//! Gmail과 Google Calendar 클라이언트가 함께 쓴다.

use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::sync::Mutex;

/// 만료 이 시간 전부터는 새로 받는다.
const MARGIN: Duration = Duration::from_secs(60);
const DEFAULT_EXPIRY_SECS: u64 = 3600;
/// 오류 본문을 이 글자 수까지만 담는다.
const MAX_DETAIL_CHARS: usize = 500;

/// OAuth 클라이언트와 사용자가 승인해 둔 새로고침 토큰.
#[derive(Debug, Clone)]
pub struct Credentials {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    pub token_url: String,
}

impl Credentials {
    pub const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

    pub fn new(client_id: String, client_secret: String, refresh_token: String) -> Self {
        Self {
            client_id,
            client_secret,
            refresh_token,
            token_url: Self::DEFAULT_TOKEN_URL.to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshError {
    /// Google에 닿지 못했다.
    Network(String),
    /// 4xx. 새로고침 토큰이 만료·취소됐거나 클라이언트 값이 틀렸다(`invalid_grant` 등).
    Rejected { status: u16, detail: String },
    /// 그 밖의 실패 응답(5xx 등). 잠시 뒤 다시 하면 될 수 있다.
    Failed { status: u16 },
    /// 응답을 읽지 못했다.
    Malformed(String),
}

impl std::fmt::Display for RefreshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(error) => write!(f, "cannot reach Google: {error}"),
            Self::Rejected { status, detail } => {
                write!(f, "token refresh failed ({status}): {detail}")
            }
            Self::Failed { status } => write!(f, "token refresh failed ({status})"),
            Self::Malformed(error) => write!(f, "bad OAuth token response: {error}"),
        }
    }
}

impl std::error::Error for RefreshError {}

/// 액세스 토큰 저장소. 요청마다 [`access_token`](Self::access_token)을 부르면 된다.
pub struct TokenSource {
    credentials: Credentials,
    cached: Mutex<Option<(String, Instant)>>,
}

impl TokenSource {
    pub fn new(credentials: Credentials) -> Self {
        Self {
            credentials,
            cached: Mutex::new(None),
        }
    }

    /// 유효한 액세스 토큰. 만료가 가까우면 `http`로 새로 받는다.
    pub async fn access_token(&self, http: &reqwest::Client) -> Result<String, RefreshError> {
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
            #[serde(default = "default_expiry")]
            expires_in: u64,
        }
        fn default_expiry() -> u64 {
            DEFAULT_EXPIRY_SECS
        }

        let mut cached = self.cached.lock().await;
        if let Some((token, expires)) = cached.as_ref()
            && Instant::now() + MARGIN < *expires
        {
            return Ok(token.clone());
        }
        let credentials = &self.credentials;
        let response = http
            .post(&credentials.token_url)
            .form(&[
                ("client_id", credentials.client_id.as_str()),
                ("client_secret", credentials.client_secret.as_str()),
                ("refresh_token", credentials.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(|error| RefreshError::Network(error.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(if status.is_client_error() {
                RefreshError::Rejected {
                    status: status.as_u16(),
                    detail: truncate(text.trim()),
                }
            } else {
                RefreshError::Failed {
                    status: status.as_u16(),
                }
            });
        }
        let token: Token = response
            .json()
            .await
            .map_err(|error| RefreshError::Malformed(error.to_string()))?;
        let expires = Instant::now() + Duration::from_secs(token.expires_in);
        *cached = Some((token.access_token.clone(), expires));
        Ok(token.access_token)
    }

    /// API가 토큰을 거절(401)했을 때 부른다. 다음 호출에서 새로 받는다.
    pub async fn forget(&self) {
        *self.cached.lock().await = None;
    }
}

fn truncate(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(MAX_DETAIL_CHARS).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
