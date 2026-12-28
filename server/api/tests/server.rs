//! 실제 TCP 포트에 서버를 띄워 인증과 WebSocket 연결을 확인한다.
#![allow(clippy::unwrap_used)]

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use agent::{
    Scheduler, SessionManager, ToolRegistry, calendar::CalendarService, testing::ScriptedFactory,
};
use api::{GuardConfig, ScheduleInfo, ServerMessage, Services, SessionInfo, WS_PROTOCOL};
use async_trait::async_trait;
use domain::{
    calendar::{
        CalendarNotice, CalendarSettingsView, CalendarView, EventChange, EventList, SyncState,
    },
    device::{
        CaptureOptions, Device, DeviceCatalog, DeviceError, DeviceInfo, EmulatorControl, Frame,
        Platform, Point,
    },
    event::{AgentEvent, MessageFrom, SessionEvent},
    game::{GameStatus, GameStatusSource},
    ids::DeviceId,
};
use futures_util::{SinkExt, StreamExt};
use store_sqlite::SqliteStore;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const TOKEN: &str = "test-token";

/// 탭만 기록하는 가짜 디바이스 하나.
#[derive(Default)]
struct FakeDevice {
    taps: Mutex<Vec<Point>>,
    typed: Mutex<String>,
}

#[async_trait]
impl Device for FakeDevice {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId::new("fake-1"),
            platform: Platform::Android,
            name: "Fake".into(),
        }
    }

    async fn capture(&self, _options: CaptureOptions) -> Result<Frame, DeviceError> {
        Err(DeviceError::Failed("no screen".into()))
    }

    async fn tap(&self, at: Point) -> Result<(), DeviceError> {
        self.taps.lock().unwrap().push(at);
        Ok(())
    }

    async fn swipe(&self, _from: Point, _to: Point, _ms: u32) -> Result<(), DeviceError> {
        Ok(())
    }

    async fn press_key(&self, key: &str) -> Result<(), DeviceError> {
        Err(DeviceError::InvalidInput(format!("unknown key `{key}`")))
    }

    async fn type_text(&self, text: &str) -> Result<(), DeviceError> {
        self.typed.lock().unwrap().push_str(text);
        Ok(())
    }
}

#[derive(Default)]
struct FakeDevices {
    device: Arc<FakeDevice>,
}

#[async_trait]
impl DeviceCatalog for FakeDevices {
    async fn devices(&self) -> Result<Vec<Arc<dyn Device>>, DeviceError> {
        Ok(vec![Arc::clone(&self.device) as Arc<dyn Device>])
    }
}

#[async_trait]
impl EmulatorControl for FakeDevices {
    async fn emulators(&self) -> Result<Vec<String>, DeviceError> {
        Ok(vec!["Pixel".into()])
    }

    async fn start_emulator(&self, name: &str) -> Result<(), DeviceError> {
        Err(DeviceError::NotFound(format!(
            "AVD `{name}` does not exist"
        )))
    }
}

async fn spawn_server() -> SocketAddr {
    spawn_server_with(Arc::new(FakeDevices::default())).await
}

async fn spawn_server_with(devices: Arc<FakeDevices>) -> SocketAddr {
    spawn_server_full(devices, Arc::default()).await
}

async fn spawn_server_full(devices: Arc<FakeDevices>, guide: Arc<api::Guide>) -> SocketAddr {
    spawn_server_extras(devices, guide, Extras::default()).await
}

/// 기본 테스트 서버에 더할 것: 정적 웹 UI, Web Push, Tailnet.
#[derive(Default)]
struct Extras {
    brief_path: Option<std::path::PathBuf>,
    web_dist: Option<std::path::PathBuf>,
    push: Option<Arc<agent::PushService>>,
    tailnet: Option<api::Tailnet>,
    tokens: Option<Arc<langfuse::service::TokenStats>>,
    voice: Option<Arc<dyn domain::voice::Transcriber>>,
}

async fn spawn_server_extras(
    devices: Arc<FakeDevices>,
    guide: Arc<api::Guide>,
    extras: Extras,
) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let guard = GuardConfig {
        token: TOKEN.into(),
        allowed_hosts: vec![address.to_string()],
        allowed_origins: vec!["http://localhost:5173".into()],
        tailnet: Arc::new(std::sync::RwLock::new(extras.tailnet)),
    };
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let sessions = Arc::new(SessionManager::new(
        ScriptedFactory::always("pong"),
        Arc::clone(&store) as _,
    ));
    let calendar = Arc::new(
        CalendarService::new(
            Arc::clone(&store) as _,
            Arc::clone(&store) as _,
            None,
            chrono_tz::Asia::Seoul,
        )
        .unwrap(),
    );
    let projects = Arc::new(agent::ProjectService::new(Arc::clone(&store) as _));
    projects.attach(Arc::clone(&sessions));
    tokio::spawn(Arc::clone(&projects).run_relay());
    let ledger = Arc::new(ledger::Ledger::in_memory(ledger::Config::default()).unwrap());
    let jobs = Arc::new(jobs::JobService::new(Arc::new(jobs::Store::in_memory().unwrap()), None).unwrap());
    let brief = Arc::new(api::Brief::open(
        extras.brief_path.unwrap_or_else(|| {
            std::env::temp_dir().join(format!("peter-brief-{}.json", address.port()))
        }),
        api::BriefSources {
            projects: Arc::clone(&projects),
            calendar: Arc::clone(&calendar),
            ledger: Arc::clone(&ledger),
            jobs: Arc::clone(&jobs),
            usage: None,
            mail: None,
            coding: None,
        },
    ));
    let services = Services {
        voice: extras.voice.clone(),
        projects,
        calendar,
        ledger,
        ledger_model: None,
        tokens: extras.tokens,
        tokens_model: None,
        jobs,
        brief,
        jobs_model: None,
        mail: None,
        schedules: Arc::new(Scheduler::new(Arc::clone(&sessions), store)),
        sessions,
        devices: Arc::clone(&devices) as _,
        emulators: devices as _,
        browser: None,
        usage: None,
        router: None,
        mcp_tools: ToolRegistry::new()
            .with_toolset(agent::tools::debug_toolset())
            .unwrap(),
        guide,
        push: extras.push,
        web_dist: extras.web_dist,
        self_heal: None,
    };
    tokio::spawn(api::serve(
        listener,
        guard,
        services,
        std::future::pending(),
    ));
    address
}

async fn connect_events(
    address: SocketAddr,
    query: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut request = format!("ws://{address}/ws/events{query}")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_str(&format!("{WS_PROTOCOL}, bearer.{TOKEN}")).unwrap(),
    );
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

/// `turn_finished`가 올 때까지 세션 이벤트를 모은다.
async fn collect_turn<S>(socket: &mut S) -> Vec<SessionEvent>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let mut events = Vec::new();
    loop {
        if let ServerMessage::Event(event) = next_server_message(socket).await {
            let done = matches!(event.event, AgentEvent::TurnFinished { .. });
            events.push(event);
            if done {
                return events;
            }
        }
    }
}

/// 기본 프로젝트(목록을 처음 보면 생긴다).
async fn default_project(http: &reqwest::Client, base: &str) -> domain::project::Project {
    let list: Vec<api::ProjectSummary> = http
        .get(format!("{base}/api/projects"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    list.into_iter()
        .map(|item| item.project)
        .find(|project| project.is_default)
        .expect("a default project")
}

/// 기본 프로젝트에 스레드를 띄우고 그 세션 id를 돌려준다.
async fn start_thread(http: &reqwest::Client, base: &str, brief: &str) -> domain::ids::SessionId {
    let project = default_project(http, base).await;
    let started: serde_json::Value = http
        .post(format!("{base}/api/projects/{}/threads", project.id))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "brief": brief }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    domain::ids::SessionId::new(started["id"].as_str().unwrap())
}

struct FakeVoice;

#[async_trait::async_trait]
impl domain::voice::Transcriber for FakeVoice {
    async fn transcribe(&self, audio: Vec<u8>) -> Result<domain::voice::Transcript, String> {
        Ok(domain::voice::Transcript {
            text: format!("{}바이트를 받아 적었습니다", audio.len()),
            audio_ms: 1500,
        })
    }
}

#[tokio::test]
async fn voice_transcribe_needs_a_transcriber_and_a_token() {
    let http = reqwest::Client::new();
    let off = spawn_server().await;
    let url = format!("http://{off}/api/voice/transcribe");
    let missing = http.post(&url).bearer_auth(TOKEN).body(vec![1u8, 2, 3]).send().await.unwrap();
    assert_eq!(missing.status(), 503);

    let on = spawn_server_extras(
        Arc::new(FakeDevices::default()),
        Arc::default(),
        Extras {
            voice: Some(Arc::new(FakeVoice)),
            ..Extras::default()
        },
    )
    .await;
    let url = format!("http://{on}/api/voice/transcribe");
    let anonymous = http.post(&url).body(vec![1u8, 2, 3]).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    let empty = http.post(&url).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(empty.status(), 400);
    let reply: serde_json::Value = http
        .post(&url)
        .bearer_auth(TOKEN)
        .header("content-type", "audio/webm")
        .body(vec![0u8; 5])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["text"], "5바이트를 받아 적었습니다");
    assert_eq!(reply["audio_ms"], 1500);
}

#[tokio::test]
async fn voice_messages_keep_their_length() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");
    let default = default_project(&http, &base).await;
    let session = default.coordinator.expect("a coordinator");
    let mut socket = connect_events(address, &format!("?session={session}")).await;
    next_server_message(&mut socket).await; // hello
    let status = http
        .post(format!("{base}/api/sessions/{session}/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "text": "음성으로 보냄", "voice_ms": 12000 }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 202);
    let events = collect_turn(&mut socket).await;
    assert!(matches!(
        &events[0].event,
        AgentEvent::UserMessage { text, voice_ms: Some(12000), .. } if text == "음성으로 보냄"
    ));
}

#[tokio::test]
async fn chat_round_trip_and_replay_from_last_seq() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let session = default_project(&http, &base).await.coordinator.unwrap();
    let mut socket = connect_events(address, &format!("?session={session}")).await;
    assert!(matches!(
        next_server_message(&mut socket).await,
        ServerMessage::Hello { .. }
    ));

    let status = http
        .post(format!("{base}/api/sessions/{session}/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "text": "ping" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 202);

    let events = collect_turn(&mut socket).await;
    assert!(matches!(&events[0].event, AgentEvent::UserMessage { text, .. } if text == "ping"));
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, AgentEvent::TextDelta { text } if text == "pong"))
    );

    // 끊겼다 다시 연결하면 last_seq 이후 이벤트만 다시 받는다.
    let last = events.len() as u64;
    let mut replay = connect_events(
        address,
        &format!("?session={session}&last_seq={}", last - 1),
    )
    .await;
    next_server_message(&mut replay).await; // hello
    let ServerMessage::Event(event) = next_server_message(&mut replay).await else {
        panic!("expected event");
    };
    assert_eq!(event.seq, last);
}

#[tokio::test]
async fn projects_hold_several_folders() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");
    let first = std::env::temp_dir();
    let second = std::env::current_dir().unwrap();
    let project: domain::project::Project = http
        .post(format!("{base}/api/projects"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "name": "multi", "folders": [first, second, first] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        project.folders,
        vec![first.display().to_string(), second.display().to_string()]
    );
    assert!(!project.is_default);
    // 없는 폴더는 거절한다.
    let response = http
        .post(format!("{base}/api/projects"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "name": "bad", "folders": ["/no/such/folder"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    // 기본 프로젝트는 지울 수 없다.
    let default = default_project(&http, &base).await;
    let response = http
        .delete(format!("{base}/api/projects/{}", default.id))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
}

#[tokio::test]
async fn sessions_are_listed_and_deleted() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");
    let thread = start_thread(&http, &base, "hello").await;
    let default = default_project(&http, &base).await;

    let list: Vec<SessionInfo> = http
        .get(format!("{base}/api/sessions"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // 기본 프로젝트의 코디네이터와 스레드.
    assert_eq!(list.len(), 2);
    let created = list.iter().find(|session| session.id == thread).unwrap();
    assert_eq!(
        (created.backend.as_str(), created.model.as_str()),
        ("test", "scripted")
    );
    assert_eq!(created.project.as_ref(), Some(&default.id));
    assert_eq!(created.role, Some(domain::project::ProjectRole::Thread));

    let url = format!("{base}/api/sessions/{thread}");
    let delete = |url: String| http.delete(url).bearer_auth(TOKEN).send();
    assert_eq!(delete(url.clone()).await.unwrap().status(), 204);
    assert_eq!(delete(url).await.unwrap().status(), 404);

    let usage = http
        .get(format!("{base}/api/usage"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(usage, "null");
}

#[tokio::test]
async fn a_thread_reports_to_its_project_coordinator() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");
    let project: domain::project::Project = http
        .post(format!("{base}/api/projects"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "name": "demo", "instructions": "be brief" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let coordinator = project.coordinator.clone().unwrap();
    let mut socket = connect_events(address, &format!("?session={coordinator}")).await;
    next_server_message(&mut socket).await; // hello

    let started = http
        .post(format!("{base}/api/projects/{}/threads", project.id))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "title": "Fix login", "brief": "fix it" }))
        .send()
        .await
        .unwrap();
    assert_eq!(started.status(), 201);

    // 스레드 턴이 끝나면 코디네이터가 결과를 메시지로 받고 턴을 돈다.
    let events = collect_turn(&mut socket).await;
    assert!(matches!(
        &events[0].event,
        AgentEvent::UserMessage { text, from: Some(MessageFrom::Peter), .. } if text.starts_with("Fix login")
    ));

    let detail: api::ProjectDetailInfo = http
        .get(format!("{base}/api/projects/{}", project.id))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail.threads.len(), 1);
    assert_eq!(detail.threads[0].title.as_deref(), Some("Fix login"));

    let list: Vec<SessionInfo> = http
        .get(format!("{base}/api/sessions"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // 코디네이터와 스레드가 이 프로젝트에 속한다.
    assert_eq!(
        list.iter()
            .filter(|session| session.project.as_ref() == Some(&project.id))
            .count(),
        2
    );
}

#[tokio::test]
async fn unknown_session_is_not_found() {
    let address = spawn_server().await;
    let status = reqwest::Client::new()
        .post(format!("http://{address}/api/sessions/nope/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "text": "hi" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 404);
}

#[tokio::test]
async fn ledger_reports_list_is_empty_and_only_finished_days_can_be_settled() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let list: serde_json::Value = http
        .get(format!("http://{address}/api/ledger/reports"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list, serde_json::json!([]));
    let future = ledger::seoul_today().to_string();
    for date in [future.as_str(), "nope"] {
        let status = http
            .post(format!("http://{address}/api/ledger/reports/generate?date={date}"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 400, "{date}");
    }
}

#[tokio::test]
async fn brief_goals_share_one_revision_and_keep_history_out_of_the_overview() {
    use serde_json::{Value, json};
    let dir = std::env::temp_dir().join(format!(
        "peter-goals-http-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_micros()
    ));
    std::fs::create_dir(&dir).unwrap();
    let server = async || {
        spawn_server_extras(
            Arc::default(),
            Arc::default(),
            Extras {
                brief_path: Some(dir.join("brief.json")),
                ..Extras::default()
            },
        )
        .await
    };
    let address = server().await;
    let http = reqwest::Client::new();
    let url = format!("http://{address}/api/brief/goals");
    assert_eq!(http.get(&url).send().await.unwrap().status(), 401);
    let get = async |address: SocketAddr, suffix: &str| -> Value {
        http.get(format!("http://{address}/api/brief{suffix}"))
            .bearer_auth(TOKEN)
            .send().await.unwrap().json().await.unwrap()
    };
    let empty = get(address, "/goals").await;
    assert_eq!(empty["goals"], json!([]));
    let post = async |revision: u32, change: Value| {
        http.post(&url).bearer_auth(TOKEN)
            .json(&json!({ "date": empty["date"], "revision": revision, "change": change }))
            .send().await.unwrap()
    };
    let create = json!({"action":"create", "title":"운동", "category":"건강", "next":"10분 걷기", "target":2});
    assert_eq!(post(0, create.clone()).await.status(), 200);
    assert_eq!(post(0, create).await.status(), 409);
    let edit = json!({"action":"edit", "id":1, "title":"걷기", "category":"운동", "next":"개인 기록"});
    // 횟수 입력이 없던 버전으로 수정해도 새 버전에서 정한 횟수를 잃지 않는다.
    assert_eq!(post(1, edit.clone()).await.status(), 200);
    assert_eq!(get(address, "/goals").await["goals"][0]["target"], 2);
    let advance = json!({"action":"advance", "id":1, "next":"15분 걷기", "defer":false});
    assert_eq!(post(2, advance.clone()).await.status(), 200);
    assert_eq!(post(2, advance).await.status(), 409);
    let second = server().await;
    let view = get(second, "").await;
    assert_eq!(view["goal"]["next"], "15분 걷기");
    assert!(!view.to_string().contains("개인 기록"));
    assert_eq!(get(second, "/goals").await["goals"][0]["history"][0]["text"], "개인 기록");
    assert_eq!(post(3, json!({"action":"finish", "id":1})).await.status(), 200);
    assert!(get(second, "").await["goal"].is_null());
    assert_eq!(get(second, "/reports").await, json!([]));
    let finished = get(second, "/goals").await;
    assert_eq!(finished["undo"], 1);
    assert_eq!(finished["goals"][0]["steps"], 2);
    let undo = json!({"action":"undo", "id":1});
    assert_eq!(post(3, undo.clone()).await.status(), 409);
    assert_eq!(post(4, undo.clone()).await.status(), 200);
    assert_eq!(post(5, undo.clone()).await.status(), 409);
    let restored = get(second, "/goals").await;
    assert_eq!(restored["goals"][0]["next"], "15분 걷기");
    assert_eq!(restored["goals"][0]["steps"], 1);
    assert!(restored["undo"].is_null());
    let mut clear = edit;
    clear["target"] = Value::Null;
    assert_eq!(post(5, clear).await.status(), 200);
    assert!(get(second, "/goals").await["goals"][0]["target"].is_null());
    assert_eq!(post(6, json!({"action":"complete", "id":1})).await.status(), 200);
    let closed = get(second, "/goals").await;
    assert_eq!(closed["goals"][0]["steps"], 1);
    assert_eq!(closed["undo"], 1);
    assert_eq!(post(7, undo).await.status(), 200);
    std::fs::remove_file(dir.join("brief.goals.json")).unwrap();
    std::fs::remove_file(dir.join("brief.goals.lock")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

/// Peter 탭은 빈 서버에서도 한 장을 주고, 알림 설정은 시각이 맞을 때만 저장한다.
#[tokio::test]
async fn brief_gives_a_page_and_saves_only_valid_settings() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let get = async |path: &str| -> serde_json::Value {
        let url = format!("http://{address}{path}");
        http.get(url).bearer_auth(TOKEN).send().await.unwrap().json().await.unwrap()
    };
    let view = get("/api/brief").await;
    assert!(!view["headline"].as_str().unwrap().is_empty());
    assert_eq!(view["asks"], serde_json::json!([]));
    assert_eq!(view["problems"], serde_json::json!([]));
    assert_eq!(view["coding"], serde_json::json!([]));
    assert_eq!(get("/api/brief/reports").await, serde_json::json!([]));

    assert!(view["wake_at"].is_null());
    assert_eq!(view["wake_pending"], false);
    let mut settings = get("/api/brief/settings").await;
    assert_eq!(settings["fallback_time"], "12:00");
    settings["pc_wake"] = true.into();
    settings["fallback_time"] = "12:75".into();
    let invalid = http.put(format!("http://{address}/api/brief/settings"))
        .bearer_auth(TOKEN).json(&settings).send().await.unwrap();
    assert_eq!(invalid.status(), 400);
    settings["fallback_time"] = "13:15".into();
    for (time, status) in [("25:00", 400), ("08:10", 200)] {
        settings["time"] = time.into();
        let answer = http
            .put(format!("http://{address}/api/brief/settings"))
            .bearer_auth(TOKEN)
            .json(&settings)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), status, "{time}");
    }
    let saved = get("/api/brief/settings").await;
    assert_eq!(saved["time"], "08:10");
    assert_eq!(saved["pc_wake"], true);
    assert_eq!(saved["fallback_time"], "13:15");
    assert_eq!(saved["wake_from"], "06:00");
    assert_eq!(get("/api/brief/deliveries").await, serde_json::json!([]));
    let wake = get("/api/brief").await["wake"].clone();
    let date = &wake["date"];
    let post = async |change: serde_json::Value| {
        http.post(format!("http://{address}/api/brief/wake"))
            .bearer_auth(TOKEN).json(&change).send().await.unwrap().status()
    };
    assert_eq!(post(serde_json::json!({"date":"2000-01-01","action":"awake"})).await,409);
    assert_eq!(post(serde_json::json!({"date":date,"action":"awake"})).await,200);
    let view=get("/api/brief").await;
    assert_eq!(view["wake"]["manual"],true);
    assert!(view["wake_at"].is_number());
    assert_eq!(post(serde_json::json!({"date":date,"action":"rest"})).await,200);
    let view=get("/api/brief").await;
    assert!(view["wake_at"].is_null());
    assert!(view["wake"]["paused_until"].is_number());
    assert_eq!(post(serde_json::json!({"date":date,"action":"resume"})).await,200);
    assert!(get("/api/brief").await["wake"]["paused_until"].is_null());
    settings["pc_wake"]=false.into();
    assert!(http.put(format!("http://{address}/api/brief/settings")).bearer_auth(TOKEN)
        .json(&settings).send().await.unwrap().status().is_success());
    assert!(get("/api/brief").await["wake"].is_null());
    assert_eq!(post(serde_json::json!({"date":date,"action":"awake"})).await,409);
}

/// 토큰 집계는 Langfuse 키가 없으면 404, 있으면 기간별 집계를 주고 키도 기록 본문도 담지 않는다.
#[tokio::test]
async fn token_summary_needs_langfuse_and_never_leaks_bodies() {
    struct Source;

    #[async_trait::async_trait]
    impl langfuse::service::Source for Source {
        async fn observations(
            &self,
            kind: &str,
            _: chrono::DateTime<chrono::Utc>,
            _: chrono::DateTime<chrono::Utc>,
        ) -> Result<Vec<serde_json::Value>, String> {
            if kind != "GENERATION" {
                return Ok(Vec::new());
            }
            let at = (chrono::Utc::now() - chrono::Duration::minutes(30)).format("%Y-%m-%dT%H:%M:%S.000Z").to_string();
            Ok(vec![serde_json::json!({
                "traceId": "t", "startTime": at, "model": "gemini-4-neon-medium",
                "input": "비밀 본문", "output": "비밀 답",
                "usageDetails": {"input": 100, "cache_read_input_tokens": 900, "output": 7},
                "metadata": {"role": "thread", "provider": "gemini", "turn_kind": "fresh"},
            })])
        }
    }

    let http = reqwest::Client::new();
    let none = spawn_server().await;
    let status = http.get(format!("http://{none}/api/tokens/summary")).bearer_auth(TOKEN).send().await.unwrap().status();
    assert_eq!(status, 404);

    let address = spawn_server_extras(
        Arc::new(FakeDevices::default()),
        Arc::default(),
        Extras { tokens: Some(Arc::new(langfuse::service::TokenStats::with_source(Arc::new(Source)))), ..Extras::default() },
    )
    .await;
    let response = http.get(format!("http://{address}/api/tokens/summary?range=7d")).bearer_auth(TOKEN).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    assert!(!text.contains("비밀"), "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["range"], "7d");
    assert_eq!(body["totals"]["prompt"], 1000);
    assert_eq!(body["totals"]["output"], 7);
    assert_eq!(body["roles"][0]["role"], "thread");
    assert!(body["totals"]["cost"].is_null());
    let bad = http.get(format!("http://{address}/api/tokens/summary?range=1y")).bearer_auth(TOKEN).send().await.unwrap().status();
    assert_eq!(bad, 400);
    // 상담은 상담 모델이 붙어 있어야 열린다.
    let talk = http.post(format!("http://{address}/api/tokens/talk")).bearer_auth(TOKEN).send().await.unwrap().status();
    assert_eq!(talk, 404);
}

#[tokio::test]
async fn router_roles_are_absent_without_a_router_backend() {
    let address = spawn_server().await;
    let client = reqwest::Client::new();
    let get = client
        .get(format!("http://{address}/api/router"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(get.status(), 404);
    let put = client
        .put(format!("http://{address}/api/router"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "role": "think", "model": "x" }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 404);
}

#[tokio::test]
async fn websocket_sends_hello_and_answers_ping() {
    let address = spawn_server().await;
    let mut request = format!("ws://{address}/ws/events")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_str(&format!("{WS_PROTOCOL}, bearer.{TOKEN}")).unwrap(),
    );

    let (mut socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert_eq!(
        response.headers().get("sec-websocket-protocol").unwrap(),
        WS_PROTOCOL
    );

    let hello = next_server_message(&mut socket).await;
    assert!(matches!(hello, ServerMessage::Hello { .. }));

    socket
        .send(Message::text(r#"{"type":"ping","nonce":7}"#))
        .await
        .unwrap();
    let pong = next_server_message(&mut socket).await;
    assert!(matches!(pong, ServerMessage::Pong { nonce: 7 }));
}

#[tokio::test]
async fn websocket_without_token_is_rejected() {
    let address = spawn_server().await;
    let mut request = format!("ws://{address}/ws/events")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_static(WS_PROTOCOL),
    );

    let error = tokio_tungstenite::connect_async(request).await.unwrap_err();
    assert!(
        error.to_string().contains("401"),
        "unexpected error: {error}"
    );
}

async fn next_server_message<S>(socket: &mut S) -> ServerMessage
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let message = socket.next().await.unwrap().unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

#[tokio::test]
async fn lists_devices_and_forwards_human_input() {
    let devices = Arc::new(FakeDevices::default());
    let address = spawn_server_with(Arc::clone(&devices)).await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let list: Vec<DeviceInfo> = http
        .get(format!("{base}/api/devices"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list[0].id.as_str(), "fake-1");

    let post = |path: &str, body: serde_json::Value| {
        http.post(format!("{base}{path}"))
            .bearer_auth(TOKEN)
            .json(&body)
            .send()
    };
    let tap = post(
        "/api/devices/fake-1/input",
        serde_json::json!({ "type": "tap", "at": { "x": 10, "y": 20 } }),
    );
    assert_eq!(tap.await.unwrap().status(), 204);
    assert_eq!(
        *devices.device.taps.lock().unwrap(),
        vec![Point { x: 10, y: 20 }]
    );

    let text = post(
        "/api/devices/fake-1/input",
        serde_json::json!({ "type": "text", "text": "hi" }),
    );
    assert_eq!(text.await.unwrap().status(), 204);
    assert_eq!(*devices.device.typed.lock().unwrap(), "hi");

    let bad_key = post(
        "/api/devices/fake-1/input",
        serde_json::json!({ "type": "key", "key": "nope" }),
    );
    assert_eq!(bad_key.await.unwrap().status(), 400);

    let missing = post(
        "/api/devices/other/input",
        serde_json::json!({ "type": "key", "key": "back" }),
    );
    assert_eq!(missing.await.unwrap().status(), 404);

    let start = post("/api/emulators/Nope/start", serde_json::json!({}));
    assert_eq!(start.await.unwrap().status(), 404);
}

/// MCP 요청 하나를 보내고 JSON-RPC 응답을 돌려준다.
async fn mcp_call(base: &str, token: Option<&str>, body: serde_json::Value) -> reqwest::Response {
    let mut request = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .json(&body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn mcp_lists_and_calls_registry_tools() {
    let address = spawn_server().await;
    let base = format!("http://{address}");

    let unauthorized = mcp_call(
        &base,
        None,
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )
    .await;
    assert_eq!(unauthorized.status(), 401);

    let initialize: serde_json::Value = mcp_call(
        &base,
        Some(TOKEN),
        serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(initialize["result"]["serverInfo"]["name"], "agent-server");

    let list: serde_json::Value = mcp_call(
        &base,
        Some(TOKEN),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
    .await
    .json()
    .await
    .unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["echo", "sleep"]);

    let call: serde_json::Value = mcp_call(
        &base,
        Some(TOKEN),
        serde_json::json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "echo", "arguments": {"text": "hi"}}
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(call["result"]["isError"], false);
    assert_eq!(call["result"]["content"][0]["text"], "hi");
}

#[tokio::test]
async fn schedules_are_created_run_updated_and_deleted() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let created: ScheduleInfo = http
        .post(format!("{base}/api/schedules"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "name": "보상", "prompt": "ping", "interval_minutes": 240 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(created.schedule.enabled);
    let id = created.schedule.id.as_str().to_owned();

    let ran: ScheduleInfo = http
        .post(format!("{base}/api/schedules/{id}/run"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = ran.schedule.last_session_id.unwrap();
    let sessions: Vec<SessionInfo> = http
        .get(format!("{base}/api/sessions"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(sessions.iter().any(|s| s.id == session));

    let updated: ScheduleInfo = http
        .patch(format!("{base}/api/schedules/{id}"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "enabled": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!updated.schedule.enabled);

    let bad = http
        .post(format!("{base}/api/schedules"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "name": "x", "prompt": " ", "interval_minutes": 5 }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(bad, 400);

    let deleted = http
        .delete(format!("{base}/api/schedules/{id}"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(deleted, 204);
    let list: Vec<ScheduleInfo> = http
        .get(format!("{base}/api/schedules"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(list.is_empty());
}

/// 정해진 상태를 돌려주는 게임 화면 읽기.
struct FixedStatus;

#[async_trait]
impl GameStatusSource for FixedStatus {
    async fn status(&self) -> Result<GameStatus, String> {
        Ok(GameStatus {
            screen: "지도".into(),
            level: Some(188),
            battle_points: Some(18),
            ..GameStatus::default()
        })
    }
}

#[tokio::test]
async fn game_status_reads_the_game_screen() {
    let guide = api::Guide {
        statuses: [(
            "inflation-rpg".to_owned(),
            Arc::new(FixedStatus) as Arc<dyn GameStatusSource>,
        )]
        .into(),
        ..api::Guide::default()
    };
    let address = spawn_server_full(Arc::new(FakeDevices::default()), Arc::new(guide)).await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let status: GameStatus = http
        .get(format!("{base}/api/games/inflation-rpg/status"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status.level, Some(188));
    assert_eq!(status.battle_points, Some(18));

    let missing = http
        .get(format!("{base}/api/games/unknown/status"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(missing, 404);
}

#[tokio::test]
async fn game_journal_and_sessions() {
    let journal = std::env::temp_dir().join(format!("irpg-journal-{}.md", std::process::id()));
    std::fs::write(
        &journal,
        "판 1: 보스 0 격파
",
    )
    .unwrap();
    let guide = api::Guide {
        games: vec![domain::game::GameInfo {
            id: "inflation-rpg".into(),
            name: "인플레이션 RPG".into(),
            platform: "안드로이드".into(),
            goal: "엔딩".into(),
            toolset: "inflation_rpg".into(),
            playbook_prefix: "inflation-rpg-".into(),
            milestones: Vec::new(),
        }],
        journals: [("inflation-rpg".to_owned(), journal.clone())].into(),
        ..api::Guide::default()
    };
    let address = spawn_server_full(Arc::new(FakeDevices::default()), Arc::new(guide)).await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");

    let read: api::GameJournal = http
        .get(format!("{base}/api/games/inflation-rpg/journal"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        read.text,
        "판 1: 보스 0 격파
"
    );

    // 게임 도구를 부른 세션이 없으면 빈 목록이다(채팅만 한 세션은 빠진다).
    start_thread(&http, &base, "hello").await;
    let sessions: Vec<api::PlaySession> = http
        .get(format!("{base}/api/games/inflation-rpg/sessions"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(sessions.is_empty());
    std::fs::remove_file(journal).unwrap();
}

async fn connect_calendar(
    address: SocketAddr,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut request = format!("ws://{address}/ws/calendar")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_str(&format!("{WS_PROTOCOL}, bearer.{TOKEN}")).unwrap(),
    );
    tokio_tungstenite::connect_async(request).await.unwrap().0
}

async fn next_notice<S>(socket: &mut S) -> CalendarNotice
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

#[tokio::test]
async fn calendar_events_are_created_listed_changed_and_deleted() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");
    let mut socket = connect_calendar(address).await;
    assert!(matches!(
        next_notice(&mut socket).await,
        CalendarNotice::SyncStatus { status } if status.state == SyncState::NotConfigured
    ));

    let calendars: Vec<CalendarView> = http
        .get(format!("{base}/api/calendar/calendars"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(calendars.len(), 1);
    assert!(calendars[0].agent_default);

    let response = http
        .post(format!("{base}/api/calendar/events"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({
            "title": "운동",
            "start": "2026-12-01T09:00:00+09:00",
            "recurrence": ["FREQ=WEEKLY;BYDAY=TU"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let created: EventChange = response.json().await.unwrap();
    assert!(created.undo_id.is_none());
    assert!(matches!(
        next_notice(&mut socket).await,
        CalendarNotice::EventsChanged
    ));

    let list = |from: &'static str, to: &'static str| {
        let http = http.clone();
        let base = base.clone();
        async move {
            http.get(format!(
                "{base}/api/calendar/events?from={from}&to={to}&schedules=true"
            ))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json::<EventList>()
            .await
            .unwrap()
        }
    };
    assert_eq!(list("2026-12-01", "2026-12-16").await.events.len(), 3);

    let second = format!("{}@2026-12-08T00:00:00Z", created.events[0].event_id);
    let encoded = second.replace(':', "%3A").replace('@', "%40");
    let response = http
        .patch(format!("{base}/api/calendar/events/{encoded}"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "title": "늦은 운동" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let changed: EventChange = http
        .patch(format!("{base}/api/calendar/events/{encoded}"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "title": "늦은 운동", "scope": "this" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(changed.events[0].title, "늦은 운동");

    let response = http
        .delete(format!(
            "{base}/api/calendar/events/{encoded}?scope=following"
        ))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(list("2026-12-01", "2026-12-31").await.events.len(), 1);

    let settings: CalendarSettingsView = http
        .put(format!("{base}/api/calendar/settings"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "default_calendar": null, "sync_minutes": 15, "agent_edit": "all" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(settings.settings.sync_minutes, 15);
    let missed: Vec<serde_json::Value> = http
        .get(format!("{base}/api/calendar/reminders/missed"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(missed.is_empty());
}

#[tokio::test]
async fn serves_the_web_ui_without_a_token_and_falls_back_to_index() {
    let dist = std::env::temp_dir().join(format!("peter-web-dist-{}", std::process::id()));
    std::fs::create_dir_all(dist.join("assets")).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html>peter").unwrap();
    std::fs::write(
        dist.join("sw.js"),
        "self.addEventListener('push', () => {})",
    )
    .unwrap();
    std::fs::write(dist.join("assets/app-1.js"), "console.log(1)").unwrap();
    let address = spawn_server_extras(
        Arc::new(FakeDevices::default()),
        Arc::default(),
        Extras {
            web_dist: Some(dist.clone()),
            ..Extras::default()
        },
    )
    .await;
    let base = format!("http://{address}");
    let client = reqwest::Client::new();
    let get = |path: &str| client.get(format!("{base}{path}")).send();

    let index = get("/").await.unwrap();
    assert_eq!(index.status(), 200);
    assert_eq!(index.headers()["cache-control"], "no-cache");
    assert!(index.text().await.unwrap().contains("peter"));
    // 해시 라우팅이지만 직접 연 경로도 앱 셸을 준다.
    assert!(
        get("/calendar")
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains("peter")
    );
    let worker = get("/sw.js").await.unwrap();
    assert_eq!(worker.headers()["cache-control"], "no-cache");
    assert!(
        worker.headers()["content-type"]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
    let asset = get("/assets/app-1.js").await.unwrap();
    assert_eq!(
        asset.headers()["cache-control"],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(get("/assets/missing.js").await.unwrap().status(), 404);
    // API 경로는 앱 셸로 빠지지 않고, 토큰 검사도 그대로다.
    assert_eq!(get("/api/missing").await.unwrap().status(), 404);
    assert_eq!(get("/api/sessions").await.unwrap().status(), 401);
    let _ = std::fs::remove_dir_all(dist);
}

/// 보낸 푸시를 기록하는 가짜 발송기.
#[derive(Default)]
struct RecordingPush {
    sent: Mutex<Vec<(String, domain::push::PushMessage)>>,
}

#[async_trait]
impl domain::push::PushSender for RecordingPush {
    fn public_key(&self) -> String {
        "BPublicKey".into()
    }

    async fn send(
        &self,
        subscription: &domain::push::PushSubscription,
        message: &domain::push::PushMessage,
    ) -> Result<domain::push::PushOutcome, domain::push::PushError> {
        self.sent
            .lock()
            .unwrap()
            .push((subscription.endpoint.clone(), message.clone()));
        Ok(domain::push::PushOutcome::Sent)
    }
}

#[tokio::test]
async fn tailnet_identity_gets_a_token_and_manages_push_subscriptions() {
    const HOST: &str = "pc.tail1234.ts.net";
    const ORIGIN: &str = "https://pc.tail1234.ts.net";
    let sender = Arc::new(RecordingPush::default());
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let push = Arc::new(agent::PushService::new(store, Arc::clone(&sender) as _));
    let address = spawn_server_extras(
        Arc::new(FakeDevices::default()),
        Arc::default(),
        Extras {
            push: Some(push),
            tailnet: Some(api::Tailnet {
                host: HOST.into(),
                users: vec!["me@example.com".into()],
            }),
            ..Extras::default()
        },
    )
    .await;
    let base = format!("http://{address}");
    let client = reqwest::Client::new();
    // `tailscale serve`처럼 원래 Host와 신원 헤더를 붙여 보낸다.
    let tailnet = |request: reqwest::RequestBuilder, login: Option<&str>| {
        let request = request.header("host", HOST).header("origin", ORIGIN);
        match login {
            Some(login) => request.header("tailscale-user-login", login),
            None => request,
        }
    };

    let denied = tailnet(client.post(format!("{base}/api/token")), None)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 403);
    let stranger = tailnet(
        client.post(format!("{base}/api/token")),
        Some("other@example.com"),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(stranger.status(), 403);
    let issued: serde_json::Value = tailnet(
        client.post(format!("{base}/api/token")),
        Some("me@example.com"),
    )
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(issued["token"], TOKEN);

    let me = |request: reqwest::RequestBuilder| {
        tailnet(request, Some("me@example.com")).bearer_auth(TOKEN)
    };
    let key: serde_json::Value = me(client.get(format!("{base}/api/push/key")))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(key["key"], "BPublicKey");

    let endpoint = "https://web.push.apple.com/device-1";
    let subscribed = me(client.post(format!("{base}/api/push/subscriptions")))
        .json(&serde_json::json!({
            "endpoint": endpoint,
            "keys": { "p256dh": "p", "auth": "a" },
            "label": "iPhone",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(subscribed.status(), 204);
    let insecure = me(client.post(format!("{base}/api/push/subscriptions")))
        .json(&serde_json::json!({
            "endpoint": "http://push.example/1",
            "keys": { "p256dh": "p", "auth": "a" },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(insecure.status(), 400);

    let tested: serde_json::Value = me(client.post(format!("{base}/api/push/test")))
        .json(&serde_json::json!({ "endpoint": endpoint }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tested["sent"], 1);
    assert_eq!(sender.sent.lock().unwrap()[0].0, endpoint);

    let removed = me(client.post(format!("{base}/api/push/unsubscribe")))
        .json(&serde_json::json!({ "endpoint": endpoint }))
        .send()
        .await
        .unwrap();
    assert_eq!(removed.status(), 204);
    let tested: serde_json::Value = me(client.post(format!("{base}/api/push/test")))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tested["sent"], 0);
}

#[tokio::test]
async fn clearing_a_project_coordinator_replaces_its_session_and_keeps_project_state() {
    let address = spawn_server().await;
    let base = format!("http://{address}");
    let client = reqwest::Client::new();
    let authed = |request: reqwest::RequestBuilder| request.bearer_auth(TOKEN);

    let created: domain::project::Project = authed(client.post(format!("{base}/api/projects")))
        .json(&serde_json::json!({
            "name": "Clearable",
            "instructions": "always test",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let old_coordinator = created.coordinator.clone().unwrap();

    // 메모리를 저장하고 스레드 하나를 만든다.
    let updated: domain::project::Project =
        authed(client.patch(format!("{base}/api/projects/{}", created.id)))
            .json(&serde_json::json!({ "memory": "important fact" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
    assert_eq!(updated.memory, "important fact");

    let thread: serde_json::Value =
        authed(client.post(format!("{base}/api/projects/{}/threads", created.id)))
            .json(&serde_json::json!({ "title": "keep-me" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
    let thread_id = thread["id"].as_str().unwrap().to_owned();

    // 기존 코디네이터에 메시지를 보낸다.
    let sent = authed(client.post(format!("{base}/api/sessions/{old_coordinator}/messages")))
        .json(&serde_json::json!({ "text": "hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 202);

    // 코디네이터 대화를 비운다.
    let cleared_res = authed(client.post(format!(
        "{base}/api/projects/{}/coordinator/clear",
        created.id
    )))
    .send()
    .await
    .unwrap();
    assert_eq!(cleared_res.status(), 200);
    let cleared: domain::project::Project = cleared_res.json().await.unwrap();
    let new_coordinator = cleared.coordinator.clone().unwrap();
    assert_ne!(new_coordinator, old_coordinator);
    assert_eq!(cleared.instructions, "always test");
    assert_eq!(cleared.memory, "important fact");

    // 기존 코디네이터 세션은 삭제되어 메시지를 보낼 수 없다.
    let gone = authed(client.post(format!("{base}/api/sessions/{old_coordinator}/messages")))
        .json(&serde_json::json!({ "text": "still there?" }))
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), 404);

    // 새 코디네이터 세션으로 메시지를 보낼 수 있고, 기존 스레드는 유지된다.
    let ok = authed(client.post(format!("{base}/api/sessions/{new_coordinator}/messages")))
        .json(&serde_json::json!({ "text": "fresh start" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 202);

    let detail: api::ProjectDetailInfo =
        authed(client.get(format!("{base}/api/projects/{}", created.id)))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
    assert_eq!(detail.project.coordinator, Some(new_coordinator));
    assert_eq!(detail.threads.len(), 1);
    assert_eq!(detail.threads[0].id.as_str(), thread_id);

    // 없는 프로젝트는 404.
    let missing = authed(client.post(format!("{base}/api/projects/no-such/coordinator/clear")))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
}

#[tokio::test]
async fn sends_image_attachment_and_serves_it() {
    let address = spawn_server().await;
    let http = reqwest::Client::new();
    let base = format!("http://{address}");
    let default = default_project(&http, &base).await;
    let session_id = default.coordinator.unwrap();

    let mut socket = connect_events(address, &format!("?session={session_id}")).await;
    next_server_message(&mut socket).await; // hello

    // 텍스트와 이미지 모두 비면 400.
    let empty = http
        .post(format!("{base}/api/sessions/{session_id}/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({ "text": "   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(empty.status(), 400);

    // 지원하지 않는 MIME 타입이면 400.
    let bad_mime = http
        .post(format!("{base}/api/sessions/{session_id}/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({
            "text": "",
            "images": [{ "media_type": "application/pdf", "data": "JVBERi0=" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_mime.status(), 400);

    // 이미지 단독 전송(텍스트 비어 있음)도 허용된다.
    let png_bytes: &[u8] = b"\x89PNG\r\n\x1a\nfake-png-data";
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png_bytes);
    let sent = http
        .post(format!("{base}/api/sessions/{session_id}/messages"))
        .bearer_auth(TOKEN)
        .json(&serde_json::json!({
            "text": "",
            "images": [{ "media_type": "image/png", "data": encoded, "name": "clip.png" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 202);

    let events = collect_turn(&mut socket).await;
    let attachment = events
        .iter()
        .find_map(|event| match &event.event {
            AgentEvent::UserMessage {
                text, attachments, ..
            } => {
                assert_eq!(text, "");
                attachments.first().cloned()
            }
            _ => None,
        })
        .expect("user message event with attachment");
    assert_eq!(attachment.media_type, "image/png");
    assert_eq!(attachment.name.as_deref(), Some("clip.png"));
    assert_eq!(attachment.size, png_bytes.len() as u64);

    // 첨부 조회 엔드포인트로 원본 바이트와 Content-Type을 받는다.
    let fetched = http
        .get(format!(
            "{base}/api/sessions/{session_id}/attachments/{}",
            attachment.id
        ))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(fetched.status(), 200);
    assert_eq!(fetched.headers().get("content-type").unwrap(), "image/png");
    let body = fetched.bytes().await.unwrap();
    assert_eq!(body.as_ref(), png_bytes);
}
