//! `gmail.readonly` 동의. 같은 OAuth 클라이언트로 이 범위만 따로 받는다(이전에 준 범위를 합치지
//! 않으므로 이 토큰으로는 읽기만 된다). 돌아오는 주소는 이 PC의 서버(루프백)다.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::Result;

pub const SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
/// 실시간 알림(Pub/Sub 구독)을 만들고 읽는 데 쓴다. 알림을 켠 경우에만 함께 요청한다.
pub const PUBSUB_SCOPE: &str = "https://www.googleapis.com/auth/pubsub";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// 동의 화면에서 돌아오기를 기다리는 시간.
const PENDING: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
    pub token_url: String,
    /// 예: `http://127.0.0.1:7878/api/mail/oauth/callback`
    pub redirect_uri: String,
    /// 실시간 알림을 켠 경우 동의 화면에 Pub/Sub 권한도 올린다.
    pub pubsub: bool,
}

struct Pending {
    state: String,
    verifier: String,
    since: Instant,
}

#[derive(Default)]
pub struct Consent {
    pending: Mutex<Option<Pending>>,
}

fn random() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

impl Consent {
    /// 브라우저에서 열 동의 주소.
    pub fn start(&self, client: &OAuthClient) -> Result<String> {
        let (state, verifier) = (random(), random());
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let scope = if client.pubsub {
            format!("{SCOPE} {PUBSUB_SCOPE}")
        } else {
            SCOPE.to_owned()
        };
        let url = reqwest::Url::parse_with_params(
            AUTH_URL,
            &[
                ("client_id", client.client_id.as_str()),
                ("redirect_uri", client.redirect_uri.as_str()),
                ("response_type", "code"),
                ("scope", scope.as_str()),
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("state", state.as_str()),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
            ],
        )
        .map_err(|error| error.to_string())?;
        *self.pending.lock().unwrap_or_else(|p| p.into_inner()) = Some(Pending {
            state,
            verifier,
            since: Instant::now(),
        });
        Ok(url.into())
    }

    /// 돌아온 코드를 새로고침 토큰으로 바꾼다. `state`는 한 번만 쓴다.
    pub async fn finish(&self, client: &OAuthClient, state: &str, code: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Token {
            refresh_token: Option<String>,
            #[serde(default)]
            scope: String,
        }
        let verifier = {
            let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            if !pending
                .as_ref()
                .is_some_and(|p| p.state == state && p.since.elapsed() < PENDING)
            {
                return Err("연결을 다시 시작해 주세요(요청이 없거나 시간이 지났습니다)".into());
            }
            pending.take().map(|p| p.verifier).unwrap_or_default()
        };
        let response = reqwest::Client::new()
            .post(&client.token_url)
            .timeout(Duration::from_secs(30))
            .form(&[
                ("client_id", client.client_id.as_str()),
                ("client_secret", client.client_secret.as_str()),
                ("redirect_uri", client.redirect_uri.as_str()),
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", verifier.as_str()),
            ])
            .send()
            .await
            .map_err(|error| format!("Google에 닿지 못했습니다: {error}"))?;
        if !response.status().is_success() {
            return Err(format!("Google이 코드를 거절했습니다({})", response.status()));
        }
        let token: Token = response
            .json()
            .await
            .map_err(|error| format!("Google 응답을 읽지 못했습니다: {error}"))?;
        if !token.scope.split_whitespace().any(|scope| scope == SCOPE) {
            return Err("Gmail 읽기 권한이 체크되지 않았습니다. 다시 연결하며 체크해 주세요".into());
        }
        token
            .refresh_token
            .ok_or_else(|| "새로고침 토큰을 받지 못했습니다".to_owned())
    }
}
