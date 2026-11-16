//! 실행 설정. M0에서는 환경 변수로 받는다.

use anyhow::Context;

const DEFAULT_PORT: u16 = 7878;
const DEFAULT_WEB_ORIGIN: &str = "http://localhost:5173";

pub struct Config {
    pub port: u16,
    pub token: String,
    pub web_origin: String,
}

impl Config {
    /// - `AGENT_PORT`: 서버 포트 (기본 7878)
    /// - `AGENT_TOKEN`: 인증 토큰 (없으면 실행할 때마다 랜덤 생성)
    /// - `AGENT_WEB_ORIGIN`: 허용할 웹 UI Origin (기본 `http://localhost:5173`)
    pub fn from_env() -> anyhow::Result<Self> {
        let port = match std::env::var("AGENT_PORT") {
            Ok(value) => value.parse().context("AGENT_PORT must be a port number")?,
            Err(_) => DEFAULT_PORT,
        };
        let token = match std::env::var("AGENT_TOKEN") {
            Ok(value) if !value.is_empty() => value,
            _ => random_token()?,
        };
        let web_origin =
            std::env::var("AGENT_WEB_ORIGIN").unwrap_or_else(|_| DEFAULT_WEB_ORIGIN.to_owned());
        Ok(Self {
            port,
            token,
            web_origin,
        })
    }

    pub fn guard(&self) -> api::GuardConfig {
        api::GuardConfig {
            token: self.token.clone(),
            allowed_hosts: vec![
                format!("127.0.0.1:{}", self.port),
                format!("localhost:{}", self.port),
            ],
            allowed_origins: vec![self.web_origin.clone()],
        }
    }
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("failed to generate token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
