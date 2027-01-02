//! 인바운드 어댑터: REST, WebSocket, MCP.

mod brief;
mod browser;
mod calendar;
mod jobs;
mod ledger;
mod ledger_settle;
mod mail;
mod tokens;
mod devices;
mod error;
mod fs;
mod guard;
mod guide;
mod h264;
mod mcp;
mod projects;
mod push;
mod schedules;
mod screen;
mod self_heal;
mod sessions;
mod voice;
mod web;
mod widget;
mod ws;

use std::{future::Future, path::PathBuf, sync::Arc};

use agent::{
    ProjectService, PushService, Scheduler, SessionManager, ToolRegistry, calendar::CalendarService,
};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::{any, get, patch, post},
};
use domain::{
    device::{BrowserControl, DeviceCatalog, EmulatorControl},
    usage::{AccountUsage, UsageSource},
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

pub use brief::{Brief, Sources as BriefSources};
pub use calendar::{EventUpdateRequest, SnoozeRequest};
pub use devices::DeviceInput;
pub use fs::{CreateDirRequest, DirEntry, DirListing};
pub use guard::{GuardConfig, Tailnet, TailnetSlot};
pub use guide::{GameJournal, Guide, PlaySession, Playbook, PlaybookSummary};
pub use projects::{ProjectDetailInfo, ProjectSummary, ThreadInfo};
pub use schedules::ScheduleInfo;
pub use screen::ScreenMessage;
pub use sessions::{ImageUpload, SendMessageRequest, SessionInfo};
pub use ws::{ClientMessage, ServerMessage, WS_PROTOCOL};

/// 서버가 쓰는 유스케이스와 포트. 핸들러가 공유하는 상태이기도 하다.
#[derive(Clone)]
pub struct Services {
    /// 음성 인식. 파이썬 환경이 없으면 `None`.
    pub voice: Option<Arc<dyn domain::voice::Transcriber>>,
    pub sessions: Arc<SessionManager>,
    /// 프로젝트·스레드·아티팩트.
    pub projects: Arc<ProjectService>,
    /// 예약 실행(방치형 게임 보상 수령 등).
    pub schedules: Arc<Scheduler>,
    /// 캘린더(로컬 + Google 동기화)와 비서 알림.
    pub calendar: Arc<CalendarService>,
    /// 가계부(삼성카드 카톡 알림 OCR).
    pub ledger: Arc<::ledger::Ledger>,
    /// 가계부 대화의 모델 선택. 없으면 대화 없이 내역만 보여 준다.
    pub ledger_model: Option<Arc<dyn agent::RouterControl>>,
    /// 토큰 대시보드(Langfuse 조회). Langfuse 키가 없으면 `None`.
    pub tokens: Option<Arc<langfuse::service::TokenStats>>,
    /// 토큰 상담의 모델 선택. 없으면 대화 없이 숫자만 보여 준다.
    pub tokens_model: Option<Arc<dyn agent::RouterControl>>,
    /// 구직: 지원 기록과 구직 사이트 읽기.
    pub jobs: Arc<::jobs::JobService>,
    /// 구직 대화의 모델 선택. 없으면 대화 없이 기록만 보여 준다.
    pub jobs_model: Option<Arc<dyn agent::RouterControl>>,
    /// Peter 탭의 보고와 알림 설정.
    pub brief: Arc<Brief>,
    /// Gmail 읽기 연동.
    pub mail: Option<Arc<::mail::MailService>>,
    pub devices: Arc<dyn DeviceCatalog>,
    pub emulators: Arc<dyn EmulatorControl>,
    /// 내장 브라우저. `browser` 툴셋을 켜지 않았으면 `None`.
    pub browser: Option<Arc<dyn BrowserControl>>,
    /// 계정 사용량(예: Codex 플랜 한도). 없는 백엔드면 `None`.
    pub usage: Option<Arc<dyn UsageSource>>,
    /// 라우터 백엔드의 역할별 모델 선택. 라우터가 아니면 `None`.
    pub router: Option<Arc<dyn agent::RouterControl>>,
    /// `/mcp`로 노출할 도구. 세션에 묶인 `agent` 툴셋은 빼고 넘긴다.
    pub mcp_tools: ToolRegistry,
    /// 게임존이 읽는 게임·툴셋·플레이북 안내.
    pub guide: Arc<Guide>,
    /// Web Push(아이폰 PWA 알림). VAPID 키를 준비하지 못했으면 `None`.
    pub push: Option<Arc<PushService>>,
    /// 빌드된 웹 UI 폴더(`web/dist`). 있으면 API 밖의 경로를 이 폴더로 서빙한다.
    pub web_dist: Option<PathBuf>,
    /// 3단계 셀프힐링(Watchdog + Maintainer + 드레인 재시작). 테스트에서는 `None`.
    pub self_heal: Option<Arc<::self_heal::SelfHealService>>,
}

pub use ledger_settle::run_daily as run_ledger_settlements;
pub use ledger_settle::SessionJudge;

type AppState = Services;

/// `shutdown`이 끝날 때까지 요청을 처리한다.
pub async fn serve(
    listener: TcpListener,
    guard: GuardConfig,
    services: Services,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(guard, services))
        .with_graceful_shutdown(shutdown)
        .await
}

/// 서버 전체 라우터. 모든 경로는 Host/Origin 검증과 토큰 인증을 거친다.
pub fn router(guard: GuardConfig, services: Services) -> Router {
    let guard = Arc::new(guard);
    let mcp = mcp::service(services.mcp_tools.clone(), guard.allowed_hosts.clone());
    let web_dist = services.web_dist.clone();
    let mail_service = services.mail.clone();
    let brief_service = services.brief.clone();
    let api = Router::new()
        .route("/api/health", get(health))
        .route(
            "/api/voice/transcribe",
            post(voice::transcribe)
                .layer(axum::extract::DefaultBodyLimit::max(voice::MAX_AUDIO_BYTES)),
        )
        .route("/api/sessions", get(sessions::list))
        .route(
            "/api/sessions/{id}",
            axum::routing::delete(sessions::delete),
        )
        .route(
            "/api/sessions/{id}/messages",
            post(sessions::send_message)
                .layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/api/sessions/{id}/attachments/{attachment_id}",
            get(sessions::attachment),
        )
        .route("/api/sessions/{id}/cancel", post(sessions::cancel))
        .route("/api/sessions/{id}/changes", get(sessions::changes))
        .route(
            "/api/sessions/{id}/checkpoints/{commit}/restore",
            post(sessions::restore_checkpoint),
        )
        .route(
            "/api/sessions/{id}/changes/commit",
            post(sessions::commit_changes),
        )
        .route(
            "/api/sessions/{id}/changes/discard",
            post(sessions::discard_changes),
        )
        .route("/api/sessions/{id}/resolved", post(projects::resolve))
        .route("/api/sessions/{id}/context", get(projects::context))
        .route(
            "/api/sessions/{id}/context/fresh",
            post(projects::request_fresh),
        )
        .route(
            "/api/sessions/{id}/context/exclude",
            post(projects::exclude),
        )
        .route(
            "/api/sessions/{id}/context/promote",
            post(projects::promote),
        )
        .route(
            "/api/projects/{id}/memory-budget",
            post(projects::memory_budget),
        )
        .route(
            "/api/projects/{id}/memory/{item}",
            post(projects::memory_action),
        )
        .route("/api/projects", get(projects::list).post(projects::create))
        .route("/api/brief", get(brief::view))
        .route(
            "/api/brief/goals",
            get(brief::goals::list).post(brief::goals::update),
        )
        .route("/api/brief/deliveries", get(brief::deliveries))
        .route("/api/brief/wake", post(brief::update_wake))
        .route("/api/brief/dismiss", post(brief::dismiss))
        .route("/api/brief/reports", get(brief::reports))
        .route(
            "/api/brief/settings",
            get(brief::settings).put(brief::set_settings),
        )
        .route("/api/widget", get(widget::glance))
        .route("/api/widget/replies/{id}", get(widget::reply))
        .route("/api/peter", get(projects::chief))
        .route("/api/fs/dirs", get(fs::list).post(fs::create))
        .route(
            "/api/projects/{id}",
            get(projects::get)
                .patch(projects::update)
                .delete(projects::delete),
        )
        .route(
            "/api/projects/{id}/coordinator/clear",
            post(projects::clear_coordinator),
        )
        .route("/api/projects/{id}/threads", post(projects::start_thread))
        .route("/api/artifacts", get(projects::artifacts))
        .route(
            "/api/artifacts/{id}",
            get(projects::artifact).delete(projects::delete_artifact),
        )
        .route(
            "/api/artifacts/{id}/versions",
            get(projects::artifact_versions),
        )
        .route(
            "/api/artifacts/{id}/versions/{version}",
            get(projects::artifact_version),
        )
        .route(
            "/api/schedules",
            get(schedules::list).post(schedules::create),
        )
        .route(
            "/api/schedules/{id}",
            patch(schedules::update).delete(schedules::delete),
        )
        .route("/api/schedules/{id}/run", post(schedules::run))
        .route("/api/ledger", get(ledger::month))
        .route("/api/ledger/status", get(ledger::status))
        .route("/api/ledger/summary", get(ledger::summary))
        .route("/api/ledger/transactions", get(ledger::transactions))
        .route("/api/ledger/batches/{id}", get(ledger::batch))
        .route("/api/ledger/batches/{id}/undo", post(ledger::undo))
        .route("/api/ledger/talk", post(ledger::talk))
        .route(
            "/api/ledger/model",
            get(ledger::model).put(ledger::set_model),
        )
        .route("/api/tokens/summary", get(tokens::summary))
        .route("/api/tokens/talk", post(tokens::talk))
        .route("/api/tokens/model", get(tokens::model).put(tokens::set_model))
        .route("/api/jobs", get(jobs::overview))
        .route("/api/jobs/applications", post(jobs::add))
        .route(
            "/api/jobs/applications/{id}",
            get(jobs::item).patch(jobs::change).delete(jobs::remove),
        )
        .route("/api/jobs/applications/{id}/undo", post(jobs::undo))
        .route("/api/jobs/applications/{id}/open", post(jobs::open))
        .route("/api/jobs/applications/{id}/fill", post(jobs::fill))
        .route("/api/jobs/sync", post(jobs::sync))
        .route("/api/jobs/asks/{key}", post(jobs::answer))
        .route("/api/jobs/sites/{site}/login", post(jobs::login))
        .route("/api/jobs/sites/{site}/resume", axum::routing::put(jobs::set_site_resume))
        .route("/api/jobs/resumes/scan", post(jobs::scan_resumes))
        .route("/api/jobs/resumes/{id}", patch(jobs::change_resume))
        .route("/api/jobs/insights/{id}", patch(jobs::change_insight))
        .route("/api/jobs/usage", get(jobs::usage))
        .route("/api/jobs/talk", post(jobs::talk))
        .route("/api/jobs/model", get(jobs::model).put(jobs::set_model))
        .route("/api/ledger/reports", get(ledger::reports))
        .route("/api/ledger/reports/generate", post(ledger::generate_report))
        .route("/api/ledger/scan", post(ledger::scan))
        .route("/api/ledger/open-chat", post(ledger::open_chat))
        .route(
            "/api/ledger/transactions/{id}",
            patch(ledger::update).delete(ledger::delete),
        )
        .route("/api/calendar/calendars", get(calendar::calendars))
        .route(
            "/api/calendar/calendars/{id}",
            patch(calendar::update_calendar),
        )
        .route(
            "/api/calendar/events",
            get(calendar::events).post(calendar::create_event),
        )
        .route(
            "/api/calendar/events/{id}",
            get(calendar::event)
                .patch(calendar::update_event)
                .delete(calendar::delete_event),
        )
        .route("/api/calendar/undo/{id}", post(calendar::undo))
        .route("/api/calendar/sync", post(calendar::sync))
        .route(
            "/api/calendar/settings",
            get(calendar::settings).put(calendar::update_settings),
        )
        .route(
            "/api/calendar/reminders/missed",
            get(calendar::missed_reminders),
        )
        .route(
            "/api/calendar/reminders/{id}/snooze",
            post(calendar::snooze),
        )
        .route("/api/push/key", get(push::key))
        .route("/api/push/subscriptions", post(push::subscribe))
        .route("/api/push/unsubscribe", post(push::unsubscribe))
        .route("/api/push/test", post(push::test))
        .route("/api/usage", get(usage))
        .route("/api/usages", get(usages))
        .route("/api/status", get(status))
        .route("/api/router", get(router_roles).put(set_router_role))
        .route("/api/games", get(guide::games))
        .route("/api/games/{id}/status", get(guide::game_status))
        .route("/api/games/{id}/journal", get(guide::game_journal))
        .route("/api/games/{id}/sessions", get(guide::game_sessions))
        .route(
            "/api/games/{id}/strategy",
            get(guide::game_strategy).put(guide::set_game_strategy),
        )
        .route("/api/games/{id}/talk", post(guide::game_talk))
        .route("/api/games/{id}/restart", post(guide::game_restart))
        .route("/api/toolsets", get(guide::toolsets))
        .route("/api/playbooks", get(guide::playbooks))
        .route("/api/playbooks/{name}", get(guide::playbook))
        .route("/api/devices", get(devices::list))
        .route("/api/devices/{id}/input", post(devices::input))
        .route("/api/emulators", get(devices::emulators))
        .route("/api/emulators/{name}/start", post(devices::start_emulator))
        .route("/api/browser", get(browser::status))
        .route("/api/browser/start", post(browser::start))
        .route("/api/browser/navigate", post(browser::navigate))
        .route("/api/browser/resize", post(browser::resize))
        .route("/api/browser/focus", post(browser::focus))
        .route("/api/self-heal/status", get(self_heal::status))
        .route("/api/self-heal/reports/{id}", get(self_heal::report))
        .route("/api/self-heal/trigger", post(self_heal::trigger))
        .route("/api/self-heal/reset", post(self_heal::reset))
        .route("/api/admin/drain-restart", post(self_heal::drain_restart))
        .route("/ws/events", get(ws::events))
        .route("/ws/screen", get(screen::screen))
        .route("/ws/calendar", get(calendar::socket))
        .route_service("/mcp", mcp)
        .merge(mail::routes())
        .with_state(services)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&guard),
            guard::check,
        ))
        // 토큰 검사 밖: 웹 UI가 주소에 토큰 없이 열렸을 때 토큰을 받는다(Origin으로 검사).
        .merge(
            Router::new()
                .route("/api/token", post(guard::issue_token))
                .with_state(Arc::clone(&guard)),
        )
        // 토큰 검사 밖: Google 동의 화면이 돌아오는 곳(Host와 `state`로 검사).
        .merge(mail::callback_routes(Arc::clone(&guard), mail_service))
        // 토큰 검사 밖: 서비스 워커가 알림을 띄웠다고 알린다(Host로 검사).
        .merge(brief::received_routes(Arc::clone(&guard), brief_service));
    // 토큰 검사 밖: 빌드된 웹 UI(PWA 셸, 서비스 워커, manifest).
    let api = match web_dist {
        Some(root) => api.fallback_service(any(web::serve).with_state(web::WebDist::new(root))),
        None => api,
    };
    // 가장 바깥 계층: 허용된 Origin(Tauri WebView 등)의 교차 출처 요청과 OPTIONS 프리플라이트 처리.
    api.layer(middleware::from_fn_with_state(guard, guard::cors))
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

/// 공급자별 사용량(라우터면 Claude·Gemini 각각). 알 수 없으면 빈 목록.
async fn usages(State(state): State<AppState>) -> Json<Vec<AccountUsage>> {
    Json(match &state.usage {
        Some(source) => source.usages().await,
        None => Vec::new(),
    })
}

/// 모델 백엔드(CLI)의 실행 상태: 공급자별 최근 호출·오류·응답 시간·한도·버전. 모르면 빈 목록.
async fn status(State(state): State<AppState>) -> Json<Vec<domain::status::ProviderStatus>> {
    Json(match &state.usage {
        Some(source) => source.status().await,
        None => Vec::new(),
    })
}

/// 계정 사용량. 알 수 없으면 `null`.
async fn router_roles(State(state): State<AppState>) -> Response {
    match &state.router {
        Some(router) => Json(router.roles()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct RouterRoleChange {
    /// `think` 또는 `code`.
    role: String,
    /// 고를 모델의 `id`.
    model: String,
}

async fn set_router_role(
    State(state): State<AppState>,
    Json(change): Json<RouterRoleChange>,
) -> Response {
    let Some(router) = &state.router else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match router.select(&change.role, &change.model) {
        Ok(roles) => Json(roles).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

async fn usage(State(state): State<AppState>) -> Json<Option<AccountUsage>> {
    Json(match &state.usage {
        Some(source) => source.usage().await,
        None => None,
    })
}
