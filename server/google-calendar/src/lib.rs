//! `CalendarRemote` 어댑터: Google Calendar API v3 클라이언트.
//!
//! 인증은 Gmail과 같은 OAuth 클라이언트의 새로고침 토큰을 쓴다(`gmail.modify`와 `calendar` 범위를
//! 함께 승인해 받은 토큰). 액세스 토큰은 받아서 만료 전까지 캐시한다.
//! 참석자에게 메일이 가지 않도록 쓰기 요청에는 항상 `sendUpdates=none`을 붙인다.
//!
//! 주의: Google Cloud에서 OAuth 앱이 "테스트" 상태면 새로고침 토큰이 7일 뒤 만료된다.
//! 앱을 "프로덕션"으로 바꿔 두어야 한다(검증 받지 않은 앱이라 경고 화면이 뜨지만 개인용으로 쓸 수 있다).

#[cfg(test)]
mod tests;
mod wire;

use std::time::{Duration, Instant};

use async_trait::async_trait;
use domain::calendar::{CalendarRemote, RemoteCalendar, RemoteChanges, RemoteError, RemoteEvent};
use reqwest::{Method, StatusCode, Url};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Mutex;

/// 만료 이만큼 전이면 토큰을 새로 받는다.
const TOKEN_MARGIN: Duration = Duration::from_secs(60);
/// 오류 응답 본문을 이 길이까지만 보여 준다.
const MAX_ERROR_CHARS: usize = 300;
/// 한 쪽에 받는 일정 수(API 최대값).
const PAGE_SIZE: &str = "2500";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct GoogleCalendarConfig {
    pub client_id: String,
    pub client_secret: String,
    /// `https://www.googleapis.com/auth/calendar` 범위가 들어간 새로고침 토큰.
    pub refresh_token: String,
    pub api_base: String,
    pub token_url: String,
}

impl GoogleCalendarConfig {
    pub const DEFAULT_API_BASE: &str = "https://www.googleapis.com";
    pub const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
}

pub struct GoogleCalendarClient {
    http: reqwest::Client,
    config: GoogleCalendarConfig,
    token: Mutex<Option<(String, Instant)>>,
}

type Result<T> = std::result::Result<T, RemoteError>;

/// 요청이 실패했을 때 상태 코드를 어떻게 읽을지.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// 동기화 토큰으로 변경분을 받음: 410은 토큰 만료.
    Changes,
    Other,
}

impl GoogleCalendarClient {
    pub fn new(config: GoogleCalendarConfig) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(TIMEOUT)
                .build()
                .unwrap_or_default(),
            config,
            token: Mutex::new(None),
        }
    }

    fn url(&self, segments: &[&str]) -> Result<Url> {
        let mut url = Url::parse(&self.config.api_base)
            .map_err(|error| RemoteError::Api(format!("bad API base: {error}")))?;
        url.path_segments_mut()
            .map_err(|()| RemoteError::Api("bad API base".into()))?
            .pop_if_empty()
            .extend(["calendar", "v3"])
            .extend(segments);
        Ok(url)
    }

    fn events_url(&self, calendar: &str, event: Option<&str>) -> Result<Url> {
        match event {
            Some(event) => self.url(&["calendars", calendar, "events", event]),
            None => self.url(&["calendars", calendar, "events"]),
        }
    }

    async fn send(
        &self,
        method: Method,
        url: Url,
        query: &[(&str, &str)],
        body: Option<&Value>,
        etag: Option<&str>,
        purpose: Purpose,
    ) -> Result<Value> {
        // 캐시한 토큰이 거부되면(401) 한 번만 새 토큰으로 다시 보낸다.
        for attempt in 0..2 {
            let token = self.access_token().await?;
            let mut request = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(token)
                .query(query);
            if let Some(body) = body {
                request = request.json(body);
            }
            if let Some(etag) = etag {
                request = request.header(reqwest::header::IF_MATCH, etag);
            }
            let response = request.send().await.map_err(network)?;
            let status = response.status();
            if status.is_success() {
                let text = response.text().await.map_err(network)?;
                if text.trim().is_empty() {
                    return Ok(Value::Null);
                }
                return serde_json::from_str(&text)
                    .map_err(|error| RemoteError::Api(format!("bad Google response: {error}")));
            }
            let text = response.text().await.unwrap_or_default();
            if status == StatusCode::UNAUTHORIZED {
                *self.token.lock().await = None;
                if attempt == 0 {
                    continue;
                }
            }
            return Err(status_error(status, &text, purpose));
        }
        Err(RemoteError::Unauthorized(
            "Google rejected the access token".into(),
        ))
    }

    async fn get(&self, url: Url, query: &[(&str, &str)], purpose: Purpose) -> Result<Value> {
        self.send(Method::GET, url, query, None, None, purpose)
            .await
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
            // invalid_grant: 새로고침 토큰이 만료(테스트 모드 7일)되었거나 취소되었다.
            if status.is_client_error() {
                return Err(RemoteError::Unauthorized(format!(
                    "token refresh failed ({status}): {}. Get a new GOOGLE_REFRESH_TOKEN with the gmail.modify and calendar scopes.",
                    truncate(text.trim())
                )));
            }
            return Err(RemoteError::Network(format!(
                "token refresh failed ({status})"
            )));
        }
        let token: Token = response
            .json()
            .await
            .map_err(|error| RemoteError::Api(format!("bad OAuth token response: {error}")))?;
        let expires = Instant::now() + Duration::from_secs(token.expires_in);
        *cached = Some((token.access_token.clone(), expires));
        Ok(token.access_token)
    }
}

#[async_trait]
impl CalendarRemote for GoogleCalendarClient {
    async fn calendars(&self) -> Result<Vec<RemoteCalendar>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            items: Vec<wire::CalendarListEntry>,
            next_page_token: Option<String>,
        }
        let url = self.url(&["users", "me", "calendarList"])?;
        let mut calendars = Vec::new();
        let mut page_token: Option<String> = None;
        loop {
            let mut query = vec![("maxResults", "250")];
            if let Some(token) = &page_token {
                query.push(("pageToken", token));
            }
            let page: Page = parse(self.get(url.clone(), &query, Purpose::Other).await?)?;
            calendars.extend(page.items.into_iter().map(wire::calendar));
            match page.next_page_token {
                Some(token) => page_token = Some(token),
                None => return Ok(calendars),
            }
        }
    }

    async fn changes(
        &self,
        calendar: &str,
        sync_token: Option<&str>,
        time_min: &str,
    ) -> Result<RemoteChanges> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            items: Vec<wire::GoogleEvent>,
            next_page_token: Option<String>,
            next_sync_token: Option<String>,
        }
        let url = self.events_url(calendar, None)?;
        let mut events = Vec::new();
        let mut page_token: Option<String> = None;
        loop {
            let mut query = vec![
                ("singleEvents", "false"),
                ("showDeleted", "true"),
                ("maxResults", PAGE_SIZE),
            ];
            // syncToken은 timeMin과 함께 쓸 수 없다.
            match sync_token {
                Some(token) => query.push(("syncToken", token)),
                None => query.push(("timeMin", time_min)),
            }
            if let Some(token) = &page_token {
                query.push(("pageToken", token));
            }
            let page: Page = parse(self.get(url.clone(), &query, Purpose::Changes).await?)?;
            events.extend(page.items.into_iter().map(wire::event));
            match page.next_page_token {
                Some(token) => page_token = Some(token),
                None => {
                    return Ok(RemoteChanges {
                        events,
                        sync_token: page.next_sync_token,
                    });
                }
            }
        }
    }

    async fn get_event(&self, calendar: &str, remote_id: &str) -> Result<RemoteEvent> {
        let url = self.events_url(calendar, Some(remote_id))?;
        parse::<wire::GoogleEvent>(self.get(url, &[], Purpose::Other).await?).map(wire::event)
    }

    async fn insert_event(&self, calendar: &str, event: &RemoteEvent) -> Result<RemoteEvent> {
        let url = self.events_url(calendar, None)?;
        let body = wire::body(event);
        let value = self
            .send(
                Method::POST,
                url,
                &[("sendUpdates", "none")],
                Some(&body),
                None,
                Purpose::Other,
            )
            .await?;
        parse::<wire::GoogleEvent>(value).map(wire::event)
    }

    async fn update_event(
        &self,
        calendar: &str,
        remote_id: &str,
        event: &RemoteEvent,
        etag: Option<&str>,
    ) -> Result<RemoteEvent> {
        let url = self.events_url(calendar, Some(remote_id))?;
        let body = wire::body(event);
        let value = self
            .send(
                Method::PATCH,
                url,
                &[("sendUpdates", "none")],
                Some(&body),
                etag,
                Purpose::Other,
            )
            .await?;
        parse::<wire::GoogleEvent>(value).map(wire::event)
    }

    async fn delete_event(
        &self,
        calendar: &str,
        remote_id: &str,
        etag: Option<&str>,
    ) -> Result<()> {
        let url = self.events_url(calendar, Some(remote_id))?;
        self.send(
            Method::DELETE,
            url,
            &[("sendUpdates", "none")],
            None,
            etag,
            Purpose::Other,
        )
        .await
        .map(drop)
    }

    fn instance_id(&self, master_remote_id: &str, original_start: &str) -> String {
        wire::instance_id(master_remote_id, original_start)
    }
}

fn parse<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|error| RemoteError::Api(format!("bad Google response: {error}")))
}

fn status_error(status: StatusCode, text: &str, purpose: Purpose) -> RemoteError {
    let detail = truncate(text.trim());
    match status.as_u16() {
        401 => RemoteError::Unauthorized(format!("Google returned 401: {detail}")),
        // 범위(calendar)를 승인하지 않은 토큰.
        403 if text.contains("insufficient") || text.contains("SCOPE") => {
            RemoteError::Unauthorized(format!(
                "the refresh token has no calendar permission: {detail}"
            ))
        }
        410 if purpose == Purpose::Changes => RemoteError::SyncTokenExpired,
        // 이미 지운 일정.
        404 | 410 => RemoteError::NotFound,
        412 => RemoteError::Conflict,
        429 | 500..=599 => RemoteError::Network(format!("Google returned {status}")),
        _ => RemoteError::Api(format!("Google Calendar API returned {status}: {detail}")),
    }
}

fn truncate(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(MAX_ERROR_CHARS).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn network(error: reqwest::Error) -> RemoteError {
    RemoteError::Network(error.to_string())
}
