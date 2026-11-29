//! 실행 설정. 지금은 환경 변수로 받는다.

use std::{path::PathBuf, str::FromStr};

use anyhow::{Context, bail};
use codex::CodexConfig;
use gmail::GmailConfig;
use llm::anthropic::AnthropicConfig;

const DEFAULT_PORT: u16 = 7878;
const DEFAULT_WEB_ORIGIN: &str = "http://localhost:5173";
const DEFAULT_MAX_TOKENS: u32 = 64_000;
const DEFAULT_MAX_ITERATIONS: u32 = 100;
const DEFAULT_TOOLSETS: &str = "agent,android,rankingdak";
/// 저장소의 `playbooks/` 폴더(개발 실행 기준).
const DEFAULT_PLAYBOOKS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../playbooks");

pub struct Config {
    pub port: u16,
    pub token: String,
    pub web_origin: String,
    pub max_iterations: u32,
    /// 켤 툴셋 id 목록.
    pub toolsets: Vec<String>,
    /// 플레이북 폴더.
    pub playbooks: PathBuf,
    /// 세션 DB(SQLite) 파일.
    pub db: PathBuf,
    /// Gmail OAuth 설정. 세 값이 모두 있을 때만 있다.
    pub gmail: Option<GmailConfig>,
    pub backend: Backend,
}

/// 에이전트 루프를 누가 돌리는지.
pub enum Backend {
    /// Codex app-server가 루프를 돌리고, 도구는 우리가 실행한다.
    Codex(CodexConfig),
    /// 우리 루프가 Anthropic Messages API를 호출한다.
    Anthropic(AnthropicConfig),
}

impl Config {
    /// - `AGENT_PORT`: 서버 포트 (기본 7878)
    /// - `AGENT_TOKEN`: 인증 토큰 (없으면 실행할 때마다 랜덤 생성)
    /// - `AGENT_WEB_ORIGIN`: 허용할 웹 UI Origin (기본 `http://localhost:5173`)
    /// - `AGENT_MAX_ITERATIONS`: 우리 루프의 한 턴 최대 모델 호출 횟수 (기본 100)
    /// - `AGENT_TOOLSETS`: 켤 툴셋, 쉼표로 구분 (기본 `agent,android,rankingdak`)
    /// - `AGENT_PLAYBOOKS`: 플레이북 폴더 (기본: 저장소의 `playbooks/`)
    /// - `AGENT_DB`: 세션 DB 파일 (기본 `~/.agent/agent.db`)
    /// - `AGENT_BACKEND`: `codex` | `anthropic` (기본 `codex`)
    /// - `AGENT_MODEL`: 모델 ID (기본: codex `gpt-6.1-terra`, anthropic `claude-opus-5-5`)
    /// - `AGENT_EFFORT`: 추론 강도 (기본: codex `medium`, anthropic `high`)
    /// - `CODEX_BIN`: codex 실행 파일 (기본 `codex`)
    /// - `AGENT_CODEX_HOME`: 에이전트 전용 CODEX_HOME (기본 `~/.agent/codex-home`)
    /// - `ANTHROPIC_API_KEY`: Anthropic API 키
    /// - `GMAIL_CLIENT_ID`, `GMAIL_CLIENT_SECRET`, `GMAIL_REFRESH_TOKEN`: `gmail` 툴셋의 OAuth 값
    pub fn from_env() -> anyhow::Result<Self> {
        let token = match env("AGENT_TOKEN") {
            Some(value) => value,
            None => random_token()?,
        };
        Ok(Self {
            port: parse_env("AGENT_PORT", DEFAULT_PORT)?,
            token,
            web_origin: env("AGENT_WEB_ORIGIN").unwrap_or_else(|| DEFAULT_WEB_ORIGIN.to_owned()),
            max_iterations: parse_env("AGENT_MAX_ITERATIONS", DEFAULT_MAX_ITERATIONS)?,
            playbooks: env("AGENT_PLAYBOOKS")
                .map_or_else(|| PathBuf::from(DEFAULT_PLAYBOOKS), PathBuf::from),
            toolsets: env("AGENT_TOOLSETS")
                .unwrap_or_else(|| DEFAULT_TOOLSETS.to_owned())
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect(),
            db: match env("AGENT_DB") {
                Some(path) => PathBuf::from(path),
                None => agent_home()?.join("agent.db"),
            },
            gmail: gmail_from_env()?,
            backend: backend_from_env()?,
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

/// 셋 다 없으면 `None`, 일부만 있으면 오류다.
fn gmail_from_env() -> anyhow::Result<Option<GmailConfig>> {
    match (
        env("GMAIL_CLIENT_ID"),
        env("GMAIL_CLIENT_SECRET"),
        env("GMAIL_REFRESH_TOKEN"),
    ) {
        (Some(client_id), Some(client_secret), Some(refresh_token)) => Ok(Some(GmailConfig {
            client_id,
            client_secret,
            refresh_token,
            api_base: GmailConfig::DEFAULT_API_BASE.to_owned(),
            token_url: GmailConfig::DEFAULT_TOKEN_URL.to_owned(),
        })),
        (None, None, None) => Ok(None),
        _ => bail!("set all of GMAIL_CLIENT_ID, GMAIL_CLIENT_SECRET and GMAIL_REFRESH_TOKEN"),
    }
}

fn backend_from_env() -> anyhow::Result<Backend> {
    let model = env("AGENT_MODEL");
    let effort = env("AGENT_EFFORT");
    match env("AGENT_BACKEND").as_deref().unwrap_or("codex") {
        "codex" => Ok(Backend::Codex(CodexConfig {
            program: env("CODEX_BIN").map_or_else(|| PathBuf::from("codex"), PathBuf::from),
            home: match env("AGENT_CODEX_HOME") {
                Some(home) => PathBuf::from(home),
                None => agent_home()?.join("codex-home"),
            },
            model: model.unwrap_or_else(|| CodexConfig::DEFAULT_MODEL.to_owned()),
            effort: effort.unwrap_or_else(|| "medium".to_owned()),
        })),
        "anthropic" => Ok(Backend::Anthropic(AnthropicConfig {
            api_key: env("ANTHROPIC_API_KEY"),
            base_url: AnthropicConfig::DEFAULT_BASE_URL.to_owned(),
            model: model.unwrap_or_else(|| AnthropicConfig::DEFAULT_MODEL.to_owned()),
            effort: effort.unwrap_or_else(|| "high".to_owned()),
            max_tokens: DEFAULT_MAX_TOKENS,
        })),
        other => bail!("AGENT_BACKEND must be `codex` or `anthropic`, got `{other}`"),
    }
}

/// 에이전트 데이터 폴더 `~/.agent`. 전용 CODEX_HOME(사용자의 `~/.codex`와 분리)과 세션 DB를 둔다.
/// Windows에서 `AppData`는 패키지 앱마다 가상화되어 다르게 보일 수 있어서 쓰지 않는다.
fn agent_home() -> anyhow::Result<PathBuf> {
    let home = env("USERPROFILE")
        .or_else(|| env("HOME"))
        .context("cannot find the home directory; set AGENT_CODEX_HOME and AGENT_DB")?;
    Ok(PathBuf::from(home).join(".agent"))
}

/// 설정되어 있고 비어 있지 않은 환경 변수 값.
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn parse_env<T: FromStr>(name: &str, default: T) -> anyhow::Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    match env(name) {
        Some(value) => value
            .parse()
            .with_context(|| format!("{name} has an invalid value: {value}")),
        None => Ok(default),
    }
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("failed to generate token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
