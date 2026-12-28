//! 실행 설정. 지금은 환경 변수로 받는다.

use std::{collections::HashMap, path::PathBuf, str::FromStr, sync::OnceLock};

use anyhow::{Context, bail};
use cli_agents::{
    ClaudeConfig, CodexConfig, GeminiConfig, Route, account_lists_model, resolve_default_model,
};
use device_browser::BrowserConfig;
use device_windows::InputMode;
use gmail::GmailConfig;
use google_calendar::GoogleCalendarConfig;
use google_oauth::Credentials;

const DEFAULT_PORT: u16 = 7878;
const DEFAULT_WEB_ORIGIN: &str = "http://localhost:5173";
/// 기본으로 함께 허용할 개발/Tauri WebView Origin 목록.
const DEFAULT_EXTRA_ORIGINS: &[&str] = &[
    "http://127.0.0.1:5173",
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
];
const DEFAULT_MAX_THREADS: usize = 3;
const DEFAULT_THREAD_IDLE_MINUTES: u64 = 20;
/// 기본으로 켜는 툴셋. Gmail 인증값이 있으면 `gmail`도 자동으로 더한다.
/// 필요할 때만 `AGENT_TOOLSETS`로 일부만 고르거나 `debug`를 켠다.
const DEFAULT_TOOLSETS: &str =
    "agent,android,windows,browser,playbook,rankingdak,inflation_rpg,calendar,dynamic_tools";
/// 저장소의 `playbooks/` 폴더(개발 실행 기준).
const DEFAULT_PLAYBOOKS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../playbooks");
/// 저장소 루트의 `.env`(개발 실행 기준, git에 올리지 않는다).
const DEFAULT_ENV_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env");
/// 저장소의 웹 빌드 결과(`npm run build`).
const REPO_WEB_DIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/dist");

pub struct Config {
    pub port: u16,
    pub token: String,
    pub web_origin: String,
    /// `guard`와 CORS가 허용할 전체 Origin 목록.
    pub web_origins: Vec<String>,
    /// 프로젝트 스레드를 동시에 몇 개까지 돌릴지. 넘으면 대기열에 둔다.
    pub max_threads: usize,
    /// 프로젝트 스레드가 이만큼(분) 아무 진행이 없으면 멈춘 것으로 보고 취소한다. 0이면 감시하지 않는다.
    pub thread_idle_minutes: u64,
    /// 켤 툴셋 id 목록.
    pub toolsets: Vec<String>,
    /// 플레이북 폴더.
    pub playbooks: PathBuf,
    /// 세션 DB(SQLite) 파일.
    pub db: PathBuf,
    /// 동적 스크립트 도구 디렉터리(`~/.agent/tools`).
    pub tools_dir: PathBuf,
    /// 셀프힐링 상태·번들·보고서 디렉터리(`~/.agent/self-heal`).
    pub self_heal_dir: PathBuf,
    /// 셀프힐링 Watchdog 활성화 여부(기본 true).
    pub self_heal_enabled: bool,
    /// Tier 3 Rust 자동 수정 활성화 여부(기본 true).
    pub self_heal_rust: bool,
    /// git 저장소 루트(Tier 3 워크트리 생성용).
    pub repo_root: PathBuf,
    /// Gmail OAuth 설정. `GOOGLE_*`가 있으면 그 값을, 없으면 `GMAIL_*` 값을 쓴다.
    pub gmail: Option<GmailConfig>,
    /// Google 캘린더 동기화 OAuth 설정. `GOOGLE_*` 세 값이 모두 있을 때만 있다(없으면 로컬 캘린더만).
    pub google: Option<GoogleCalendarConfig>,
    /// 게임존 세션(Inflation RPG)을 돌리는 agy. `AGENT_BACKEND`·라우터 역할 설정과 상관없다.
    pub game: GeminiConfig,
    /// 사용자의 시간대. 현재 시각 줄과 캘린더 계산에 쓴다.
    pub time_zone: chrono_tz::Tz,
    /// 내장 브라우저(`browser` 툴셋) 실행 설정.
    pub browser: BrowserConfig,
    pub backend: Backend,
    /// Windows 툴셋의 입력 방식.
    pub windows_input: InputMode,
    /// 원격 접속(Tailscale)·PWA 설정.
    pub remote: RemoteConfig,
    /// Langfuse 추적. 키가 없으면 `None`(추적하지 않는다).
    pub langfuse: Option<langfuse::LangfuseConfig>,
    /// 추적에 프롬프트·답·청크 본문까지 보낼지(기본: 길이·id·점수·토큰·지연만).
    pub trace_content: agent::trace::ContentMode,
    /// 프로젝트 검색 임베딩 모델 폴더. `None`이면 임베딩 없이 BM25만 쓴다.
    pub embed_cache: Option<PathBuf>,
}

/// 아이폰 PWA가 `tailscale serve`로 접속하고 Web Push 알림을 받는 데 필요한 설정.
#[derive(Debug, Clone)]
pub struct RemoteConfig {
    /// Tailnet 주소(예: `my-pc.tail1234.ts.net`). 없으면 `tailscale status`로 찾는다.
    pub public_host: Option<String>,
    /// 접속을 허용할 Tailscale 로그인. 비어 있으면 이 PC의 Tailscale 로그인 계정만 허용한다.
    pub tailscale_users: Vec<String>,
    /// 서빙할 웹 빌드 폴더. 찾지 못하면 정적 서빙을 끈다.
    pub web_dist: Option<PathBuf>,
    /// VAPID 키 파일.
    pub vapid_file: PathBuf,
    /// VAPID 연락처(`mailto:` 또는 `https:`). 없으면 `https://<Tailnet 주소>`.
    pub vapid_subject: Option<String>,
}

/// 에이전트 루프를 누가 돌리는지.
pub enum Backend {
    /// Codex CLI(`codex exec`)가 루프를 돌리고, 도구는 MCP 다리로 우리가 실행한다.
    Codex(CodexConfig),
    /// Claude Code CLI가 루프를 돌리고, 도구는 MCP 다리로 우리가 실행한다.
    Claude(ClaudeConfig),
    /// Antigravity CLI(Gemini 모델)가 루프를 돌리고, 도구는 MCP 다리로 우리가 실행한다.
    Gemini(GeminiConfig),
    /// 메시지마다 생각·계획은 `think` 역할로, 코딩·가벼운 일은 `code` 역할로 보낸다.
    Router {
        think: Role,
        code: Role,
        /// 규칙에 걸리지 않은 메시지를 보낼 곳.
        default: Route,
        /// 앱에서 역할마다 고를 수 있는 모델. `think`·`code`도 들어 있다.
        options: Vec<Role>,
    },
}

/// 라우터의 역할 하나를 맡는 CLI와 모델.
pub enum Role {
    Claude(ClaudeConfig),
    Gemini(GeminiConfig),
    Codex(CodexConfig),
}

impl Role {
    /// `claude:claude-opus-5-5`처럼 CLI와 모델을 합친 값. 저장·API에서 역할의 모델을 가리킨다.
    pub fn id(&self) -> String {
        match self {
            Self::Claude(config) => format!("claude:{}", config.model),
            Self::Gemini(config) => format!("gemini:{}", config.model),
            Self::Codex(config) => format!("codex:{}", config.model),
        }
    }

    /// 선택 화면에 보일 이름.
    pub fn label(&self) -> String {
        let model = match self {
            Self::Claude(config) => &config.model,
            Self::Gemini(config) => &config.model,
            Self::Codex(config) => &config.model,
        };
        match model.as_str() {
            "claude-opus-5-5" => "Claude Opus 5.5".into(),
            "claude-sonnet-5-5" => "Claude Sonnet 5.5".into(),
            "gemini-4-neon-medium" => "Gemini Neon".into(),
            "gemini-4-hydrogen-medium" => "Gemini Hydrogen".into(),
            "gpt-6-luna" => "Codex GPT-6 Luna".into(),
            "gpt-5.6-luna" => "Codex GPT-5.6 Luna".into(),
            "gpt-6.2-sol" => self.paid_label("Codex GPT-6.2 Sol"),
            "gpt-6.2-astra" => self.paid_label("Codex GPT-6.2 Astra"),
            "gpt-6.3-astra" => self.paid_label("Codex GPT-6.3 Astra"),
            other => other.to_owned(),
        }
    }

    /// 유료 요금제 모델은 계정의 모델 목록에 없으면 이름에 표시한다.
    fn paid_label(&self, name: &str) -> String {
        match self {
            Self::Codex(config) if !account_lists_model(&config.home, &config.model) => {
                format!("{name} (유료 플랜)")
            }
            _ => name.to_owned(),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Claude(_) => "claude",
            Self::Gemini(_) => "gemini",
            Self::Codex(_) => "codex",
        }
    }

    pub(crate) fn copy(&self) -> Self {
        match self {
            Self::Claude(config) => Self::Claude(config.clone()),
            Self::Gemini(config) => Self::Gemini(config.clone()),
            Self::Codex(config) => Self::Codex(config.clone()),
        }
    }
}

impl Config {
    /// - `AGENT_PORT`: 서버 포트 (기본 7878)
    /// - `AGENT_TOKEN`: 인증 토큰 (없으면 실행할 때마다 랜덤 생성)
    /// - `AGENT_WEB_ORIGIN`: 허용할 웹 UI Origin (기본 `http://localhost:5173`)
    /// - `AGENT_MAX_THREADS`: 프로젝트 스레드 동시 실행 수 (기본 3, 넘으면 대기열)
    /// - `AGENT_THREAD_IDLE_MINUTES`: 진행 없는 스레드를 멈춘 것으로 보고 취소할 시간 (기본 20분, 0이면 끔)
    /// - `AGENT_TOOLSETS`: 켤 툴셋, 쉼표로 구분 (기본: `agent,android,windows,playbook,rankingdak,inflation_rpg`, Gmail 인증값이 있으면 `gmail` 포함)
    /// - `AGENT_PLAYBOOKS`: 플레이북 폴더 (기본: 저장소의 `playbooks/`)
    /// - `AGENT_DB`: 세션 DB 파일 (기본 `~/.agent/agent.db`)
    /// - `AGENT_PUBLIC_HOST`: `tailscale serve` 주소(기본: `tailscale status`에서 찾음)
    /// - `AGENT_TAILSCALE_USERS`: 원격 접속을 허용할 Tailscale 로그인(쉼표 구분, 기본: 이 PC의 로그인 계정)
    /// - `AGENT_WEB_DIST`: 서빙할 웹 빌드 폴더 (기본: 저장소 `web/dist`, 없으면 `~/.agent/web`)
    /// - `AGENT_VAPID_FILE`: Web Push VAPID 키 파일 (기본 `~/.agent/vapid.json`)
    /// - `AGENT_VAPID_SUBJECT`: VAPID 연락처 (기본 `https://<Tailnet 주소>`)
    /// - `AGENT_WINDOWS_INPUT`: Windows 입력 방식 `auto` | `background` | `foreground` (기본 `auto`)
    /// - `AGENT_CHROME`: 내장 브라우저 실행 파일 (기본: Chrome 기본 설치 경로 → Edge)
    /// - `AGENT_BROWSER_PROFILE`: 내장 브라우저 프로필 폴더 (기본 `~/.agent/browser-profile`). 서버를 둘 띄울 때 나눈다.
    /// - `AGENT_BROWSER_HEADLESS`: 데스크톱 앱이 꺼져 있을 때 띄우는 Chrome을 창 없이 띄운다 (기본 `true`). `false`면 실제 Chrome 창
    /// - `AGENT_BROWSER_WEBVIEW`: 데스크톱 앱 안 브라우저의 프로필 폴더 (기본 `~/.agent/browser-webview`)
    /// - `AGENT_BACKEND`: `router` | `claude` | `gemini` | `codex` (기본 `router`)
    ///   `claude`·`gemini`는 각 CLI가 루프를 돈다. `router`는 메시지마다 생각 역할과 코딩 역할 중 하나를 고른다
    ///   (생각·계획은 `think`, 코딩·가벼운 일은 `code`. 메시지 앞에 `/think`·`/code`로 직접 고를 수 있다).
    /// - `AGENT_ROUTER_THINK`, `AGENT_ROUTER_CODE`: 라우터 역할을 맡을 CLI와 모델 `claude[:모델]` | `gemini[:모델]`
    ///   (기본 `claude`, `gemini`. 예: `gemini:gemini-4-neon-medium`)
    /// - `CLAUDE_BIN`: claude 실행 파일 (기본: PATH, npm 설치 폴더 순서로 찾음)
    /// - `AGENT_CLAUDE_MODEL`, `AGENT_CLAUDE_EFFORT`: Claude CLI 모델·추론 강도 (기본 `claude-opus-5-5`, `high`)
    /// - `AGENT_CLAUDE_WORK_DIR`: Claude CLI 시스템 프롬프트·MCP 설정 폴더 (기본 `~/.agent/claude-cli`). 서버를 둘 띄울 때 나눈다.
    /// - `AGENT_GEMINI_BIN`: Antigravity CLI(`agy`) 실행 파일 (기본: PATH, `%LOCALAPPDATA%\agy\bin` 순서로 찾음)
    /// - `AGENT_GEMINI_MODEL`: Gemini 모델 (기본 `gemini-4-hydrogen-medium`, 목록은 `agy models`)
    /// - `AGENT_GAME_MODEL`: 게임존 세션의 Gemini 모델 (기본 `gemini-4-hydrogen-medium`)
    /// - `AGENT_ROUTER_DEFAULT`: 라우터가 규칙에 걸리지 않은 메시지를 보낼 역할 `code` | `think` (기본 `code`)
    /// - `AGENT_RESUME_INTERRUPTED`: 서버가 꺼지며 끊긴 30분 안의 턴을 시작할 때 이어서 할지 (기본 켜짐, `0`이면 끔)
    /// - `AGENT_CLI_IDLE_TIMEOUT_SECS`, `AGENT_CLI_RETRIES`: CLI가 출력 없이 멈춘 것으로 볼 초(기본 900), 일시적 실패 뒤 재시도 횟수(기본 1)
    /// - `AGENT_MODEL`: 모델 ID (codex 기본 `gpt-6-luna`, claude 기본 `claude-opus-5-5`)
    /// - `AGENT_EFFORT`: 추론 강도 (기본: codex `medium`, claude `high`)
    /// - `CODEX_BIN`: codex 실행 파일 (기본: PATH, 설치된 Codex 앱 순서로 찾음)
    /// - `AGENT_CODEX_HOME`: 에이전트 전용 CODEX_HOME (기본 `~/.agent/codex-home`)
    /// - `GMAIL_CLIENT_ID`, `GMAIL_CLIENT_SECRET`, `GMAIL_REFRESH_TOKEN`: `gmail` 툴셋의 OAuth 값
    /// - `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, `GOOGLE_REFRESH_TOKEN`: Gmail과 같은 OAuth 클라이언트로
    ///   `gmail.modify`와 `calendar` 범위를 함께 승인해 받은 값. 있으면 Gmail도 이 값을 쓰고 캘린더 동기화를 켠다
    /// - `AGENT_TIMEZONE`: 사용자의 IANA 시간대 (기본: 이 PC의 시간대)
    /// - `AGENT_EMBED`: 프로젝트 검색 임베딩 `local`(fastembed `multilingual-e5-small`, 기본) | `off`(BM25만)
    /// - `AGENT_EMBED_CACHE`: 임베딩 모델 폴더 (기본 `~/.agent/models`). 처음 쓸 때 약 470MB를 내려받는다
    /// - `LANGFUSE_PUBLIC_KEY`, `LANGFUSE_SECRET_KEY`, `LANGFUSE_BASE_URL`(기본 `https://cloud.langfuse.com`):
    ///   둘 다 있으면 모델 호출·도구·메모리 검색을 Langfuse로 보낸다
    /// - `LANGFUSE_CAPTURE_CONTENT`: `true`면 프롬프트·답 본문(비밀값 가림)도 보낸다, `hash`면 본문 대신
    ///   해시·글자 수만 (기본 `false`)
    ///
    /// 저장소 루트의 `.env`(`AGENT_ENV_FILE`로 바꿀 수 있다)에 같은 이름으로 적어 둘 수도 있다.
    /// 환경 변수가 있으면 그쪽이 우선이다.
    pub fn from_env() -> anyhow::Result<Self> {
        load_env_file()?;
        let token = match env("AGENT_TOKEN") {
            Some(value) => value,
            None => random_token()?,
        };
        let google = google_from_env()?;
        let gmail = match &google {
            Some(google) => Some(GmailConfig {
                credentials: google.credentials.clone(),
                api_base: GmailConfig::DEFAULT_API_BASE.to_owned(),
            }),
            None => gmail_from_env()?,
        };
        let default_toolsets = match gmail {
            Some(_) => format!("{DEFAULT_TOOLSETS},gmail"),
            None => DEFAULT_TOOLSETS.to_owned(),
        };
        let web_origin = env("AGENT_WEB_ORIGIN").unwrap_or_else(|| DEFAULT_WEB_ORIGIN.to_owned());
        let web_origins = parse_web_origins(&web_origin, env("AGENT_WEB_ORIGINS").as_deref());
        Ok(Self {
            port: parse_env("AGENT_PORT", DEFAULT_PORT)?,
            token,
            web_origin,
            web_origins,
            max_threads: parse_env("AGENT_MAX_THREADS", DEFAULT_MAX_THREADS)?,
            thread_idle_minutes: parse_env(
                "AGENT_THREAD_IDLE_MINUTES",
                DEFAULT_THREAD_IDLE_MINUTES,
            )?,
            playbooks: env("AGENT_PLAYBOOKS")
                .map_or_else(|| PathBuf::from(DEFAULT_PLAYBOOKS), PathBuf::from),
            toolsets: env("AGENT_TOOLSETS")
                .unwrap_or(default_toolsets)
                .split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect(),
            db: match env("AGENT_DB") {
                Some(path) => PathBuf::from(path),
                None => agent_home()?.join("agent.db"),
            },
            tools_dir: match env("AGENT_TOOLS_DIR") {
                Some(path) => PathBuf::from(path),
                None => agent_home()?.join("tools"),
            },
            self_heal_dir: match env("AGENT_SELF_HEAL_DIR") {
                Some(path) => PathBuf::from(path),
                None => agent_home()?.join("self-heal"),
            },
            self_heal_enabled: parse_env("AGENT_SELF_HEAL", true)?,
            self_heal_rust: parse_env("AGENT_SELF_HEAL_RUST", true)?,
            repo_root: env("AGENT_REPO_ROOT").map_or_else(
                || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")),
                PathBuf::from,
            ),
            gmail,
            google,
            time_zone: time_zone_from_env()?,
            browser: browser_from_env()?,
            backend: backend_from_env()?,
            game: gemini_from_env(Some(
                env("AGENT_GAME_MODEL").unwrap_or_else(|| GeminiConfig::DEFAULT_MODEL.to_owned()),
            ))?,
            remote: remote_from_env()?,
            embed_cache: embed_from_env()?,
            windows_input: match env("AGENT_WINDOWS_INPUT") {
                Some(value) => value
                    .parse()
                    .map_err(|error: String| anyhow::anyhow!("AGENT_WINDOWS_INPUT: {error}"))?,
                None => InputMode::default(),
            },
            langfuse: langfuse_from_env(),
            trace_content: trace_content_from_env()?,
        })
    }

    pub fn guard(&self) -> api::GuardConfig {
        api::GuardConfig {
            token: self.token.clone(),
            allowed_hosts: vec![
                format!("127.0.0.1:{}", self.port),
                format!("localhost:{}", self.port),
            ],
            allowed_origins: self.web_origins.clone(),
            tailnet: api::TailnetSlot::default(),
        }
    }
}

/// `AGENT_EMBED`: `local`(기본) | `off`. `AGENT_EMBED_CACHE`: 모델 폴더(기본 `~/.agent/models`).
fn embed_from_env() -> anyhow::Result<Option<PathBuf>> {
    Ok(match env("AGENT_EMBED").as_deref().unwrap_or("local") {
        "local" => Some(match env("AGENT_EMBED_CACHE") {
            Some(path) => PathBuf::from(path),
            None => agent_home()?.join("models"),
        }),
        "off" => None,
        other => anyhow::bail!("AGENT_EMBED must be `local` or `off`, got `{other}`"),
    })
}

/// 공개키·비밀키가 모두 있을 때만 켠다.
fn trace_content_from_env() -> anyhow::Result<agent::trace::ContentMode> {
    use agent::trace::ContentMode;
    Ok(match env("LANGFUSE_CAPTURE_CONTENT").as_deref() {
        None | Some("false") => ContentMode::Off,
        Some("hash") => ContentMode::Hash,
        Some("true") => ContentMode::Full,
        Some(other) => {
            anyhow::bail!("LANGFUSE_CAPTURE_CONTENT must be true, hash or false: {other}")
        }
    })
}

fn langfuse_from_env() -> Option<langfuse::LangfuseConfig> {
    Some(langfuse::LangfuseConfig {
        public_key: env("LANGFUSE_PUBLIC_KEY")?,
        secret_key: env("LANGFUSE_SECRET_KEY")?,
        base_url: env("LANGFUSE_BASE_URL")
            .unwrap_or_else(|| "https://cloud.langfuse.com".to_owned()),
    })
}

fn remote_from_env() -> anyhow::Result<RemoteConfig> {
    let web_dist = match env("AGENT_WEB_DIST") {
        Some(path) => Some(PathBuf::from(path)),
        None => {
            let mut candidates = vec![PathBuf::from(REPO_WEB_DIST)];
            if let Ok(home) = agent_home() {
                candidates.push(home.join("web"));
            }
            candidates
                .into_iter()
                .find(|dir| dir.join("index.html").is_file())
        }
    };
    Ok(RemoteConfig {
        public_host: env("AGENT_PUBLIC_HOST")
            .map(|host| host.trim().trim_end_matches('.').to_ascii_lowercase()),
        tailscale_users: split_list(env("AGENT_TAILSCALE_USERS").as_deref()),
        web_dist,
        vapid_file: match env("AGENT_VAPID_FILE") {
            Some(path) => PathBuf::from(path),
            None => agent_home()?.join("vapid.json"),
        },
        vapid_subject: env("AGENT_VAPID_SUBJECT"),
    })
}

fn split_list(text: Option<&str>) -> Vec<String> {
    text.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_web_origins(primary: &str, configured: Option<&str>) -> Vec<String> {
    let mut origins = Vec::new();
    let push_unique = |list: &mut Vec<String>, value: &str| {
        let trimmed = value.trim();
        if !trimmed.is_empty() && !list.iter().any(|existing| existing == trimmed) {
            list.push(trimmed.to_owned());
        }
    };
    if let Some(raw) = configured {
        for item in raw.split(',') {
            push_unique(&mut origins, item);
        }
        if origins.is_empty() {
            push_unique(&mut origins, primary);
        }
        return origins;
    }
    push_unique(&mut origins, primary);
    for extra in DEFAULT_EXTRA_ORIGINS {
        push_unique(&mut origins, extra);
    }
    origins
}

/// 셋 다 없으면 `None`, 일부만 있으면 오류다.
fn gmail_from_env() -> anyhow::Result<Option<GmailConfig>> {
    match (
        env("GMAIL_CLIENT_ID"),
        env("GMAIL_CLIENT_SECRET"),
        env("GMAIL_REFRESH_TOKEN"),
    ) {
        (Some(client_id), Some(client_secret), Some(refresh_token)) => Ok(Some(GmailConfig {
            credentials: Credentials::new(client_id, client_secret, refresh_token),
            api_base: GmailConfig::DEFAULT_API_BASE.to_owned(),
        })),
        (None, None, None) => Ok(None),
        _ => bail!("set all of GMAIL_CLIENT_ID, GMAIL_CLIENT_SECRET and GMAIL_REFRESH_TOKEN"),
    }
}

/// 셋 다 없으면 `None`, 일부만 있으면 오류다.
fn google_from_env() -> anyhow::Result<Option<GoogleCalendarConfig>> {
    match (
        env("GOOGLE_CLIENT_ID"),
        env("GOOGLE_CLIENT_SECRET"),
        env("GOOGLE_REFRESH_TOKEN"),
    ) {
        (Some(client_id), Some(client_secret), Some(refresh_token)) => {
            Ok(Some(GoogleCalendarConfig {
                credentials: Credentials::new(client_id, client_secret, refresh_token),
                api_base: GoogleCalendarConfig::DEFAULT_API_BASE.to_owned(),
            }))
        }
        (None, None, None) => Ok(None),
        _ => bail!("set all of GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET and GOOGLE_REFRESH_TOKEN"),
    }
}

/// `AGENT_TIMEZONE`, 없으면 이 PC의 시간대, 그것도 모르면 UTC.
fn time_zone_from_env() -> anyhow::Result<chrono_tz::Tz> {
    if let Some(name) = env("AGENT_TIMEZONE") {
        return name.parse().map_err(|_| {
            anyhow::anyhow!("AGENT_TIMEZONE `{name}` is not an IANA time zone such as Asia/Seoul")
        });
    }
    match iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| name.parse().ok())
    {
        Some(zone) => Ok(zone),
        None => {
            tracing::warn!("cannot detect the local time zone; using UTC (set AGENT_TIMEZONE)");
            Ok(chrono_tz::UTC)
        }
    }
}

fn backend_from_env() -> anyhow::Result<Backend> {
    let model = env("AGENT_MODEL");
    let effort = env("AGENT_EFFORT");
    match env("AGENT_BACKEND").as_deref().unwrap_or("router") {
        "codex" => Ok(Backend::Codex(codex_from_env(
            model,
            effort,
            codex_program(),
        )?)),
        "claude" => Ok(Backend::Claude(claude_from_env(model, effort)?)),
        "gemini" | "agy" => Ok(Backend::Gemini(gemini_from_env(model)?)),
        "router" => {
            let default = env("AGENT_ROUTER_DEFAULT").unwrap_or_else(|| "code".to_owned());
            let think = role_from_env("AGENT_ROUTER_THINK", "claude")?;
            let code = role_from_env("AGENT_ROUTER_CODE", "gemini")?;
            // codex를 찾는 데는 PowerShell을 띄울 수 있어 한 번만 찾는다.
            let codex = codex_program();
            let mut options = vec![
                Role::Claude(claude_from_env(Some("claude-opus-5-5".into()), None)?),
                Role::Claude(claude_from_env(Some("claude-sonnet-5-5".into()), None)?),
                Role::Gemini(gemini_from_env(Some("gemini-4-neon-medium".into()))?),
                Role::Gemini(gemini_from_env(Some("gemini-4-hydrogen-medium".into()))?),
                Role::Codex(codex_from_env(
                    Some("gpt-6-luna".into()),
                    None,
                    codex.clone(),
                )?),
                Role::Codex(codex_from_env(
                    Some("gpt-5.6-luna".into()),
                    None,
                    codex.clone(),
                )?),
                Role::Codex(codex_from_env(
                    Some("gpt-6.2-sol".into()),
                    None,
                    codex.clone(),
                )?),
                Role::Codex(codex_from_env(
                    Some("gpt-6.2-astra".into()),
                    None,
                    codex.clone(),
                )?),
                Role::Codex(codex_from_env(Some("gpt-6.3-astra".into()), None, codex)?),
            ];
            // 환경 변수로 정한 역할이 위 목록에 없으면 목록에 더한다.
            for role in [&think, &code] {
                if !options.iter().any(|option| option.id() == role.id()) {
                    options.push(role.copy());
                }
            }
            Ok(Backend::Router {
                options,
                think,
                code,
                default: Route::parse(&default).with_context(|| {
                    format!("AGENT_ROUTER_DEFAULT must be `think` or `code`, got `{default}`")
                })?,
            })
        }
        other => {
            bail!("AGENT_BACKEND must be `codex`, `claude`, `gemini` or `router`, got `{other}`")
        }
    }
}

/// 라우터 역할 하나. `<CLI>[:<모델>]` 형식으로 `claude:claude-opus-5-5`, `gemini:gemini-4-neon-medium`처럼 쓴다.
/// 모델을 생략하면 그 CLI의 기본 모델(`AGENT_CLAUDE_MODEL`, `AGENT_GEMINI_MODEL`, codex는 계정이 지원하는 모델)을 쓴다.
fn role_from_env(var: &str, default: &str) -> anyhow::Result<Role> {
    let value = env(var).unwrap_or_else(|| default.to_owned());
    let (cli, model) = match value.split_once(':') {
        Some((cli, model)) => (
            cli.trim(),
            Some(model.trim().to_owned()).filter(|m| !m.is_empty()),
        ),
        None => (value.trim(), None),
    };
    match cli {
        "claude" => Ok(Role::Claude(claude_from_env(model, None)?)),
        "gemini" | "agy" => Ok(Role::Gemini(gemini_from_env(model)?)),
        "codex" => Ok(Role::Codex(codex_from_env(model, None, codex_program())?)),
        other => {
            bail!("{var} must be `claude[:모델]`, `gemini[:모델]` or `codex[:모델]`, got `{other}`")
        }
    }
}

fn codex_program() -> PathBuf {
    env("CODEX_BIN").map_or_else(find_codex, PathBuf::from)
}

fn codex_from_env(
    model: Option<String>,
    effort: Option<String>,
    program: PathBuf,
) -> anyhow::Result<CodexConfig> {
    let home = match env("AGENT_CODEX_HOME") {
        Some(home) => PathBuf::from(home),
        None => agent_home()?.join("codex-home"),
    };
    // 모델을 정하지 않으면 계정이 지원하는 모델로 맞춘다.
    let model = model.unwrap_or_else(|| resolve_default_model(&home, CodexConfig::DEFAULT_MODEL));
    Ok(CodexConfig {
        program,
        home,
        model,
        effort: effort.unwrap_or_else(|| "medium".to_owned()),
    })
}

/// `model`·`effort`는 단독 백엔드일 때의 `AGENT_MODEL`·`AGENT_EFFORT`. 없으면 Claude 전용 값, 그다음 기본값.
fn claude_from_env(model: Option<String>, effort: Option<String>) -> anyhow::Result<ClaudeConfig> {
    Ok(ClaudeConfig {
        program: env("CLAUDE_BIN").map_or_else(find_claude, PathBuf::from),
        model: model
            .or_else(|| env("AGENT_CLAUDE_MODEL"))
            .unwrap_or_else(|| ClaudeConfig::DEFAULT_MODEL.to_owned()),
        effort: effort
            .or_else(|| env("AGENT_CLAUDE_EFFORT"))
            .unwrap_or_else(|| ClaudeConfig::DEFAULT_EFFORT.to_owned()),
        work_dir: match env("AGENT_CLAUDE_WORK_DIR") {
            Some(path) => PathBuf::from(path),
            None => agent_home()?.join("claude-cli"),
        },
        permission_mode: env("AGENT_CLAUDE_PERMISSION_MODE")
            .unwrap_or_else(|| ClaudeConfig::DEFAULT_PERMISSION_MODE.to_owned()),
    })
}

fn gemini_from_env(model: Option<String>) -> anyhow::Result<GeminiConfig> {
    Ok(GeminiConfig {
        program: env("AGENT_GEMINI_BIN").map_or_else(find_agy, PathBuf::from),
        model: model
            .or_else(|| env("AGENT_GEMINI_MODEL"))
            .unwrap_or_else(|| GeminiConfig::DEFAULT_MODEL.to_owned()),
        root: agent_home()?.join("gemini-cli"),
    })
}

/// PATH에서 실행 파일을 찾는다.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// 환경 변수가 가리키는 폴더 아래의 파일. 있을 때만 돌려준다.
fn file_under(var: &str, relative: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env(var)?).join(relative);
    path.is_file().then_some(path)
}

/// claude 실행 파일. npm 설치는 PATH에 `claude.cmd`만 두므로 그 옆 패키지 안의 `claude.exe`를 쓴다
/// (`.cmd`를 거치면 cmd.exe의 인자 처리와 길이 제한을 받는다).
fn find_claude() -> PathBuf {
    let found = if cfg!(windows) {
        on_path("claude.exe")
            .or_else(|| {
                on_path("claude.cmd").and_then(|cmd| {
                    let exe = cmd
                        .parent()?
                        .join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe");
                    exe.is_file().then_some(exe)
                })
            })
            .or_else(|| file_under("USERPROFILE", r".local\bin\claude.exe"))
    } else {
        on_path("claude")
    };
    found.unwrap_or_else(|| PathBuf::from("claude"))
}

/// Antigravity CLI(`agy`) 실행 파일.
fn find_agy() -> PathBuf {
    let found = if cfg!(windows) {
        on_path("agy.exe").or_else(|| file_under("LOCALAPPDATA", r"agy\bin\agy.exe"))
    } else {
        on_path("agy")
    };
    found.unwrap_or_else(|| PathBuf::from("agy"))
}

/// `CODEX_BIN`이 없을 때 codex 실행 파일을 찾는다. PATH, 설치된 Codex 앱, 앱이 풀어 둔 CLI 순서다.
/// Codex 앱 안의 경로는 버전이 들어 있어 업데이트마다 바뀌므로 고정해 두지 않고 실행할 때마다 찾는다.
/// 못 찾으면 `codex`를 그대로 돌려줘 실행 단계에서 안내 오류가 나게 한다.
fn find_codex() -> PathBuf {
    let name = if cfg!(windows) { "codex.exe" } else { "codex" };
    let found = on_path(name)
        .or_else(codex_app_binary)
        .or_else(codex_app_cli);
    match found {
        Some(path) => {
            tracing::info!(path = %path.display(), "found codex");
            path
        }
        None => PathBuf::from("codex"),
    }
}

/// Microsoft Store로 설치한 Codex 앱 안의 `codex.exe`. 설치 폴더는 패키지 정보로만 알 수 있다.
fn codex_app_binary() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let output = domain::sys::hide_window(&mut std::process::Command::new("powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-AppxPackage -Name OpenAI.Codex | Sort-Object Version -Descending | Select-Object -First 1).InstallLocation",
        ])
        .output()
        .ok()?;
    let location = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let path = PathBuf::from(location).join(r"app\resources\codex.exe");
    path.is_file().then_some(path)
}

/// Codex 앱이 `%LOCALAPPDATA%\OpenAI\Codex\bin\<해시>\`에 풀어 둔 CLI 중 가장 최근 것.
fn codex_app_cli() -> Option<PathBuf> {
    let bin = PathBuf::from(env("LOCALAPPDATA")?).join(r"OpenAI\Codex\bin");
    std::fs::read_dir(bin)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("codex.exe"))
        .filter_map(|path| {
            let modified = path.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .max()
        .map(|(_, path)| path)
}

/// 프로필(`~/.agent/browser-profile`)과 다운로드 폴더(`~/.agent/downloads`)는 사용자 Chrome과 분리한다.
fn browser_from_env() -> anyhow::Result<BrowserConfig> {
    let home = agent_home()?;
    Ok(BrowserConfig {
        program: env("AGENT_CHROME").map(PathBuf::from),
        headless: parse_env("AGENT_BROWSER_HEADLESS", true)?,
        profile: env("AGENT_BROWSER_PROFILE")
            .map_or_else(|| home.join("browser-profile"), PathBuf::from),
        downloads: home.join("downloads"),
        webview: Some(
            env("AGENT_BROWSER_WEBVIEW")
                .map_or_else(|| home.join("browser-webview"), PathBuf::from),
        ),
    })
}

/// 에이전트 데이터 폴더 `~/.agent`. 전용 CODEX_HOME(사용자의 `~/.codex`와 분리)과 세션 DB를 둔다.
/// Windows에서 `AppData`는 패키지 앱마다 가상화되어 다르게 보일 수 있어서 쓰지 않는다.
fn agent_home() -> anyhow::Result<PathBuf> {
    let home = env("USERPROFILE")
        .or_else(|| env("HOME"))
        .context("cannot find the home directory; set AGENT_CODEX_HOME and AGENT_DB")?;
    Ok(PathBuf::from(home).join(".agent"))
}

/// 사용자가 직접 돌리는 Claude Code·Codex 세션을 읽는 곳. 홈 폴더를 모르면 없다.
pub(crate) fn coding_watch() -> Option<coding_watch::CodingWatch> {
    let peter = agent_home().ok()?;
    let home = peter.parent()?;
    Some(coding_watch::CodingWatch {
        claude_home: home.join(".claude"),
        codex_home: home.join(".codex"),
        // `TEMP`가 다른 곳이나 짧은 경로를 가리킬 수 있어 둘 다 뺀다.
        excluded: vec![
            std::env::temp_dir(),
            home.join("AppData/Local/Temp"),
            peter.clone(),
        ],
        alive: device_windows::pid_alive,
    })
}

/// `.env` 파일에서 읽은 값. `Config::from_env`가 한 번 채운다.
static ENV_FILE: OnceLock<HashMap<String, String>> = OnceLock::new();

/// `AGENT_ENV_FILE`(기본: 저장소 루트의 `.env`, 없으면 `~/.agent/.env`)을 읽어 둔다. 파일이 없으면 빈 목록이다.
fn load_env_file() -> anyhow::Result<()> {
    let path = match std::env::var_os("AGENT_ENV_FILE") {
        Some(path) => PathBuf::from(path),
        None => {
            let repo_env = PathBuf::from(DEFAULT_ENV_FILE);
            if repo_env.is_file() {
                repo_env
            } else if let Ok(home) = agent_home() {
                home.join(".env")
            } else {
                repo_env
            }
        }
    };
    let vars = match std::fs::read_to_string(&path) {
        Ok(text) => parse_env_file(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read {}", path.display()));
        }
    };
    let _ = ENV_FILE.set(vars);
    Ok(())
}

/// `KEY=value` 줄을 읽는다. 빈 줄과 `#` 주석은 건너뛰고, 값을 감싼 따옴표는 벗긴다.
fn parse_env_file(text: &str) -> HashMap<String, String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .or_else(|| {
                    value
                        .strip_prefix('\'')
                        .and_then(|rest| rest.strip_suffix('\''))
                })
                .unwrap_or(value);
            Some((key.trim().to_owned(), value.to_owned()))
        })
        .collect()
}

/// 설정되어 있고 비어 있지 않은 환경 변수 값. 환경 변수가 없으면 `.env` 파일 값을 쓴다.
fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            ENV_FILE
                .get()
                .and_then(|vars| vars.get(name))
                .filter(|value| !value.is_empty())
                .cloned()
        })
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

#[cfg(test)]
mod tests {
    use super::{parse_env_file, parse_web_origins};

    #[test]
    fn parses_env_file_lines() {
        let vars = parse_env_file(
            "\u{feff}# comment\n\nGMAIL_CLIENT_ID=abc.apps\r\nAGENT_TOOLSETS = \"agent,gmail\"\nQUOTED='x=y'\nbroken line\n",
        );
        assert_eq!(vars.len(), 3);
        assert_eq!(vars["GMAIL_CLIENT_ID"], "abc.apps");
        assert_eq!(vars["AGENT_TOOLSETS"], "agent,gmail");
        assert_eq!(vars["QUOTED"], "x=y");
    }

    #[test]
    fn builds_default_and_explicit_web_origins() {
        let defaults = parse_web_origins("http://localhost:5173", None);
        assert!(defaults.contains(&"http://localhost:5173".to_owned()));
        assert!(defaults.contains(&"http://tauri.localhost".to_owned()));
        assert!(defaults.contains(&"https://tauri.localhost".to_owned()));
        assert!(defaults.contains(&"tauri://localhost".to_owned()));

        let custom = parse_web_origins(
            "http://localhost:5173",
            Some("http://localhost:5173, http://tauri.localhost, http://localhost:5173"),
        );
        assert_eq!(
            custom,
            vec![
                "http://localhost:5173".to_owned(),
                "http://tauri.localhost".to_owned()
            ]
        );
    }
}
