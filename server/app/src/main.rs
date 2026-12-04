//! 컴포지션 루트: 설정을 읽고 의존성을 조립해 서버를 띄운다.

mod config;
mod devices;

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use agent::{
    AgentConfig, AgentRuntime, BackendInfo, Clock, Scheduler, SessionManager, ToolRegistry,
    calendar::{CalendarService, current_time_line},
    system_prompt, tools,
};
use anyhow::Context;
use codex::CodexBackend;
use device_android::{AndroidCatalog, AndroidSdk};
use device_browser::Browser;
use device_windows::WindowsDesktop;
use domain::{calendar::CalendarRemote, session::SessionStore, tool::Toolset, usage::UsageSource};
use gmail::GmailClient;
use google_calendar::GoogleCalendarClient;
use llm::anthropic::AnthropicProvider;
use store_sqlite::SqliteStore;
use tracing_subscriber::EnvFilter;

use crate::{
    config::{Backend, Config},
    devices::Devices,
};

/// 예약 실행 시각이 되었는지 확인하는 주기.
const SCHEDULE_CHECK_PERIOD: Duration = Duration::from_secs(30);
/// 일정 알림 시각이 되었는지 확인하는 주기.
const REMINDER_CHECK_PERIOD: Duration = Duration::from_secs(60);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, config.port));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("failed to bind {address}"))?;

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
    }
    tracing::info!("Peter listening on http://{address}");
    tracing::info!("web UI: {}/#token={}", config.web_origin, config.token);

    let guard = config.guard();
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
    let tools = build_tools(&config, &android, &browser, &calendar)?;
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
    // 브라우저는 `browser` 툴셋을 켰을 때만 화면 패널에 보여준다.
    let browser = config
        .toolsets
        .iter()
        .any(|id| id == "browser")
        .then_some(browser);
    let (sessions, usage) = build_sessions(config, tools, Arc::clone(&store))?;
    let sessions = Arc::new(sessions);
    let schedules = Arc::new(Scheduler::new(Arc::clone(&sessions), db));
    tokio::spawn(Arc::clone(&schedules).run(SCHEDULE_CHECK_PERIOD));
    tokio::spawn(Arc::clone(&calendar).run_sync());
    tokio::spawn(Arc::clone(&calendar).run_reminders(REMINDER_CHECK_PERIOD));
    let services = api::Services {
        calendar,
        sessions,
        schedules,
        devices: Arc::new(Devices {
            android: Arc::clone(&android),
            browser: browser.clone(),
        }),
        emulators: android as _,
        browser: browser.map(|browser| browser as _),
        usage,
        guide,
    };
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let result = api::serve(listener, guard, services, shutdown)
        .await
        .context("server error");
    store.flush();
    result
}

fn build_sessions(
    config: Config,
    tools: ToolRegistry,
    store: Arc<dyn SessionStore>,
) -> anyhow::Result<(SessionManager, Option<Arc<dyn UsageSource>>)> {
    let instructions = system_prompt(&tools);
    let zone = config.time_zone;
    let clock: Clock = Arc::new(move || current_time_line(zone, chrono::Utc::now()));
    Ok(match config.backend {
        Backend::Codex(codex) => {
            let home = codex.home.clone();
            let backend = CodexBackend::new(codex, tools, instructions)
                .with_context(|| format!("failed to prepare CODEX_HOME {}", home.display()))?;
            let usage = backend.usage_source();
            (
                SessionManager::new(backend, store).with_clock(clock),
                Some(usage),
            )
        }
        Backend::Anthropic(anthropic) => {
            let info = BackendInfo {
                backend: "anthropic".into(),
                model: anthropic.model.clone(),
            };
            let runtime = AgentRuntime {
                provider: Arc::new(AnthropicProvider::new(anthropic)),
                tools,
                config: AgentConfig {
                    system_prompt: instructions,
                    max_iterations: config.max_iterations,
                },
                info,
            };
            (SessionManager::new(runtime, store).with_clock(clock), None)
        }
    })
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

/// 설정에서 켠 툴셋만 등록한다.
fn build_tools(
    config: &Config,
    android: &Arc<AndroidCatalog>,
    browser: &Arc<Browser>,
    calendar: &Arc<CalendarService>,
) -> anyhow::Result<ToolRegistry> {
    let playbooks = playbooks::load(&config.playbooks)
        .with_context(|| format!("failed to read playbooks in {}", config.playbooks.display()))?;
    tracing::info!(dir = %config.playbooks.display(), count = playbooks.len(), "playbooks");
    let mut available = vec![
        // 기본 툴셋(Gmail은 아래에서 인증값이 있을 때 더하고, debug는 AGENT_TOOLSETS로 켠다).
        tools::agent_toolset(),
        device_android::toolset(Arc::clone(android)),
        device_windows::toolset(Arc::new(WindowsDesktop::new())),
        device_browser::toolset(Arc::clone(browser)),
        playbooks::toolset(config.playbooks.clone(), &playbooks),
        rankingdak::toolset(Arc::clone(android)),
        inflation_rpg::toolset(
            Arc::clone(android),
            config.db.with_file_name("inflation-rpg-journal.md"),
        ),
        tools::debug_toolset(),
        calendar::toolset(Arc::clone(calendar)),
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
    Ok(registry)
}
