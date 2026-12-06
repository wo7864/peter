//! 빌드된 웹 UI(`web/dist`) 정적 서빙. `tailscale serve` 뒤에서 아이폰 PWA가 UI·API·WS를 한 주소로 쓰게 한다.
//! 정적 파일은 비밀이 없어 토큰 검사를 받지 않는다.

use std::{path::PathBuf, sync::Arc};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use tower::ServiceExt as _;
use tower_http::services::ServeDir;

pub struct WebDist {
    root: PathBuf,
}

impl WebDist {
    pub fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self { root })
    }
}

/// API 경로가 아닌 요청을 정적 파일로 답한다. 없는 경로는 확장자가 없으면 `index.html`(해시 라우팅 SPA).
pub async fn serve(State(dist): State<Arc<WebDist>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    if is_api_path(&path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let response = serve_path(&dist, request).await;
    if response.status() == StatusCode::NOT_FOUND && !has_extension(&path) {
        let index = Request::builder()
            .uri(Uri::from_static("/index.html"))
            .body(Body::empty())
            .unwrap_or_default();
        return with_cache(serve_path(&dist, index).await, "/index.html");
    }
    with_cache(response, &path)
}

async fn serve_path(dist: &WebDist, request: Request) -> Response {
    match ServeDir::new(&dist.root).oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(error) => match error {},
    }
}

fn is_api_path(path: &str) -> bool {
    ["/api", "/ws", "/mcp"]
        .iter()
        .any(|prefix| path == *prefix || path.starts_with(&format!("{prefix}/")))
}

fn has_extension(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'))
}

/// 해시 파일명(`/assets/*`)은 오래 캐시하고, 나머지(`index.html`, `sw.js`, manifest)는 매번 확인한다.
fn with_cache(mut response: Response, path: &str) -> Response {
    if !response.status().is_success() {
        return response;
    }
    let value = if path.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_paths() {
        assert!(is_api_path("/api/token"));
        assert!(is_api_path("/ws/calendar"));
        assert!(is_api_path("/mcp"));
        assert!(!is_api_path("/apis.html"));
        assert!(!is_api_path("/"));
        assert!(has_extension("/assets/index-abc.js"));
        assert!(!has_extension("/calendar"));
    }
}
