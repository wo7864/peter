//! Web Push 발송 어댑터(RFC 8030·8291·8292). 암호화와 VAPID 서명은 순수 Rust(`web-push-native`)로 하고
//! 요청은 `reqwest`로 보낸다. VAPID 키는 파일 하나(`~/.agent/vapid.json`)에 보관한다.

use std::{
    path::{Path, PathBuf},
    sync::RwLock,
    time::Duration,
};

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use domain::push::{PushError, PushMessage, PushOutcome, PushSender, PushSubscription};
use serde::{Deserialize, Serialize};
use web_push_native::{
    Auth, WebPushBuilder,
    jwt_simple::{
        algorithms::{ECDSAP256KeyPairLike, ECDSAP256PublicKeyLike, ES256KeyPair},
        claims::Claims,
        prelude::Clock,
    },
    p256::PublicKey,
};

/// 휴대폰이 꺼져 있을 때 푸시 서비스가 메시지를 들고 있는 시간. 일정 알림은 늦으면 의미가 없다.
const TTL: Duration = Duration::from_secs(60 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// VAPID JWT의 발급·유효 시작 시각을 이만큼 앞당긴다. PC 시계가 푸시 서비스보다 조금만 빨라도
/// `nbf`가 미래가 되어 FCM이 "invalid JWT"로 거절한다(실측: 4건 중 1건 꼴).
const CLOCK_SKEW: Duration = Duration::from_secs(60);

/// `vapid.json` 형식. 비밀키는 P-256 스칼라 32바이트(URL-safe base64).
#[derive(Serialize, Deserialize)]
struct VapidFile {
    private_key: String,
}

pub struct WebPushClient {
    key_pair: ES256KeyPair,
    public_key: String,
    /// VAPID `sub` (`mailto:` 또는 `https:`). Apple은 `localhost` 연락처를 거부한다.
    /// Tailnet 주소를 서버가 뜬 뒤에 알게 될 수 있어 바꿀 수 있게 둔다.
    subject: RwLock<String>,
    http: reqwest::Client,
}

impl WebPushClient {
    /// `path`의 VAPID 키를 읽고, 없으면 새로 만들어 저장한다.
    pub fn load_or_create(path: &Path, subject: String) -> Result<Self, PushError> {
        let key_pair = match std::fs::read_to_string(path) {
            Ok(text) => {
                let file: VapidFile = serde_json::from_str(&text)
                    .map_err(|error| PushError(format!("{}: {error}", path.display())))?;
                let bytes = URL_SAFE_NO_PAD
                    .decode(file.private_key.trim())
                    .map_err(|error| PushError(format!("{}: {error}", path.display())))?;
                ES256KeyPair::from_bytes(&bytes)
                    .map_err(|error| PushError(format!("{}: {error}", path.display())))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let key_pair = ES256KeyPair::generate();
                save_key(path, &key_pair)?;
                tracing::info!(path = %path.display(), "created a new VAPID key");
                key_pair
            }
            Err(error) => return Err(PushError(format!("{}: {error}", path.display()))),
        };
        Self::new(key_pair, subject)
    }

    fn new(key_pair: ES256KeyPair, subject: String) -> Result<Self, PushError> {
        let public = key_pair.public_key().public_key().to_bytes_uncompressed();
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|error| PushError(error.to_string()))?;
        Ok(Self {
            key_pair,
            public_key: URL_SAFE_NO_PAD.encode(public),
            subject: RwLock::new(subject),
            http,
        })
    }

    pub fn subject(&self) -> String {
        self.subject
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn set_subject(&self, subject: String) {
        *self
            .subject
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = subject;
    }

    /// 암호화·서명된 HTTP 요청을 만든다.
    fn build_request(
        &self,
        subscription: &PushSubscription,
        message: &PushMessage,
    ) -> Result<http::Request<Vec<u8>>, PushError> {
        let endpoint = subscription
            .endpoint
            .parse()
            .map_err(|error| PushError(format!("bad endpoint: {error}")))?;
        let p256dh = URL_SAFE_NO_PAD
            .decode(subscription.p256dh.trim_end_matches('='))
            .map_err(|error| PushError(format!("bad p256dh: {error}")))?;
        let ua_public = PublicKey::from_sec1_bytes(&p256dh)
            .map_err(|error| PushError(format!("bad p256dh: {error}")))?;
        let auth = URL_SAFE_NO_PAD
            .decode(subscription.auth.trim_end_matches('='))
            .map_err(|error| PushError(format!("bad auth: {error}")))?;
        if auth.len() != 16 {
            return Err(PushError("bad auth: expected 16 bytes".into()));
        }
        let subject = self.subject();
        let body = serde_json::to_vec(message).map_err(|error| PushError(error.to_string()))?;
        let authorization = self.vapid_header(&endpoint, &subject)?;
        let mut request = WebPushBuilder::new(endpoint, ua_public, Auth::clone_from_slice(&auth))
            .with_valid_duration(TTL)
            .build(body)
            .map_err(|error| PushError(error.to_string()))?;
        let value = http::HeaderValue::from_str(&authorization)
            .map_err(|error| PushError(error.to_string()))?;
        request
            .headers_mut()
            .insert(http::header::AUTHORIZATION, value);
        Ok(request)
    }

    /// `vapid t=<JWT>, k=<공개키>` 헤더 값. `web-push-native`의 서명은 `iat`·`nbf`를 지금으로 두므로
    /// 시계 차이를 견디도록 직접 서명한다.
    fn vapid_header(&self, endpoint: &http::Uri, subject: &str) -> Result<String, PushError> {
        let (Some(scheme), Some(host)) = (endpoint.scheme_str(), endpoint.host()) else {
            return Err(PushError("bad endpoint: missing scheme or host".into()));
        };
        let earlier = Clock::now_since_epoch() - CLOCK_SKEW.into();
        let mut claims = Claims::create(TTL.into())
            .with_audience(format!("{scheme}://{host}"))
            .with_subject(subject)
            .invalid_before(earlier);
        claims.issued_at = Some(earlier);
        let token = self
            .key_pair
            .sign(claims)
            .map_err(|error| PushError(format!("VAPID signing failed: {error}")))?;
        Ok(format!("vapid t={token}, k={}", self.public_key))
    }
}

fn save_key(path: &Path, key_pair: &ES256KeyPair) -> Result<(), PushError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|error| PushError(format!("{}: {error}", parent.display())))?;
    }
    let file = VapidFile {
        private_key: URL_SAFE_NO_PAD.encode(key_pair.to_bytes()),
    };
    let text = serde_json::to_string_pretty(&file).map_err(|error| PushError(error.to_string()))?;
    std::fs::write(path, text).map_err(|error| PushError(format!("{}: {error}", path.display())))
}

/// 기본 키 파일 위치를 정하는 데 쓰는 도우미.
pub fn default_key_path(agent_home: &Path) -> PathBuf {
    agent_home.join("vapid.json")
}

#[async_trait]
impl PushSender for WebPushClient {
    fn public_key(&self) -> String {
        self.public_key.clone()
    }

    async fn send(
        &self,
        subscription: &PushSubscription,
        message: &PushMessage,
    ) -> Result<PushOutcome, PushError> {
        let request = self.build_request(subscription, message)?;
        let (parts, body) = request.into_parts();
        let mut builder = self
            .http
            .post(parts.uri.to_string())
            // 일정 알림은 바로 깨워서 보여 줘야 한다.
            .header("Urgency", "high")
            .body(body);
        for (name, value) in &parts.headers {
            builder = builder.header(name.as_str(), value.as_bytes());
        }
        let response = builder
            .send()
            .await
            .map_err(|error| PushError(format!("push request failed: {error}")))?;
        let status = response.status();
        if status.is_success() {
            return Ok(PushOutcome::Sent);
        }
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
            return Ok(PushOutcome::Gone);
        }
        let detail = response.text().await.unwrap_or_default();
        Err(PushError(format!(
            "push service returned {status}: {detail}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use web_push_native::p256::{SecretKey, elliptic_curve::sec1::ToEncodedPoint};

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("web-push-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("vapid.json")
    }

    #[test]
    fn creates_the_key_once_and_reloads_it() {
        let path = temp_path("reload");
        let first =
            WebPushClient::load_or_create(&path, "https://pc.example.ts.net".into()).unwrap();
        let second =
            WebPushClient::load_or_create(&path, "https://pc.example.ts.net".into()).unwrap();
        assert_eq!(first.public_key(), second.public_key());
        // 비압축 P-256 공개키(65바이트, 0x04로 시작).
        let raw = URL_SAFE_NO_PAD.decode(first.public_key()).unwrap();
        assert_eq!(raw.len(), 65);
        assert_eq!(raw[0], 4);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn builds_an_encrypted_vapid_request() {
        let path = temp_path("request");
        let client =
            WebPushClient::load_or_create(&path, "https://pc.example.ts.net".into()).unwrap();
        let browser =
            SecretKey::random(&mut web_push_native::p256::elliptic_curve::rand_core::OsRng);
        let subscription = PushSubscription {
            endpoint: "https://web.push.apple.com/abc".into(),
            p256dh: URL_SAFE_NO_PAD.encode(browser.public_key().to_encoded_point(false).as_bytes()),
            auth: URL_SAFE_NO_PAD.encode([7u8; 16]),
            label: String::new(),
            created_at: 0,
        };
        let message = PushMessage {
            title: "Peter 일정 알림".into(),
            body: "30분 뒤 치과".into(),
            tag: "r1".into(),
            url: "/#calendar".into(),
        };
        let request = client.build_request(&subscription, &message).unwrap();
        assert_eq!(request.headers()["content-encoding"], "aes128gcm");
        assert_eq!(request.headers()["ttl"], "3600");
        let authorization = request.headers()["authorization"].to_str().unwrap();
        assert!(authorization.starts_with("vapid t="), "{authorization}");
        assert!(authorization.contains(&format!("k={}", client.public_key())));
        // 시계 차이를 견디도록 nbf를 앞당겨 서명한다.
        let token = authorization["vapid t=".len()..].split(',').next().unwrap();
        let claims: serde_json::Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(token.split('.').nth(1).unwrap())
                .unwrap(),
        )
        .unwrap();
        let now = Clock::now_since_epoch().as_secs();
        assert!(claims["nbf"].as_u64().unwrap() + 30 < now, "{claims}");
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        // 본문은 암호화되어 평문이 보이지 않는다.
        assert!(!String::from_utf8_lossy(request.body()).contains("치과"));

        let bad = PushSubscription {
            auth: "short".into(),
            ..subscription
        };
        assert!(client.build_request(&bad, &message).is_err());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
