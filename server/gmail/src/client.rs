//! Gmail REST API 클라이언트. OAuth 새로고침 토큰으로 액세스 토큰을 받아 캐시한다.

use std::time::{Duration, Instant};

use futures_util::future::try_join_all;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::message::Message;

/// 만료 이만큼 전이면 토큰을 새로 받는다.
const TOKEN_MARGIN: Duration = Duration::from_secs(60);
/// 오류 응답 본문을 이 길이까지만 보여 준다.
const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct GmailConfig {
    pub client_id: String,
    pub client_secret: String,
    /// `https://www.googleapis.com/auth/gmail.modify` 범위로 받은 새로고침 토큰.
    pub refresh_token: String,
    pub api_base: String,
    pub token_url: String,
}

impl GmailConfig {
    pub const DEFAULT_API_BASE: &str = "https://gmail.googleapis.com";
    pub const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GmailError(pub String);

impl std::fmt::Display for GmailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type Result<T> = std::result::Result<T, GmailError>;

#[derive(Debug, Clone, Deserialize)]
pub struct Label {
    pub id: String,
    pub name: String,
    /// `system` | `user`
    #[serde(default, rename = "type")]
    pub kind: String,
}

pub struct GmailClient {
    http: reqwest::Client,
    config: GmailConfig,
    token: Mutex<Option<(String, Instant)>>,
}

impl GmailClient {
    pub fn new(config: GmailConfig) -> Self {
        Self {
            http: reqwest::Client::new(),
            config,
            token: Mutex::new(None),
        }
    }

    /// 검색어에 맞는 메시지를 최신순으로 `max`개까지, 머리글과 미리보기만 읽는다.
    pub async fn search(&self, query: &str, max: u32) -> Result<Vec<Message>> {
        #[derive(Deserialize)]
        struct Page {
            #[serde(default)]
            messages: Vec<Id>,
        }
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        let max = max.to_string();
        let page: Page = self
            .get("messages", &[("q", query), ("maxResults", &max)])
            .await?;
        let paths: Vec<String> = page
            .messages
            .iter()
            .map(|message| format!("messages/{}", encode(&message.id)))
            .collect();
        try_join_all(paths.iter().map(|path| {
            self.get(
                path,
                &[
                    ("format", "metadata"),
                    ("metadataHeaders", "From"),
                    ("metadataHeaders", "Subject"),
                    ("metadataHeaders", "Date"),
                ],
            )
        }))
        .await
    }

    pub async fn read(&self, id: &str) -> Result<Message> {
        self.get(&format!("messages/{}", encode(id)), &[("format", "full")])
            .await
    }

    pub async fn labels(&self) -> Result<Vec<Label>> {
        #[derive(Deserialize)]
        struct Labels {
            #[serde(default)]
            labels: Vec<Label>,
        }
        Ok(self.get::<Labels>("labels", &[]).await?.labels)
    }

    pub async fn create_label(&self, name: &str) -> Result<Label> {
        let body = json!({
            "name": name,
            "labelListVisibility": "labelShow",
            "messageListVisibility": "show",
        });
        let value = self.post("labels", &body).await?;
        serde_json::from_value(value).map_err(|error| GmailError(format!("bad label: {error}")))
    }

    pub async fn batch_modify(
        &self,
        ids: &[String],
        add: &[String],
        remove: &[String],
    ) -> Result<()> {
        let body = json!({ "ids": ids, "addLabelIds": add, "removeLabelIds": remove });
        self.post("messages/batchModify", &body).await.map(drop)
    }

    async fn get<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        let token = self.access_token().await?;
        let response = self
            .http
            .get(self.url(path))
            .bearer_auth(token)
            .query(query)
            .send()
            .await
            .map_err(network)?;
        let response = self.check(response).await?;
        response
            .json()
            .await
            .map_err(|error| GmailError(format!("bad Gmail response: {error}")))
    }

    /// 본문이 없는 응답(204)은 `null`.
    async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let token = self.access_token().await?;
        let response = self
            .http
            .post(self.url(path))
            .bearer_auth(token)
            .json(body)
            .send()
            .await
            .map_err(network)?;
        let text = self.check(response).await?.text().await.map_err(network)?;
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .map_err(|error| GmailError(format!("bad Gmail response: {error}")))
    }

    fn url(&self, path: &str) -> String {
        format!(
            "{}/gmail/v1/users/me/{path}",
            self.config.api_base.trim_end_matches('/')
        )
    }

    /// 실패 응답을 오류로 바꾼다. 401이면 캐시한 토큰을 버려 다음 호출에서 새로 받는다.
    async fn check(&self, response: reqwest::Response) -> Result<reqwest::Response> {
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if status == reqwest::StatusCode::UNAUTHORIZED {
            *self.token.lock().await = None;
        }
        let text = response.text().await.unwrap_or_default();
        Err(GmailError(format!(
            "Gmail API returned {status}: {}",
            crate::message::truncate(text.trim(), MAX_ERROR_CHARS)
        )))
    }

    async fn access_token(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
            #[serde(default = "default_expiry")]
            expires_in: u64,
        }
        fn default_expiry() -> u64 {
            3600
        }

        let mut cached = self.token.lock().await;
        if let Some((token, expires)) = cached.as_ref()
            && Instant::now() + TOKEN_MARGIN < *expires
        {
            return Ok(token.clone());
        }
        let response = self
            .http
            .post(&self.config.token_url)
            .form(&[
                ("client_id", self.config.client_id.as_str()),
                ("client_secret", self.config.client_secret.as_str()),
                ("refresh_token", self.config.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()
            .await
            .map_err(network)?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(GmailError(format!(
                "Google OAuth token refresh failed ({status}): {}. Check GMAIL_CLIENT_ID, GMAIL_CLIENT_SECRET and GMAIL_REFRESH_TOKEN.",
                crate::message::truncate(text.trim(), MAX_ERROR_CHARS)
            )));
        }
        let token: Token = response
            .json()
            .await
            .map_err(|error| GmailError(format!("bad OAuth token response: {error}")))?;
        let expires = Instant::now() + Duration::from_secs(token.expires_in);
        *cached = Some((token.access_token.clone(), expires));
        Ok(token.access_token)
    }
}

/// 메시지 ID는 영숫자지만 모델이 넘긴 값이라 경로에 넣기 전에 걸러 둔다.
fn encode(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}

fn network(error: reqwest::Error) -> GmailError {
    GmailError(format!("cannot reach Google: {error}"))
}
