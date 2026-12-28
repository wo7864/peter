//! 가짜 Claude CLI(`fake-claude`)로 서버 전체(HTTP·WebSocket·세션·git)를 돌리는 시나리오.
//! 진짜 모델 없이 "세션 생성 → 코드 수정 → diff → 체크포인트 되돌리기"와 CLI 실패 처리를 확인한다.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use agent::{
    ConversationFactory, ProjectService, Scheduler, SessionManager, ToolRegistry,
    calendar::CalendarService,
};
use api::{GuardConfig, ServerMessage, Services, SessionInfo, WS_PROTOCOL};
use async_trait::async_trait;
use cli_agents::{
    ClaudeCli, ClaudeConfig, CliBackend, RetryPolicy, Route, RouteSide, RouterBackend, ToolBridge,
};
use domain::{
    device::{Device, DeviceCatalog, DeviceError, EmulatorControl},
    event::{AgentEvent, EventSink, SessionEvent, TurnEndReason},
    usage::UsageSource,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use store_sqlite::SqliteStore;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue};

const TOKEN: &str = "e2e-token";
/// 한 턴을 기다리는 최대 시간.
const TURN_WAIT: Duration = Duration::from_secs(60);

/// 테스트 하나가 쓰는 임시 폴더. 끝나면 지운다.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("peter-e2e-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fast_policy() -> RetryPolicy {
    RetryPolicy {
        idle_timeout: Duration::from_secs(30),
        retries: 2,
        backoff: Duration::from_millis(10),
    }
}

fn fake_cli(scratch: &Path, model: &str, policy: RetryPolicy) -> CliBackend<ClaudeCli> {
    let cli = ClaudeCli::new(
        ClaudeConfig {
            program: env!("CARGO_BIN_EXE_fake-claude").into(),
            model: model.into(),
            effort: "low".into(),
            work_dir: scratch.join(format!("claude-{model}")),
            permission_mode: "auto".into(),
        },
        "e2e",
    )
    .unwrap();
    CliBackend::with_policy(cli, Arc::new(ToolBridge::new(ToolRegistry::new())), policy)
}

struct NoDevices;

#[async_trait]
impl DeviceCatalog for NoDevices {
    async fn devices(&self) -> Result<Vec<Arc<dyn Device>>, DeviceError> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl EmulatorControl for NoDevices {
    async fn emulators(&self) -> Result<Vec<String>, DeviceError> {
        Ok(Vec::new())
    }

    async fn start_emulator(&self, name: &str) -> Result<(), DeviceError> {
        Err(DeviceError::NotFound(name.into()))
    }
}

/// 실제 포트에 서버를 띄운다. 세션 워크트리는 `scratch/worktrees`에 만든다.
async fn serve(factory: impl ConversationFactory + 'static, scratch: &Path) -> String {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    serve_with(factory, scratch, store, None).await.0
}

async fn serve_with(
    factory: impl ConversationFactory + 'static,
    scratch: &Path,
    store: Arc<SqliteStore>,
    usage: Option<Arc<dyn UsageSource>>,
) -> (String, Arc<SessionManager>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sessions = Arc::new(
        SessionManager::new(factory, Arc::clone(&store) as _)
            .with_worktrees(scratch.join("worktrees")),
    );
    let calendar = Arc::new(
        CalendarService::new(
            Arc::clone(&store) as _,
            Arc::clone(&store) as _,
            None,
            chrono_tz::Asia::Seoul,
        )
        .unwrap(),
    );
    let projects = Arc::new(ProjectService::new(Arc::clone(&store) as _));
    projects.attach(Arc::clone(&sessions));
    let ledger = Arc::new(ledger::Ledger::in_memory(ledger::Config::default()).unwrap());
    let jobs = Arc::new(jobs::JobService::new(Arc::new(jobs::Store::in_memory().unwrap()), None).unwrap());
    let brief = Arc::new(api::Brief::open(
        scratch.join("brief.json"),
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
        voice: None,
        ledger,
        ledger_model: None,
        tokens: None,
        tokens_model: None,
        jobs,
        brief,
        jobs_model: None,
        mail: None,
        calendar,
        projects,
        schedules: Arc::new(Scheduler::new(Arc::clone(&sessions), store)),
        sessions: Arc::clone(&sessions),
        devices: Arc::new(NoDevices),
        emulators: Arc::new(NoDevices),
        browser: None,
        usage,
        router: None,
        mcp_tools: ToolRegistry::new(),
        guide: Arc::default(),
        push: None,
        self_heal: None,
        web_dist: None,
    };
    let guard = GuardConfig {
        token: TOKEN.into(),
        allowed_hosts: vec![address.to_string()],
        allowed_origins: Vec::new(),
        tailnet: Arc::default(),
    };
    tokio::spawn(api::serve(
        listener,
        guard,
        services,
        std::future::pending(),
    ));
    (address_url(address), sessions)
}

fn address_url(address: SocketAddr) -> String {
    format!("http://{address}")
}

/// 서버에 붙은 세션 하나: HTTP와 이벤트 WebSocket.
struct Client {
    base: String,
    http: reqwest::Client,
    id: String,
    socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
}

impl Client {
    async fn create(base: &str, body: Value) -> (Self, SessionInfo) {
        let http = reqwest::Client::new();
        // 대화는 프로젝트 스레드로 만든다. `work_dir`를 주면 그 폴더를 가진 프로젝트에서 일한다.
        let folders: Vec<Value> = body.get("work_dir").cloned().into_iter().collect();
        let project: Value = http
            .post(format!("{base}/api/projects"))
            .bearer_auth(TOKEN)
            .json(&json!({ "name": "e2e", "folders": folders }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let response = http
            .post(format!(
                "{base}/api/projects/{}/threads",
                project["id"].as_str().unwrap()
            ))
            .bearer_auth(TOKEN)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201, "{}", response.text().await.unwrap());
        let started: Value = response.json().await.unwrap();
        let list: Vec<SessionInfo> = http
            .get(format!("{base}/api/sessions"))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let info = list
            .into_iter()
            .find(|info| info.id.as_str() == started["id"].as_str().unwrap())
            .unwrap();
        let ws = base.replacen("http://", "ws://", 1);
        let mut request = format!("{ws}/ws/events?session={}", info.id)
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            HeaderValue::from_str(&format!("{WS_PROTOCOL}, bearer.{TOKEN}")).unwrap(),
        );
        let socket = tokio_tungstenite::connect_async(request).await.unwrap().0;
        let mut client = Self {
            base: base.to_owned(),
            http,
            id: info.id.to_string(),
            socket,
        };
        assert!(matches!(client.next().await, ServerMessage::Hello { .. }));
        (client, info)
    }

    async fn next(&mut self) -> ServerMessage {
        let message = self.socket.next().await.unwrap().unwrap();
        serde_json::from_str(message.to_text().unwrap()).unwrap()
    }

    /// 메시지를 보내고 턴이 끝날 때까지 이벤트를 모은다.
    async fn turn(&mut self, text: &str) -> Vec<AgentEvent> {
        let status = self
            .http
            .post(format!("{}/api/sessions/{}/messages", self.base, self.id))
            .bearer_auth(TOKEN)
            .json(&json!({ "text": text }))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 202);
        tokio::time::timeout(TURN_WAIT, async {
            let mut events = Vec::new();
            loop {
                if let ServerMessage::Event(SessionEvent { event, .. }) = self.next().await {
                    let done = matches!(event, AgentEvent::TurnFinished { .. });
                    events.push(event);
                    if done {
                        return events;
                    }
                }
            }
        })
        .await
        .expect("the turn did not finish in time")
    }

    async fn changes(&self) -> Value {
        let response = self
            .http
            .get(format!("{}/api/sessions/{}/changes", self.base, self.id))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        response.json().await.unwrap()
    }

    async fn restore(&self, commit: &str) {
        let response = self
            .http
            .post(format!(
                "{}/api/sessions/{}/checkpoints/{commit}/restore",
                self.base, self.id
            ))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 204, "{}", response.text().await.unwrap());
    }
}

fn changed_paths(changes: &Value) -> Vec<String> {
    let mut paths: Vec<String> = changes["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap().to_owned())
        .collect();
    paths.sort();
    paths
}

fn text(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn thinking(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ThinkingDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn end(events: &[AgentEvent]) -> TurnEndReason {
    match events.last() {
        Some(AgentEvent::TurnFinished { reason }) => reason.clone(),
        other => panic!("expected turn_finished, got {other:?}"),
    }
}

fn checkpoint(events: &[AgentEvent]) -> String {
    events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Checkpoint { commit } => Some(commit.clone()),
            _ => None,
        })
        .expect("a work-folder turn starts with a checkpoint")
}

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// 커밋 하나가 있는 저장소.
fn repo(scratch: &Path) -> PathBuf {
    let repo = scratch.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "e2e"]);
    git(&repo, &["config", "user.email", "e2e@localhost"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join("README.md"), "# e2e\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    repo
}

#[tokio::test]
async fn edit_code_see_the_diff_and_revert_to_checkpoints() {
    let scratch = Scratch::new();
    let repo = repo(&scratch.0);
    let base = serve(fake_cli(&scratch.0, "fake", fast_policy()), &scratch.0).await;
    let (mut client, info) = Client::create(&base, json!({ "work_dir": repo })).await;
    // 저장소 세션은 전용 워크트리·브랜치에서 일한다.
    let work = PathBuf::from(info.work_dir.clone().unwrap());
    assert_ne!(work, repo);
    assert!(info.branch.as_deref().unwrap().starts_with("peter/"));

    // 1턴: 새 파일.
    let first = client.turn("FAKE:write hello.txt hi").await;
    assert_eq!(end(&first), TurnEndReason::Completed);
    let before_first = checkpoint(&first);
    assert!(
        first.iter().any(
            |event| matches!(event, AgentEvent::ToolCallRunning { name, .. } if name == "Write")
        )
    );
    assert!(text(&first).contains("edits=1"));
    assert_eq!(changed_paths(&client.changes().await), ["hello.txt"]);

    // 2턴: 고치고 하나 더. 같은 CLI 세션을 잇는다.
    let second = client
        .turn("FAKE:write hello.txt changed\nFAKE:write b.txt bee")
        .await;
    assert_eq!(end(&second), TurnEndReason::Completed);
    let before_second = checkpoint(&second);
    let session = |events: &[AgentEvent]| {
        let text = text(events);
        text.split_whitespace()
            .find_map(|word| word.strip_prefix("session=").map(str::to_owned))
            .unwrap()
    };
    assert_eq!(session(&first), session(&second));
    let diff = client.changes().await;
    assert_eq!(changed_paths(&diff), ["b.txt", "hello.txt"]);
    assert!(diff["patch"].as_str().unwrap().contains("+changed"));
    assert!(
        !repo.join("hello.txt").exists(),
        "the original repo stays clean"
    );

    // 2턴 전으로: 1턴의 결과만 남는다.
    client.restore(&before_second).await;
    assert_eq!(
        std::fs::read_to_string(work.join("hello.txt")).unwrap(),
        "hi\n"
    );
    assert!(!work.join("b.txt").exists());
    let restored = tokio::time::timeout(TURN_WAIT, client.next())
        .await
        .unwrap();
    assert!(matches!(
        restored,
        ServerMessage::Event(SessionEvent { event: AgentEvent::CheckpointRestored { ref commit, .. }, .. })
            if *commit == before_second
    ));

    // 1턴 전으로: 변경 없음.
    client.restore(&before_first).await;
    assert!(changed_paths(&client.changes().await).is_empty());
}

#[tokio::test]
async fn a_cli_that_dies_without_output_is_retried() {
    let scratch = Scratch::new();
    let backend = fake_cli(&scratch.0, "fake", fast_policy());
    let usage = backend.usage_source();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let (base, _) = serve_with(backend, &scratch.0, store, Some(usage)).await;
    let (mut client, _) = Client::create(&base, json!({})).await;
    let state = scratch.0.join("failed-once");
    let events = client
        .turn(&format!("FAKE:fail-first {}", state.display()))
        .await;
    assert_eq!(end(&events), TurnEndReason::Completed, "{events:?}");
    assert!(thinking(&events).contains("다시 시도합니다(1/2)"));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. }))
    );

    // 상태 화면: 실행 두 번(실패 후 재시도, 성공), 최신이 먼저.
    let status: Value = client
        .http
        .get(format!("{base}/api/status"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let claude = &status[0];
    assert_eq!(claude["provider"], "claude");
    assert_eq!(
        (claude["calls"].as_u64(), claude["failures"].as_u64()),
        (Some(2), Some(1))
    );
    assert_eq!(claude["recent"][0]["outcome"], "completed");
    assert_eq!(claude["recent"][0]["session"], client.id.as_str());
    assert_eq!(claude["recent"][1]["outcome"], "transient");
    assert_eq!(claude["recent"][1]["retried"], true);
    assert!(claude["last_error"].as_str().unwrap().contains("결과 없이"));
}

#[tokio::test]
async fn a_silent_cli_times_out_and_the_turn_fails() {
    let scratch = Scratch::new();
    let policy = RetryPolicy {
        idle_timeout: Duration::from_millis(500),
        retries: 0,
        backoff: Duration::ZERO,
    };
    let base = serve(fake_cli(&scratch.0, "fake", policy), &scratch.0).await;
    let (mut client, _) = Client::create(&base, json!({})).await;
    let events = client.turn("FAKE:sleep 10000").await;
    assert_eq!(end(&events), TurnEndReason::Error);
    assert!(events.iter().any(
        |event| matches!(event, AgentEvent::Error { message } if message.contains("응답이 없어"))
    ));
}

#[tokio::test]
async fn the_router_moves_a_limited_model_to_the_other_one() {
    let scratch = Scratch::new();
    let claude = fake_cli(&scratch.0, "opus-fake", fast_policy());
    let gemini = fake_cli(&scratch.0, "hydrogen-fake", fast_policy());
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
        Route::Code,
    );
    let base = serve(router, &scratch.0).await;
    let (mut client, _) = Client::create(&base, json!({})).await;

    // Claude가 한도에 걸리면 같은 요청을 Gemini가 받는다.
    let first = client.turn("/think FAKE:limit opus-fake").await;
    assert_eq!(end(&first), TurnEndReason::Completed, "{first:?}");
    assert!(text(&first).contains("model=hydrogen-fake"));
    assert!(
        !first
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. }))
    );

    // 한도가 풀릴 때까지는 처음부터 Gemini로 간다.
    let second = client.turn("/think 다음 계획").await;
    assert_eq!(end(&second), TurnEndReason::Completed);
    assert!(text(&second).contains("model=hydrogen-fake"));
}

#[tokio::test]
async fn the_router_skips_a_model_whose_login_is_gone() {
    let scratch = Scratch::new();
    let claude = fake_cli(&scratch.0, "opus-fake", fast_policy());
    let gemini = fake_cli(&scratch.0, "hydrogen-fake", fast_policy());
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
        Route::Code,
    );
    let base = serve(router, &scratch.0).await;
    let (mut client, _) = Client::create(&base, json!({})).await;

    // 인증 오류는 다시 해도 같으니 같은 요청을 바로 다른 모델이 받는다.
    let first = client.turn("/think FAKE:auth opus-fake").await;
    assert_eq!(end(&first), TurnEndReason::Completed, "{first:?}");
    assert!(text(&first).contains("model=hydrogen-fake"));
    assert!(
        !first
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. }))
    );

    // 다시 로그인할 때까지는 처음부터 다른 모델로 간다(매번 실패한 CLI를 띄우지 않는다).
    let second = client.turn("/think 다음 계획").await;
    assert_eq!(end(&second), TurnEndReason::Completed);
    assert!(text(&second).contains("model=hydrogen-fake"), "{second:?}");
}

#[tokio::test]
async fn a_saved_cli_session_that_is_gone_starts_fresh() {
    let scratch = Scratch::new();
    let base = serve(fake_cli(&scratch.0, "fake", fast_policy()), &scratch.0).await;
    let (mut client, _) = Client::create(&base, json!({})).await;

    let first = client.turn("안녕").await;
    assert_eq!(end(&first), TurnEndReason::Completed);
    // 두 번째 턴은 저장된 세션으로 이어 하려다 "No conversation found"를 만나 새 세션으로 다시 한다.
    let second = client.turn("FAKE:missing-session").await;
    assert_eq!(end(&second), TurnEndReason::Completed, "{second:?}");
    assert!(thinking(&second).contains("새 세션"), "{second:?}");
    assert!(
        !second
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. }))
    );
}

#[tokio::test]
async fn a_turn_cut_by_a_restart_resumes_in_the_same_cli_session() {
    let scratch = Scratch::new();
    let store = Arc::new(SqliteStore::open(&scratch.0.join("sessions.db")).unwrap());
    let (base, before) = serve_with(
        fake_cli(&scratch.0, "fake", fast_policy()),
        &scratch.0,
        Arc::clone(&store),
        None,
    )
    .await;
    let (_client, info) = Client::create(&base, json!({})).await;
    let id = info.id.clone();

    // 첫 턴 도중 서버가 꺼진 상황: 요청과 턴 시작만 기록됐고, CLI 세션 id는 턴 도중 상태로 저장됐다.
    let session = before.get(&id).unwrap();
    session.log().emit(AgentEvent::UserMessage { voice_ms: None,
        text: "FAKE:write resumed.txt yes".into(),
        queued: false,
        from: None,
        attachments: Vec::new(),
    });
    session.log().emit(AgentEvent::TurnStarted);
    let state = store_state(&store, &id);
    let key = state["key"]
        .as_str()
        .expect("the conversation key is saved at creation");
    domain::session::SessionStore::save_state(
        store.as_ref(),
        &id,
        &json!({ "key": key, "session": "fake-cut-session" }),
    )
    .unwrap();
    drop(session);

    // 다시 띄운 서버가 끊긴 턴을 같은 CLI 세션으로 이어 한다.
    let after = Arc::new(SessionManager::new(
        fake_cli(&scratch.0, "fake", fast_policy()),
        Arc::clone(&store) as _,
    ));
    assert_eq!(
        after.resume_interrupted(Duration::from_secs(60)),
        vec![id.clone()]
    );
    let events = tokio::time::timeout(TURN_WAIT, async {
        loop {
            let events: Vec<AgentEvent> = after
                .saved_events(&id)
                .unwrap()
                .into_iter()
                .map(|entry| entry.event)
                .collect();
            let finished = events
                .iter()
                .filter(|event| matches!(event, AgentEvent::TurnFinished { .. }))
                .count();
            // 끊긴 턴의 표시(취소) 하나와 이어 한 턴 하나.
            if finished >= 2 {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the resumed turn did not finish");
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::TurnFinished {
            reason: TurnEndReason::Cancelled
        }
    )));
    assert_eq!(end(&events), TurnEndReason::Completed);
    assert!(
        text(&events).contains("session=fake-cut-session"),
        "{events:?}"
    );
    assert!(scratch.0.join("claude-fake").join("resumed.txt").is_file());
    // 이미 이어 한 턴은 다시 잇지 않는다.
    assert!(after.resume_interrupted(Duration::from_secs(60)).is_empty());
}

fn store_state(store: &SqliteStore, id: &domain::ids::SessionId) -> Value {
    use domain::session::SessionStore;
    store.load_state(id).unwrap().unwrap()
}

#[tokio::test]
async fn the_cli_is_checked_at_startup_and_a_changed_output_is_flagged() {
    let scratch = Scratch::new();
    let backend = fake_cli(&scratch.0, "fake", fast_policy());
    let usage = backend.usage_source();
    backend.spawn_check();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let (base, _) = serve_with(backend, &scratch.0, store, Some(usage)).await;
    let (mut client, _) = Client::create(&base, json!({})).await;
    let status = |client: &Client| {
        let request = client
            .http
            .get(format!("{base}/api/status"))
            .bearer_auth(TOKEN)
            .send();
        async move { request.await.unwrap().json::<Value>().await.unwrap() }
    };

    // 점검은 뒤에서 돈다. 버전이 보이고 경고가 없어야 한다.
    let checked = tokio::time::timeout(TURN_WAIT, async {
        loop {
            let status = status(&client).await;
            if !status[0]["version"].is_null() {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(checked[0]["version"], "2.1.999");
    assert!(checked[0]["warning"].is_null(), "{checked}");

    // 출력 형식이 바뀐 CLI: 다시 시도하지 않고 바로 알린다.
    let events = client.turn("FAKE:garble").await;
    assert_eq!(end(&events), TurnEndReason::Error);
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Error { message } if message.contains("출력 형식을 알아보지 못했습니다")
    )));
    let after = status(&client).await;
    assert_eq!(after[0]["calls"], 1);
    assert!(after[0]["warning"].as_str().unwrap().contains("출력 형식"));
}
