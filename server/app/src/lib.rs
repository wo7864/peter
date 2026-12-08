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
    Clock, ProjectService, PushService, RouterControl, SchedulePreflight, Scheduler,
    SessionManager, ThreadLimits, ToolRegistry,
    calendar::{CalendarService, current_time_line},
    memory::MemoryRetriever,
    system_prompt, tools,
    trace::Tracing,
};
use anyhow::Context;
use cli_agents::{
    ClaudeCli, CliBackend, CodexCli, GeminiCli, RouteOption, RouteSide, RouterBackend, ToolBridge,
};
use device_android::{AndroidCatalog, AndroidSdk};
use device_browser::Browser;
use device_windows::WindowsDesktop;
use domain::{
    calendar::CalendarRemote,
    device::EmulatorControl,
    session::SessionStore,
    tool::{DynamicToolSource, Toolset},
    usage::UsageSource,
};
use dynamic_tools::DynamicToolRegistry;
use gmail::GmailClient;
use google_calendar::GoogleCalendarClient;
use self_heal::{
    SelfHealService, WATCHDOG_PERIOD, default_config as default_self_heal_config,
    maintainer::{Tier3Config, Tier3Runner},
    state::DrainController,
};
use store_sqlite::SqliteStore;
use tokio::sync::oneshot;
use web_push::WebPushClient;

use crate::{
    config::{Backend, Config, Role},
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
        Backend::Codex(_) => tracing::info!("Peter backend: codex cli"),
        Backend::Claude(_) => tracing::info!("Peter backend: claude cli"),
        Backend::Gemini(_) => tracing::info!("Peter backend: gemini cli (agy)"),
        Backend::Router { think, code, .. } => tracing::info!(
            think = %role_label(think),
            code = %role_label(code),
            "Peter backend: router"
        ),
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
    let traces = build_tracing(&config);
    let projects = Arc::new(
        ProjectService::new(Arc::clone(&db) as _)
            .with_limits(ThreadLimits {
                max_running: config.max_threads,
                idle_ms: config.thread_idle_minutes.saturating_mul(60_000),
            })
            .with_memory(build_memory(&config, &db))
            .with_tracing(Arc::clone(&traces)),
    );
    let (tools, dynamic_registry) = build_tools(&config, &android, &browser, &calendar, &projects)?;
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

    let self_heal_dir = config.self_heal_dir.clone();
    let self_heal_enabled = config.self_heal_enabled;
    let self_heal_rust = config.self_heal_rust;
    let repo_root = config.repo_root.clone();
    let journal_path = config.db.with_file_name("inflation-rpg-journal.md");
    let rules_path = config.db.with_file_name("inflation-rpg-rules.json");
    let (tier3_runner, codex_home) = match &config.backend {
        Backend::Gemini(gemini) => (
            Some(agy_runner(gemini)),
            config.db.with_file_name("codex-home"),
        ),
        // 라우터는 Gemini 역할(코딩 먼저)의 agy로 자가 수정을 한다.
        Backend::Router { think, code, .. } => (
            [code, think].into_iter().find_map(|role| match role {
                Role::Gemini(gemini) => Some(agy_runner(gemini)),
                Role::Claude(_) => None,
            }),
            config.db.with_file_name("codex-home"),
        ),
        Backend::Codex(codex) => (
            Some(Tier3Runner::Codex {
                bin: codex.program.clone(),
                home: codex.home.clone(),
            }),
            codex.home.clone(),
        ),
        _ => (None, config.db.with_file_name("codex-home")),
    };

    let (sessions, usage, router) =
        build_sessions(config, tools, Arc::clone(&store), Arc::clone(&traces)).await?;
    let sessions = Arc::new(sessions);
    projects.attach(Arc::clone(&sessions));
    let relay_loop = tokio::spawn(Arc::clone(&projects).run_relay());
    resume_interrupted(&sessions);
    let schedules = Arc::new(
        Scheduler::new(Arc::clone(&sessions), Arc::clone(&db) as _).with_preflight(Arc::new(
            AndroidSchedulePreflight::new(
                Arc::clone(&android),
                std::env::var("AGENT_ANDROID_AVD").ok(),
            ),
        )),
    );
    let schedule_loop = tokio::spawn(Arc::clone(&schedules).run(SCHEDULE_CHECK_PERIOD));

    let drain = Arc::new(DrainController::new());
    let tier3 = tier3_runner.map(|runner| Tier3Config {
        repo_root,
        runner,
        enabled: self_heal_rust,
        tracing: Some(Arc::clone(&traces)),
    });
    let mut sh_config =
        default_self_heal_config(self_heal_dir, journal_path, rules_path, codex_home, tier3);
    sh_config.enabled = self_heal_enabled;
    let self_heal = Arc::new(SelfHealService::new(
        sh_config,
        Arc::clone(&sessions),
        Arc::clone(&schedules),
        Arc::clone(&android),
        dynamic_registry,
        Arc::clone(&drain),
    ));
    let self_heal_loop = tokio::spawn(Arc::clone(&self_heal).run(WATCHDOG_PERIOD));
    tracing::info!(
        enabled = self_heal_enabled,
        rust_tier3 = self_heal_rust,
        "self-heal watchdog ready"
    );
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

    let drain_sessions = Arc::clone(&sessions);
    let drain_schedules = Arc::clone(&schedules);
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
        router,
        mcp_tools,
        guide,
        push,
        web_dist: remote.web_dist,
        self_heal: Some(self_heal),
    };

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let drain_shutdown = Arc::clone(&drain);
        let shutdown = async move {
            tokio::select! {
                _ = shutdown_rx => {}
                _ = drain_shutdown.wait_requested() => {
                    // HTTP 응답(202 Accepted)을 클라이언트에 보낼 짧은 여유를 둔다.
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        };
        let result = api::serve(listener, guard, services, shutdown)
            .await
            .context("server error");
        if let Some(exit_code) = drain.requested_exit_code() {
            drain_schedules.set_draining(true);
            tracing::info!(
                exit_code,
                reason = ?drain.reason(),
                "draining active turns and device lock before exit"
            );
            let started = tokio::time::Instant::now();
            let max_drain = Duration::from_secs(180);
            while (drain_sessions.any_running() || inflation_rpg::is_device_busy())
                && started.elapsed() < max_drain
            {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
        self_heal_loop.abort();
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
        if let Some(exit_code) = drain.requested_exit_code() {
            tracing::info!(exit_code, "drain complete; exiting for supervisor");
            std::process::exit(exit_code);
        }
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

/// Langfuse 키가 있으면 추적을 켠다. 없으면 아무것도 보내지 않는 빈 추적.
fn build_tracing(config: &Config) -> Arc<Tracing> {
    match &config.langfuse {
        Some(langfuse) => {
            tracing::info!(
                base_url = %langfuse.base_url,
                content = config.trace_content,
                "langfuse tracing on"
            );
            Arc::new(Tracing::new(
                Arc::new(langfuse::LangfuseTracer::spawn(langfuse.clone())),
                config.trace_content,
            ))
        }
        None => Arc::default(),
    }
}

/// 프로젝트 메모리 검색. 임베딩 모델 파일은 뒤에서 받고, 받기 전에는 BM25만 쓴다.
fn build_memory(config: &Config, db: &Arc<SqliteStore>) -> MemoryRetriever {
    let retrieval = config.memory.retrieval;
    tracing::info!(
        top_k = retrieval.top_k,
        bm25_weight = retrieval.bm25_weight,
        vector_weight = retrieval.vector_weight,
        full_below_chars = retrieval.full_below_chars,
        embed = config.memory.embed_cache.is_some(),
        "project memory search"
    );
    let Some(cache) = &config.memory.embed_cache else {
        return MemoryRetriever::keyword_only(retrieval);
    };
    let embedder = Arc::new(embed_local::LocalEmbedder::new(cache));
    let preparing = Arc::clone(&embedder);
    tokio::spawn(async move {
        if let Err(error) = preparing.prepare().await {
            tracing::warn!(%error, "embedding model download failed; memory search uses BM25 only");
        }
    });
    MemoryRetriever::hybrid(embedder as _, Arc::clone(db) as _, retrieval)
}

async fn build_sessions(
    config: Config,
    tools: ToolRegistry,
    store: Arc<dyn SessionStore>,
    traces: Arc<Tracing>,
) -> anyhow::Result<(
    SessionManager,
    Option<Arc<dyn UsageSource>>,
    Option<Arc<dyn RouterControl>>,
)> {
    let instructions = system_prompt(&tools);
    let zone = config.time_zone;
    let clock: Clock = Arc::new(move || current_time_line(zone, chrono::Utc::now()));
    let worktrees_dir = config.db.parent().map(|dir| dir.join("worktrees"));
    let roles_file = config.db.with_file_name("router-roles.json");
    let mut router_control = None;
    let (sessions, usage) = match config.backend {
        Backend::Codex(codex) => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let backend = CliBackend::new(codex_cli(codex, &instructions)?, bridge)
                .with_tracing(Arc::clone(&traces));
            backend.spawn_check();
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Claude(claude) => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let backend = CliBackend::new(claude_cli(claude, &instructions)?, bridge)
                .with_tracing(Arc::clone(&traces));
            backend.spawn_check();
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Gemini(gemini) => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let backend = CliBackend::new(gemini_cli(gemini, &instructions)?, bridge)
                .with_tracing(Arc::clone(&traces));
            backend.spawn_check();
            let usage = backend.usage_source();
            (SessionManager::new(backend, store), Some(usage))
        }
        Backend::Router {
            think,
            code,
            default,
            options,
        } => {
            let bridge = Arc::new(ToolBridge::new(tools));
            let (think_id, code_id) = (think.id(), code.id());
            let mut seen = Vec::new();
            let mut route_options = Vec::new();
            for role in options {
                if seen.contains(&role.id()) {
                    continue;
                }
                seen.push(role.id());
                route_options.push(RouteOption {
                    id: role.id(),
                    label: role.label(),
                    kind: role.kind(),
                    side: route_side(role, &bridge, &instructions, &traces)?,
                });
            }
            tracing::info!(
                ?default,
                "router backend: thinking/planning -> think role, coding/easy -> code role"
            );
            let router = RouterBackend::with_options(
                route_options,
                &think_id,
                &code_id,
                default,
                Some(roles_file),
            )
            .map_err(anyhow::Error::msg)?;
            let usage = router.usage_source();
            router_control = Some(router.control());
            (SessionManager::new(router, store), Some(usage))
        }
    };
    // 세션 전용 워크트리는 세션 DB 옆 `worktrees` 폴더에 둔다(기본 `~/.agent/worktrees`).
    let sessions = match worktrees_dir {
        Some(dir) => sessions.with_worktrees(dir),
        None => sessions,
    };
    Ok((sessions.with_clock(clock), usage, router_control))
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

/// 라우터 역할 하나를 CLI 백엔드로 만든다.
fn route_side(
    role: Role,
    bridge: &Arc<ToolBridge>,
    instructions: &str,
    traces: &Arc<Tracing>,
) -> anyhow::Result<RouteSide> {
    let bridge = Arc::clone(bridge);
    let traces = Arc::clone(traces);
    Ok(match role {
        Role::Claude(config) => {
            side(CliBackend::new(claude_cli(config, instructions)?, bridge).with_tracing(traces))
        }
        Role::Gemini(config) => {
            side(CliBackend::new(gemini_cli(config, instructions)?, bridge).with_tracing(traces))
        }
    })
}

fn side<C: cli_agents::Cli>(backend: CliBackend<C>) -> RouteSide {
    backend.spawn_check();
    RouteSide {
        usage: backend.usage_source(),
        health: backend.health(),
        factory: Arc::new(backend),
    }
}

fn role_label(role: &Role) -> String {
    role.id()
}

fn agy_runner(gemini: &cli_agents::GeminiConfig) -> Tier3Runner {
    Tier3Runner::Agy {
        bin: gemini.program.clone(),
        model: gemini.model.clone(),
    }
}

fn claude_cli(config: cli_agents::ClaudeConfig, instructions: &str) -> anyhow::Result<ClaudeCli> {
    let dir = config.work_dir.clone();
    tracing::info!(program = %config.program.display(), model = %config.model, effort = %config.effort, "claude cli");
    ClaudeCli::new(config, instructions)
        .with_context(|| format!("failed to prepare the claude work dir {}", dir.display()))
}

fn codex_cli(config: cli_agents::CodexConfig, instructions: &str) -> anyhow::Result<CodexCli> {
    let home = config.home.clone();
    tracing::info!(program = %config.program.display(), model = %config.model, effort = %config.effort, "codex cli");
    CodexCli::new(config, instructions)
        .with_context(|| format!("failed to prepare CODEX_HOME {}", home.display()))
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

/// MCP로 노출할 도구. `agent`·`project` 툴셋(할 일, 프로젝트 협업)은 에이전트 세션 안에서만 의미가 있어 뺀다.
fn mcp_tools(tools: &ToolRegistry) -> anyhow::Result<ToolRegistry> {
    let mut registry = ToolRegistry::new();
    for toolset in tools.toolsets() {
        if toolset.id != "agent" && toolset.id != "project" {
            registry = registry.with_toolset(toolset.clone())?;
        }
    }
    for source in tools.dynamic_sources() {
        registry = registry.with_dynamic_source(Arc::clone(source));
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
) -> anyhow::Result<(ToolRegistry, Arc<DynamicToolRegistry>)> {
    let playbooks = playbooks::load(&config.playbooks)
        .with_context(|| format!("failed to read playbooks in {}", config.playbooks.display()))?;
    tracing::info!(dir = %config.playbooks.display(), count = playbooks.len(), "playbooks");
    let dynamic_registry = Arc::new(DynamicToolRegistry::new(
        config.tools_dir.clone(),
        Arc::clone(android),
    ));
    tracing::info!(
        dir = %config.tools_dir.display(),
        count = dynamic_registry.list_records().len(),
        "dynamic script tools"
    );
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
        dynamic_tools::toolset(Arc::clone(&dynamic_registry)),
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
    if config.toolsets.iter().any(|id| id == "dynamic_tools") {
        let source: Arc<dyn DynamicToolSource> = Arc::clone(&dynamic_registry) as _;
        registry = registry.with_dynamic_source(source);
    }
    Ok((registry, dynamic_registry))
}

/// 에뮬레이터 자동 복구 재시도 간격(부팅 중 중복 실행 방지).
const EMULATOR_BOOT_COOLDOWN: Duration = Duration::from_secs(180);
const DEFAULT_ANDROID_AVD: &str = "PersonalAI_Android";

/// 안드로이드 게임 예약 실행 전 ADB 기기 연결 여부를 확인한다.
/// 기기가 꺼져 있으면 쿨다운 내에서 에뮬레이터를 자동 기동(복구)하고 이번 틱만 건너뛴다.
struct AndroidSchedulePreflight {
    android: Arc<AndroidCatalog>,
    preferred_avd: Option<String>,
    last_boot_attempt: tokio::sync::Mutex<Option<tokio::time::Instant>>,
}

impl AndroidSchedulePreflight {
    fn new(android: Arc<AndroidCatalog>, preferred_avd: Option<String>) -> Self {
        let preferred_avd = preferred_avd
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Self {
            android,
            preferred_avd,
            last_boot_attempt: tokio::sync::Mutex::new(None),
        }
    }

    async fn try_auto_start_emulator(&self) -> String {
        let mut last = self.last_boot_attempt.lock().await;
        if let Some(at) = *last
            && at.elapsed() < EMULATOR_BOOT_COOLDOWN
        {
            return "에뮬레이터 자동 부팅 대기 중이라 이번 주기를 건너뜁니다.".to_owned();
        }
        let avds = match self.android.emulators().await {
            Ok(avds) if !avds.is_empty() => avds,
            Ok(_) => {
                return "연결된 Android 기기와 사용 가능한 AVD가 없어 예약을 건너뜁니다."
                    .to_owned();
            }
            Err(error) => {
                return format!("AVD 목록 조회 실패로 예약을 건너뜁니다: {error}");
            }
        };
        let target = pick_avd(&avds, self.preferred_avd.as_deref());
        *last = Some(tokio::time::Instant::now());
        drop(last);
        match self.android.start_emulator(&target).await {
            Ok(()) => {
                tracing::info!(avd = %target, "auto-started Android emulator for scheduled run");
                format!(
                    "Android 기기가 없어 에뮬레이터 `{target}`를 자동 기동했습니다. 부팅 완료 후 다음 주기에 실행합니다."
                )
            }
            Err(error) => {
                tracing::warn!(avd = %target, %error, "failed to auto-start Android emulator");
                format!("에뮬레이터 `{target}` 자동 기동 실패로 예약을 건너뜁니다: {error}")
            }
        }
    }
}

fn pick_avd(avds: &[String], preferred: Option<&str>) -> String {
    if let Some(pref) = preferred
        && avds.iter().any(|a| a == pref)
    {
        return pref.to_owned();
    }
    if avds.iter().any(|a| a == DEFAULT_ANDROID_AVD) {
        return DEFAULT_ANDROID_AVD.to_owned();
    }
    avds.first().cloned().unwrap_or_default()
}

fn needs_android_device(schedule: &domain::schedule::Schedule) -> bool {
    let combined = format!("{} {}", schedule.name, schedule.prompt).to_ascii_lowercase();
    [
        "irpg_",
        "android_",
        "inflation-rpg",
        "air.infurerpgkuesuto",
        "인플레이션 rpg",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

#[async_trait::async_trait]
impl SchedulePreflight for AndroidSchedulePreflight {
    async fn skip_reason(&self, schedule: &domain::schedule::Schedule) -> Option<String> {
        if !needs_android_device(schedule) {
            return None;
        }
        match self.android.android_devices().await {
            Ok(devices) if !devices.is_empty() => None,
            Ok(_) => Some(self.try_auto_start_emulator().await),
            Err(error) => {
                tracing::warn!(%error, "android_devices failed; attempting emulator recovery");
                Some(self.try_auto_start_emulator().await)
            }
        }
    }
}

#[cfg(test)]
mod preflight_tests {
    use domain::{ids::ScheduleId, schedule::Schedule};

    use super::{needs_android_device, pick_avd};

    fn sample(name: &str, prompt: &str) -> Schedule {
        Schedule {
            id: ScheduleId::new("test"),
            name: name.into(),
            prompt: prompt.into(),
            interval_minutes: 1,
            daily_at: None,
            enabled: true,
            created_at: 0,
            next_run_at: 0,
            last_run_at: None,
            last_session_id: None,
        }
    }

    #[test]
    fn detects_android_game_schedules() {
        assert!(needs_android_device(&sample(
            "인플레이션 RPG 진행",
            "irpg_journal로 기록 확인"
        )));
        assert!(needs_android_device(&sample(
            "모바일 점검",
            "android_screenshot으로 확인"
        )));
        assert!(!needs_android_device(&sample(
            "아침 메일 정리",
            "오늘 온 메일 요약해줘"
        )));
    }

    #[test]
    fn picks_preferred_or_default_avd() {
        let avds = vec!["Pixel_Test".to_owned(), "PersonalAI_Android".to_owned()];
        assert_eq!(pick_avd(&avds, Some("Pixel_Test")), "Pixel_Test");
        assert_eq!(pick_avd(&avds, None), "PersonalAI_Android");
        assert_eq!(pick_avd(&avds, Some("Missing")), "PersonalAI_Android");
    }
}
