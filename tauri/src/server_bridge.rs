//! Peter 서버 연결 및 내장 서버 생명주기 관리.
//! - 데스크톱: `PETER_SERVER_URL`이 있으면 외부 서버 연결, 없으면 로컬 포트를 프로브해 이미 실행 중인
//!   서버에 붙거나 내장 `server/app`을 in-process로 시작한다.
//! - 모바일: 내장 서버 없이 외부(원격) 서버 주소에 연결한다.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ServerConnection {
    pub url: String,
    pub token: Option<String>,
    pub mode: String,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop {
    use std::{sync::Arc, time::Duration};

    use app::{RunningServer, config::Config};
    use serde::Deserialize;
    use tokio::sync::{Mutex, OnceCell};

    use super::ServerConnection;

    const DEFAULT_LOCAL_PORT: u16 = 7878;
    const PROBE_TIMEOUT: Duration = Duration::from_millis(600);
    const TAURI_PROBE_ORIGIN: &str = "http://tauri.localhost";

    pub struct ServerManager {
        ready: OnceCell<ServerConnection>,
        embedded: Mutex<Option<RunningServer>>,
    }

    #[derive(Deserialize)]
    struct TokenResponse {
        token: String,
    }

    impl ServerManager {
        pub fn new() -> Arc<Self> {
            Arc::new(Self {
                ready: OnceCell::new(),
                embedded: Mutex::new(None),
            })
        }

        /// 서버 연결을 초기화하고 최종 연결 정보를 반환한다(최초 1회만 실행).
        pub async fn initialize(&self) -> ServerConnection {
            self.ready
                .get_or_init(|| async { self.resolve().await })
                .await
                .clone()
        }

        /// 현재 연결 상태 요약(트레이 메뉴 표시용).
        pub fn status_label(connection: &ServerConnection) -> String {
            let host = connection
                .url
                .strip_prefix("http://")
                .or_else(|| connection.url.strip_prefix("https://"))
                .unwrap_or(&connection.url);
            match connection.mode.as_str() {
                "embedded" => format!("내장 서버 실행 중 ({host})"),
                "attached" => format!("실행 중인 로컬 서버 연결 ({host})"),
                _ => format!("외부 서버 연결 ({host})"),
            }
        }

        /// 내장 서버를 실행 중이라면 graceful shutdown(`store.flush()` 포함)을 수행한다.
        pub async fn shutdown(&self) {
            let server = self.embedded.lock().await.take();
            if let Some(server) = server {
                tracing::info!("shutting down embedded Peter server");
                if let Err(error) = server.shutdown().await {
                    tracing::warn!(%error, "embedded Peter server shutdown error");
                }
            }
        }

        async fn resolve(&self) -> ServerConnection {
            if let Some(external_url) = env_non_empty("PETER_SERVER_URL") {
                let url = external_url.trim_end_matches('/').to_owned();
                let token = env_non_empty("AGENT_TOKEN");
                tracing::info!(%url, "using external Peter server (PETER_SERVER_URL)");
                return ServerConnection {
                    url,
                    token,
                    mode: "external".into(),
                };
            }

            let config = match Config::from_env() {
                Ok(config) => config,
                Err(error) => {
                    tracing::error!(%error, "failed to load Peter server config; falling back to external mode");
                    return ServerConnection {
                        url: format!("http://127.0.0.1:{DEFAULT_LOCAL_PORT}"),
                        token: None,
                        mode: "external".into(),
                    };
                }
            };

            let port = config.port;
            let local_url = format!("http://127.0.0.1:{port}");

            if let Some(token) = probe_existing_server(&local_url).await {
                tracing::info!(%local_url, "attached to already-running local Peter server");
                return ServerConnection {
                    url: local_url,
                    token: Some(token),
                    mode: "attached".into(),
                };
            }

            match app::start(config).await {
                Ok(running) => {
                    let url = running.base_url();
                    let token = running.token().to_owned();
                    *self.embedded.lock().await = Some(running);
                    tracing::info!(%url, "embedded Peter server started");
                    ServerConnection {
                        url,
                        token: Some(token),
                        mode: "embedded".into(),
                    }
                }
                Err(error) => {
                    tracing::error!(%error, %local_url, "failed to start embedded Peter server");
                    ServerConnection {
                        url: local_url,
                        token: None,
                        mode: "external".into(),
                    }
                }
            }
        }
    }

    async fn probe_existing_server(base_url: &str) -> Option<String> {
        let client = reqwest::Client::builder()
            .timeout(PROBE_TIMEOUT)
            .build()
            .ok()?;
        let response = client
            .post(format!("{base_url}/api/token"))
            .header(reqwest::header::ORIGIN, TAURI_PROBE_ORIGIN)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body: TokenResponse = response.json().await.ok()?;
        (!body.token.is_empty()).then_some(body.token)
    }

    fn env_non_empty(name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile {
    use std::sync::Arc;

    use super::ServerConnection;

    pub struct ServerManager;

    impl ServerManager {
        pub fn new() -> Arc<Self> {
            Arc::new(Self)
        }

        pub async fn initialize(&self) -> ServerConnection {
            let url = std::env::var("PETER_SERVER_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:7878".into());
            ServerConnection {
                url: url.trim_end_matches('/').to_owned(),
                token: None,
                mode: "external".into(),
            }
        }

        pub async fn shutdown(&self) {}
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::ServerManager;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::ServerManager;
