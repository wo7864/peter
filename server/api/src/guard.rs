//! 요청 검증: Host(DNS 리바인딩 방어), Origin(CSRF 방어), 토큰 인증.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

/// WebSocket은 브라우저에서 헤더를 지정할 수 없어서
/// `Sec-WebSocket-Protocol`에 `bearer.<토큰>`으로 실어 보낸다.
const WS_TOKEN_PREFIX: &str = "bearer.";

pub struct GuardConfig {
    pub token: String,
    /// 허용할 `Host` 헤더 값 (예: `127.0.0.1:7878`).
    pub allowed_hosts: Vec<String>,
    /// 허용할 `Origin` 헤더 값 (예: `http://localhost:5173`). Origin이 없는 요청(비브라우저)은 허용한다.
    pub allowed_origins: Vec<String>,
}

pub async fn check(
    State(config): State<Arc<GuardConfig>>,
    request: Request,
    next: Next,
) -> Response {
    match verify(&config, request.headers()) {
        Ok(()) => next.run(request).await,
        Err(rejection) => rejection.into_response(),
    }
}

/// 웹 UI가 주소에 토큰 없이 열렸을 때 토큰을 받아 가는 곳(`POST /api/token`).
/// 등록된 웹 주소의 `Origin`이 붙은 요청에만 준다. 다른 사이트의 페이지는 `Origin`을 바꿀 수 없다.
/// 브라우저는 같은 출처 GET에는 `Origin`을 붙이지 않아 POST로 받는다.
pub async fn issue_token(State(config): State<Arc<GuardConfig>>, request: Request) -> Response {
    match web_token(&config, request.headers()) {
        Ok(token) => Json(serde_json::json!({ "token": token })).into_response(),
        Err(rejection) => rejection.into_response(),
    }
}

fn web_token<'a>(config: &'a GuardConfig, headers: &HeaderMap) -> Result<&'a str, Rejection> {
    let host = header_str(headers, header::HOST.as_str()).ok_or(Rejection::BadHost)?;
    if !config.allowed_hosts.iter().any(|allowed| allowed == host) {
        return Err(Rejection::BadHost);
    }
    let origin = header_str(headers, header::ORIGIN.as_str()).ok_or(Rejection::BadOrigin)?;
    if !config
        .allowed_origins
        .iter()
        .any(|allowed| allowed == origin)
    {
        return Err(Rejection::BadOrigin);
    }
    Ok(&config.token)
}

#[derive(Debug, PartialEq, Eq)]
enum Rejection {
    BadHost,
    BadOrigin,
    Unauthorized,
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::BadHost => (StatusCode::FORBIDDEN, "host not allowed"),
            Self::BadOrigin => (StatusCode::FORBIDDEN, "origin not allowed"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "invalid or missing token"),
        };
        (status, message).into_response()
    }
}

fn verify(config: &GuardConfig, headers: &HeaderMap) -> Result<(), Rejection> {
    let host = header_str(headers, header::HOST.as_str()).ok_or(Rejection::BadHost)?;
    if !config.allowed_hosts.iter().any(|allowed| allowed == host) {
        return Err(Rejection::BadHost);
    }

    if let Some(origin) = header_str(headers, header::ORIGIN.as_str())
        && !config
            .allowed_origins
            .iter()
            .any(|allowed| allowed == origin)
    {
        return Err(Rejection::BadOrigin);
    }

    match presented_token(headers) {
        Some(token) if constant_time_eq(token.as_bytes(), config.token.as_bytes()) => Ok(()),
        _ => Err(Rejection::Unauthorized),
    }
}

fn presented_token(headers: &HeaderMap) -> Option<&str> {
    if let Some(token) = header_str(headers, header::AUTHORIZATION.as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
    {
        return Some(token);
    }
    header_str(headers, header::SEC_WEBSOCKET_PROTOCOL.as_str())?
        .split(',')
        .find_map(|protocol| protocol.trim().strip_prefix(WS_TOKEN_PREFIX))
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn config() -> GuardConfig {
        GuardConfig {
            token: "secret".into(),
            allowed_hosts: vec!["127.0.0.1:7878".into()],
            allowed_origins: vec!["http://localhost:5173".into()],
        }
    }

    fn headers(pairs: &[(header::HeaderName, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(name.clone(), HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn accepts_bearer_header() {
        let h = headers(&[
            (header::HOST, "127.0.0.1:7878"),
            (header::AUTHORIZATION, "Bearer secret"),
        ]);
        assert_eq!(verify(&config(), &h), Ok(()));
    }

    #[test]
    fn accepts_websocket_protocol_token() {
        let h = headers(&[
            (header::HOST, "127.0.0.1:7878"),
            (header::ORIGIN, "http://localhost:5173"),
            (header::SEC_WEBSOCKET_PROTOCOL, "agent.v1, bearer.secret"),
        ]);
        assert_eq!(verify(&config(), &h), Ok(()));
    }

    #[test]
    fn gives_the_token_only_to_the_web_origin() {
        let config = config();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "127.0.0.1:7878".parse().unwrap());
        // Origin이 없는 요청(브라우저가 아닌 것, 같은 출처 GET)에는 주지 않는다.
        assert_eq!(web_token(&config, &headers), Err(Rejection::BadOrigin));
        headers.insert(header::ORIGIN, "http://evil.example".parse().unwrap());
        assert_eq!(web_token(&config, &headers), Err(Rejection::BadOrigin));
        headers.insert(header::ORIGIN, "http://localhost:5173".parse().unwrap());
        assert_eq!(web_token(&config, &headers), Ok("secret"));
    }

    #[test]
    fn rejects_missing_or_wrong_token() {
        let missing = headers(&[(header::HOST, "127.0.0.1:7878")]);
        assert_eq!(verify(&config(), &missing), Err(Rejection::Unauthorized));

        let wrong = headers(&[
            (header::HOST, "127.0.0.1:7878"),
            (header::AUTHORIZATION, "Bearer secreT"),
        ]);
        assert_eq!(verify(&config(), &wrong), Err(Rejection::Unauthorized));
    }

    #[test]
    fn rejects_foreign_host() {
        let h = headers(&[
            (header::HOST, "evil.example:7878"),
            (header::AUTHORIZATION, "Bearer secret"),
        ]);
        assert_eq!(verify(&config(), &h), Err(Rejection::BadHost));
    }

    #[test]
    fn rejects_foreign_origin() {
        let h = headers(&[
            (header::HOST, "127.0.0.1:7878"),
            (header::ORIGIN, "https://evil.example"),
            (header::AUTHORIZATION, "Bearer secret"),
        ]);
        assert_eq!(verify(&config(), &h), Err(Rejection::BadOrigin));
    }
}
