//! Gmail REST API 클라이언트. OAuth 새로고침 토큰으로 액세스 토큰을 받아 캐시한다.

use futures_util::future::try_join_all;
use google_oauth::{Credentials, RefreshError, TokenSource};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::message::Message;

/// 만료 이만큼 전이면 토큰을 새로 받는다.
/// 오류 응답 본문을 이 길이까지만 보여 준다.
const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct GmailConfig {
    /// 새로고침 토큰은 `https://www.googleapis.com/auth/gmail.modify` 범위로 받은 것이다.
    pub credentials: Credentials,
    pub api_base: String,
}

impl GmailConfig {
    pub const DEFAULT_API_BASE: &str = "https://gmail.googleapis.com";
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub email_address: String,
    pub history_id: String,
}

#[derive(Deserialize)]
struct IdPage {
    #[serde(default)]
    messages: Vec<Id>,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

pub struct GmailClient {
    http: reqwest::Client,
    config: GmailConfig,
    token: TokenSource,
}

impl GmailClient {
    pub fn new(config: GmailConfig) -> Self {
        Self {
            http: reqwest::Client::new(),
            token: TokenSource::new(config.credentials.clone()),
            config,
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

    /// 받은편지함에 새 메일이 오면 Pub/Sub 토픽으로 알리게 한다. 최대 7일 유효하니 하루마다 다시 부른다.
    pub async fn watch(&self, topic: &str) -> Result<()> {
        self.post(
            "watch",
            &json!({"topicName": topic, "labelIds": ["INBOX"], "labelFilterBehavior": "include"}),
        )
        .await
        .map(drop)
    }

    /// Google API를 직접 부를 때 쓰는 액세스 토큰(같은 새로고침 토큰, 같은 캐시).
    pub async fn token(&self) -> Result<String> {
        self.access_token().await
    }

    /// 계정 주소와 지금의 `historyId`.
    pub async fn profile(&self) -> Result<Profile> {
        self.get("profile", &[]).await
    }

    /// 검색어에 맞는 메시지 id를 최신순으로 `max`개까지.
    pub async fn list_ids(&self, query: &str, max: u32) -> Result<Vec<String>> {
        let max = max.to_string();
        let page: IdPage = self
            .get("messages", &[("q", query), ("maxResults", &max)])
            .await?;
        Ok(page.messages.into_iter().map(|message| message.id).collect())
    }

    /// `start` 뒤로 새로 온 메시지 id와 새 `historyId`. `start`가 너무 오래됐으면 `None`.
    pub async fn history(&self, start: &str) -> Result<Option<(Vec<String>, String)>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            history: Vec<Entry>,
            history_id: String,
            next_page_token: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Entry {
            #[serde(default)]
            messages_added: Vec<Added>,
        }
        #[derive(Deserialize)]
        struct Added {
            message: Id,
        }
        let mut ids = Vec::new();
        let mut token = String::new();
        loop {
            let mut query = vec![("startHistoryId", start), ("historyTypes", "messageAdded")];
            if !token.is_empty() {
                query.push(("pageToken", &token));
            }
            let page: Page = match self.get("history", &query).await {
                Ok(page) => page,
                Err(error) if error.0.starts_with("Gmail API returned 404") => return Ok(None),
                Err(error) => return Err(error),
            };
            ids.extend(
                page.history
                    .into_iter()
                    .flat_map(|entry| entry.messages_added)
                    .map(|added| added.message.id),
            );
            match page.next_page_token {
                Some(next) => token = next,
                None => {
                    ids.sort();
                    ids.dedup();
                    return Ok(Some((ids, page.history_id)));
                }
            }
        }
    }

    /// 머리글(`From`·`Subject`)과 받은 시각만 읽는다.
    pub async fn metadata(&self, id: &str) -> Result<Message> {
        self.get(
            &format!("messages/{}", encode(id)),
            &[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "Subject"),
            ],
        )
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
            self.token.forget().await;
        }
        let text = response.text().await.unwrap_or_default();
        Err(GmailError(format!(
            "Gmail API returned {status}: {}",
            crate::message::truncate(text.trim(), MAX_ERROR_CHARS)
        )))
    }

    async fn access_token(&self) -> Result<String> {
        self.token
            .access_token(&self.http)
            .await
            .map_err(|error| match error {
                RefreshError::Rejected { .. } => GmailError(format!(
                    "Google OAuth {error}. Check GMAIL_CLIENT_ID, GMAIL_CLIENT_SECRET and GMAIL_REFRESH_TOKEN."
                )),
                other => GmailError(format!("Google OAuth {other}")),
            })
    }
}

/// 메시지 ID는 영숫자지만 모델이 넘긴 값이라 경로에 넣기 전에 걸러 둔다.
fn encode(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}

fn network(error: reqwest::Error) -> GmailError {
    GmailError(format!("cannot reach Google: {error}"))
}
