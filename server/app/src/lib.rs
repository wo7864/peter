//! 컴포지션 루트: 설정을 읽고 의존성을 조립해 Peter 서버를 띄운다.
//! CLI 실행 파일(`agent-server`)과 Tauri 데스크톱 앱(내장 서버)이 이 라이브러리를 함께 쓴다.

pub mod config;
mod devices;
mod tailscale;

use std::{
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use agent::{
    AgentConfig, AgentRuntime, BackendInfo, Clock, CompactionConfig, ProjectService, PushService,
    Scheduler, SessionManager, ThreadLimits, ToolRegistry,
    calendar::{CalendarService, current_time_line},
    system_prompt, tools,
};
use anyhow::Context;
use cli_agents::{ClaudeCli, CliBackend, GeminiCli, RouteSide, RouterBackend, ToolBridge};
use codex::CodexBackend;
use device_android::{AndroidCatalog, AndroidSdk};
use device_browser::Browser;
use device_windows::WindowsDesktop;
use domain::{
    calendar::CalendarRemote, provider::Provider, session::SessionStore, tool::Toolset,
    usage::UsageSource,
};
use gmail::GmailClient;
use google_calendar::GoogleCalendarClient;
use llm::{anthropic::AnthropicProvider, ollama::OllamaProvider, openai::OpenAiProvider};
use store_sqlite::SqliteStore;
use tokio::sync::oneshot;
use web_push::WebPushClient;

use crate::{
    config::{Backend, Config},
    devices::Devices,
};

/// 예약 실행 시각이 되었는지 확인하는 주기.
const SCHEDULE_CHECK_PERIOD: Duration = Duration::from_secs(30);
/// 일정 알림 시각이 되었는지 확인하는 주기.
const REMINDER_CHECK_PERIOD: Duration = Duration::from_secs(60);

/// 백그라운드에서 실행 중인 Peter 서버 핸들.
pub struct RunningServer {
    port: u16,
    token: String,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
}

impl RunningServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// graceful shutdown을 요청하고 DB flush까지 완료될 때까지 기다린다.
    pub async fn shutdown(mut self) -> anyhow::Result<()> {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.await.context("server task panicked")??;
        }
        Ok(())
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

/// 설정대로 리스너를 바인딩하고 백그라운드 태스크로 Peter 서버를 시작한다.
/// 포트 바인딩이나 DB 초기화 실패는 즉시 오류로 돌려준다.
pub async fn start(config: Config) -> anyhow::Result<RunningServer> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, config.port));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("failed to bind {address}"))?;
    let port = listener.local_addr()?.port();
    let bound_address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));

    match &config.backend {
        Backend::Codex(codex) => tracing::info!(
            model = %codex.model,
            effort = %codex.effort,
            program = %codex.program.display(),
            home = %codex.home.display(),
            "Peter backend: codex app-server"
        ),
        Backend::Anthropic(anthropic) => {
            if anthropic.api_key.is_none() {
                tracing::warn!("ANTHROPIC_API_KEY is not set; chat requests will fail until it is");
            }
            tracing::info!(model = %anthropic.model, effort = %anthropic.effort, "Peter backend: anthropic");
        }
        Backend::OpenAi(openai) => {
            if openai.api_key.is_none() {
                tracing::warn!("OPENAI_API_KEY is not set; chat requests will fail until it is");
            }
            tracing::info!(model = %openai.model, base_url = %openai.base_url, vision = openai.vision, "agent backend: openai");
        }
        Backend::Ollama(ollama) => {
            tracing::info!(model = %ollama.model, base_url = %ollama.base_url, "agent backend: ollama");
        }
        Backend::Claude(_) => tracing::info!("Peter backend: claude cli"),
        Backend::Gemini(_) => tracing::info!("Peter backend: gemini cli (agy)"),
        Backend::Router { .. } => tracing::info!("Peter backend: router (claude cli + gemini cli)"),
    }
    tracing::info!("Peter listening on http://{bound_address}");
    tracing::info!("web UI: {}/#token={}", config.web_origin, config.token);

    let mut guard = config.guard();
    if port != config.port {
        guard.allowed_hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    }
    let token = config.token.clone();
    let remote = config.remote.clone();
    match &remote.web_dist {
        Some(dir) => tracing::info!(path = %dir.display(), "serving the web UI"),
        None => {
            tracing::info!("web UI build not found; run `npm run build` in web/ to serve it (PWA)")
        }
    }

    let sdk = AndroidSdk::locate();
    tracing::info!(adb = %sdk.adb.display(), emulator = %sdk.emulator.display(), "android sdk");
    let android = Arc::new(AndroidCatalog::new(sdk));
    let db = Arc::new(
        SqliteStore::open(&config.db)
            .with_context(|| format!("failed to open the session DB {}", config.db.display()))?,
    );
    let store: Arc<dyn SessionStore> = Arc::clone(&db) as _;
    tracing::info!(path = %config.db.display(), "session db");
    let browser = Arc::new(Browser::new(config.browser.clone()));
    let calendar = build_calendar(&config, &db, &store)?;
    let projects = Arc::new(
        ProjectService::new(Arc::clone(&db) as _).with_limits(ThreadLimits {
            max_running: config.max_threads,
            idle_ms: config.thread_idle_minutes.saturating_mul(60_000),
        }),
    );
    let tools = build_tools(&config, &android, &browser, &calendar, &projects)?;
    let toolsets: Vec<_> = tools.toolsets().iter().map(Toolset::info).collect();
    let guide = Arc::new(api::Guide {
        playbooks: config.playbooks.clone(),
        games: tools
            .toolsets()
            .iter()
            .filter_map(|toolset| toolset.game.clone())
            .collect(),
        statuses: tools
            .toolsets()
            .iter()
            .filter_map(|toolset| {
                let game = toolset.game.as_ref()?;
                Some((game.id.clone(), Arc::clone(toolset.game_status.as_ref()?)))
            })
            .collect(),
        journals: tools
            .toolsets()
            .iter()
            .filter_map(|toolset| {
                let game = toolset.game.as_ref()?;
                Some((game.id.clone(), toolset.game_journal.clone()?))
            })
            .collect(),
        toolsets,
    });
    // 브라우저는 `browser` 툴셋을 켜지 않았으면 화면 패널에 보이지 않는다.
    let browser = config
        .toolsets
        .iter()
        .any(|id| id == "browser")
        .then_some(browser);
    let mcp_tools = mcp_tools(&tools)?;
    tracing::info!(tools = mcp_tools.specs().len(), "mcp endpoint: /mcp");
    let (sessions, usage) = build_sessions(config, tools, Arc::clone(&store)).await?;
    let sessions = Arc::new(sessions);
    projects.attach(Arc::clone(&sessions));
    let relay_loop = tokio::spawn(Arc::clone(&projects).run_relay());
    resume_interrupted(&sessions);
    let schedules = Arc::new(Scheduler::new(Arc::clone(&sessions), Arc::clone(&db) as _));
    let schedule_loop = tokio::spawn(Arc::clone(&schedules).run(SCHEDULE_CHECK_PERIOD));
    let sync_loop = tokio::spawn(Arc::clone(&calendar).run_sync());
    let push_client = match WebPushClient::load_or_create(
        &remote.vapid_file,
        remote
            .vapid_subject
            .clone()
            .unwrap_or_else(|| "mailto:peter@localhost".to_owned()),
    ) {
        Ok(client) => Some(Arc::new(client)),
        Err(error) => {
            tracing::error!(%error, "web push disabled: failed to prepare the VAPID key");
            None
        }
    };
    let push = push_client
        .clone()
        .map(|client| Arc::new(PushService::new(Arc::clone(&db) as _, client as _)));
    // 알림 루프보다 먼저 구독해야 첫 알림부터 푸시로 보낸다.
    let push_loop = push
        .clone()
        .map(|push| tokio::spawn(push.run_reminders(Arc::clone(&calendar))));
    let turn_push_loop = push.clone().map(|push| {
        tokio::spawn(push.run_turn_alerts(Arc::clone(&sessions), Some(Arc::clone(&projects))))
    });
    let reminder_loop = tokio::spawn(Arc::clone(&calendar).run_reminders(REMINDER_CHECK_PERIOD));
    let tailnet_loop = tokio::spawn(tailscale::watch(
        remote.clone(),
        Arc::clone(&guard.tailnet),
        push_client,
    ));

    let services = api::Services {
        calendar,
        sessions,
        projects,
        schedules,
        devices: Arc::new(Devices {
            android: Arc::clone(&android),
            browser: browser.clone(),
        }),
        emulators: android as _,
        browser: browser.map(|browser| browser as _),
        usage,
        mcp_tools,
        guide,
        push,
        web_dist: remote.web_dist,
    };

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let shutdown = async move {
            let _ = shutdown_rx.await;
        };
        let result = api::serve(listener, guard, services, shutdown)
            .await
            .context("server error");
        schedule_loop.abort();
        relay_loop.abort();
        sync_loop.abort();
        reminder_loop.abort();
        tailnet_loop.abort();
        if let Some(turn_push_loop) = turn_push_loop {
            turn_push_loop.abort();
        }
        if let Some(push_loop) = push_loop {
            push_loop.abort();
        }
        store.flush();
        result
    });

    Ok(RunningServer {
        port,
        token,
        shutdown: Some(shutdown_tx),
        task: Some(task),
    })
}

/// `shutdown`이 완료될 때까지 서버를 실행한 뒤 graceful shutdown을 수행한다.
pub async fn run(
    config: Config,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let server = start(config).await?;
    shutdown.await;
    server.shutdown().await
}

/// 비전 미지원 모델에 알리는 글(기획서 부록 A.2). 도구가 돌려준 이미지는 어댑터가 안내 글로 바꾼다.
const NO_VISION_PROMPT: &str = "
# Environment
Your model cannot see images. Screenshots come back as a placeholder; rely on the UI tree tools to observe the screen, and pass `screenshot: false` to action tools.
";

async fn build_sessions(
    config: Config,
    tools: ToolRegistry,
    store: Arc<dyn SessionStore>,
) -> anyhow::Result<(SessionManager, Option<Arc<dyn UsageSource>>)> {
    let instructions = system_prompt(&tools);
    let zone = config.time_zone;
    let clock: Clock = Arc::new(move || current_time_line(zone, chrono::Utc::now()));
    let worktrees_dir = config.db.parent().map(|dir| dir.join("worktrees"));
    let (sessions, usage) = match config.backend {
        Backend::Codex(codex) => {
            let home = codex.home.clone();
            let backend = CodexBackend::new(codex, tools, instructions)
                .with_context(|| format!("failed to prepare CODEX_HOME {}", home.display()))?;
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Anthropic(anthropic) => {
            let info = BackendInfo {
                backend: "anthropic".into(),
                model: anthropic.model.clone(),
            };
            let provider = Arc::new(AnthropicProvider::new(anthropic));
            native(
                provider,
                tools,
                instructions,
                config.max_iterations,
                info,
                store,
            )
        }
        Backend::OpenAi(openai) => {
            let info = BackendInfo {
                backend: "openai".into(),
                model: openai.model.clone(),
            };
            let provider = OpenAiProvider::new(openai);
            let instructions = with_vision_note(instructions, provider.vision());
            let provider = Arc::new(provider);
            native(
                provider,
                tools,
                instructions,
                config.max_iterations,
                info,
                store,
            )
        }
        Backend::Ollama(ollama) => {
            let info = BackendInfo {
                backend: "ollama".into(),
                model: ollama.model.clone(),
            };
            let provider = OllamaProvider::new(ollama).await;
            tracing::info!(vision = provider.vision(), "ollama model capabilities");
            let instructions = with_vision_note(instructions, provider.vision());
            let provider = Arc::new(provider);
            native(
                provider,
                tools,
                instructions,
                config.max_iterations,
                info,
                store,
            )
        }
        Backend::Claude(claude) => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let backend = CliBackend::new(claude_cli(claude, &instructions)?, bridge);
            backend.spawn_check();
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Gemini(gemini) => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let backend = CliBackend::new(gemini_cli(gemini, &instructions)?, bridge);
            backend.spawn_check();
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Router {
            claude,
            gemini,
            default,
        } => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let claude = CliBackend::new(claude_cli(claude, &instructions)?, Arc::clone(&bridge));
            let gemini = CliBackend::new(gemini_cli(gemini, &instructions)?, bridge);
            claude.spawn_check();
            gemini.spawn_check();
            let router = RouterBackend::new(
                RouteSide {
                    usage: claude.usage_source(),
                    health: claude.health(),
                    factory: Arc::new(claude),
                },
                RouteSide {
                    usage: gemini.usage_source(),
                    health: gemini.health(),
                    factory: Arc::new(gemini),
                },
                default,
            );
            tracing::info!(
                ?default,
                "router backend: thinking/planning -> claude, coding/easy -> gemini"
            );
            let usage = router.usage_source();
            (SessionManager::new(router, store), Some(usage))
        }
    };
    // 세션 전용 워크트리는 세션 DB 옆 `worktrees` 폴더에 둔다(기본 `~/.agent/worktrees`).
    let sessions = match worktrees_dir {
        Some(dir) => sessions.with_worktrees(dir),
        None => sessions,
    };
    Ok((sessions.with_clock(clock), usage))
}

/// 서버가 꺼지며 끊긴 최근 턴을 이어서 한다. `AGENT_RESUME_INTERRUPTED=0`이면 끊긴 표시만 남긴다.
fn resume_interrupted(sessions: &SessionManager) {
    let off = std::env::var("AGENT_RESUME_INTERRUPTED")
        .is_ok_and(|value| matches!(value.trim(), "0" | "false" | "off"));
    if off {
        return;
    }
    let resumed = sessions.resume_interrupted(RESUME_WITHIN);
    if !resumed.is_empty() {
        tracing::info!(count = resumed.len(), "resumed interrupted turns");
    }
}

/// 이보다 오래전에 시작해 끊긴 턴은 이어 하지 않는다.
const RESUME_WITHIN: std::time::Duration = std::time::Duration::from_secs(30 * 60);

fn claude_cli(config: cli_agents::ClaudeConfig, instructions: &str) -> anyhow::Result<ClaudeCli> {
    let dir = config.work_dir.clone();
    tracing::info!(program = %config.program.display(), model = %config.model, effort = %config.effort, "claude cli");
    ClaudeCli::new(config, instructions)
        .with_context(|| format!("failed to prepare the claude work dir {}", dir.display()))
}

fn gemini_cli(config: cli_agents::GeminiConfig, instructions: &str) -> anyhow::Result<GeminiCli> {
    let dir = config.root.clone();
    tracing::info!(program = %config.program.display(), model = %config.model, "gemini cli (agy)");
    GeminiCli::new(config, instructions)
        .with_context(|| format!("failed to prepare the gemini work dir {}", dir.display()))
}

/// 캘린더. `GOOGLE_*` 인증값이 있으면 Google과 동기화하고, 없으면 로컬 캘린더로만 동작한다.
fn build_calendar(
    config: &Config,
    db: &Arc<SqliteStore>,
    sessions: &Arc<dyn SessionStore>,
) -> anyhow::Result<Arc<CalendarService>> {
    let remote = config
        .google
        .clone()
        .map(|google| Arc::new(GoogleCalendarClient::new(google)) as Arc<dyn CalendarRemote>);
    match &remote {
        Some(_) => tracing::info!(zone = %config.time_zone, "calendar: Google sync on"),
        None => tracing::info!(
            zone = %config.time_zone,
            "calendar: local only (set GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET and GOOGLE_REFRESH_TOKEN to sync Google Calendar)"
        ),
    }
    let service = CalendarService::new(
        Arc::clone(db) as _,
        Arc::clone(sessions),
        remote,
        config.time_zone,
    )
    .context("failed to open the calendar")?;
    Ok(Arc::new(service))
}

/// 우리 루프로 도는 세션 관리자.
fn native(
    provider: Arc<dyn Provider>,
    tools: ToolRegistry,
    system_prompt: String,
    max_iterations: u32,
    info: BackendInfo,
    store: Arc<dyn SessionStore>,
) -> (SessionManager, Option<Arc<dyn UsageSource>>) {
    let runtime = AgentRuntime {
        provider,
        tools,
        config: AgentConfig {
            system_prompt,
            max_iterations,
            compaction: CompactionConfig::default(),
        },
        info,
    };
    (SessionManager::new(runtime, store), None)
}

fn with_vision_note(mut instructions: String, vision: bool) -> String {
    if !vision {
        instructions.push_str(NO_VISION_PROMPT);
    }
    instructions
}

/// MCP로 노출할 도구. `agent`·`project` 툴셋(할 일, 프로젝트 협업)은 에이전트 세션 안에서만 의미가 있어 뺀다.
fn mcp_tools(tools: &ToolRegistry) -> anyhow::Result<ToolRegistry> {
    let mut registry = ToolRegistry::new();
    for toolset in tools.toolsets() {
        if toolset.id != "agent" && toolset.id != "project" {
            registry = registry.with_toolset(toolset.clone())?;
        }
    }
    Ok(registry)
}

/// 설정에서 켠 툴셋만 등록한다.
fn build_tools(
    config: &Config,
    android: &Arc<AndroidCatalog>,
    browser: &Arc<Browser>,
    calendar: &Arc<CalendarService>,
    projects: &Arc<ProjectService>,
) -> anyhow::Result<ToolRegistry> {
    let playbooks = playbooks::load(&config.playbooks)
        .with_context(|| format!("failed to read playbooks in {}", config.playbooks.display()))?;
    tracing::info!(dir = %config.playbooks.display(), count = playbooks.len(), "playbooks");
    let mut available = vec![
        // 기본 툴셋(Gmail은 아래에서 인증값이 있을 때 더하고, debug는 AGENT_TOOLSETS로 켠다).
        tools::agent_toolset(),
        device_android::toolset(Arc::clone(android)),
        device_windows::toolset(Arc::new(WindowsDesktop::new(config.windows_input))),
        device_browser::toolset(Arc::clone(browser)),
        playbooks::toolset(config.playbooks.clone(), &playbooks),
        rankingdak::toolset(Arc::clone(android)),
        inflation_rpg::toolset(
            Arc::clone(android),
            config.db.with_file_name("inflation-rpg-journal.md"),
        ),
        tools::debug_toolset(),
        calendar::toolset(Arc::clone(calendar)),
        tools::project_toolset(projects),
        tools::peter_toolset(projects),
    ];
    match &config.gmail {
        Some(gmail) => available.push(gmail::toolset(Arc::new(GmailClient::new(gmail.clone())))),
        None if config.toolsets.iter().any(|id| id == "gmail") => anyhow::bail!(
            "the gmail toolset needs GOOGLE_CLIENT_ID, GOOGLE_CLIENT_SECRET and GOOGLE_REFRESH_TOKEN (or the GMAIL_* values)"
        ),
        None => {}
    }
    let mut registry = ToolRegistry::new();
    for id in &config.toolsets {
        let toolset = available
            .iter()
            .find(|toolset| &toolset.id == id)
            .with_context(|| {
                let ids: Vec<&str> = available
                    .iter()
                    .map(|toolset| toolset.id.as_str())
                    .collect();
                format!(
                    "unknown toolset `{id}` in AGENT_TOOLSETS (available: {})",
                    ids.join(", ")
                )
            })?;
        registry = registry.with_toolset(toolset.clone())?;
    }
    // 프로젝트 협업과 앱 조작은 설정과 상관없이 늘 켠다(코디네이터가 기대는 기능이다).
    for toolset in [
        tools::project_toolset(projects),
        tools::peter_toolset(projects),
    ] {
        if !config.toolsets.iter().any(|id| id == &toolset.id) {
            registry = registry.with_toolset(toolset)?;
        }
    }
    Ok(registry)
}
