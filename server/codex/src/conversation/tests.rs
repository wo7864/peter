//! 가짜 app-server를 붙여 Codex 대화의 이벤트 변환과 도구 호출을 확인한다.

use std::{path::PathBuf, sync::Mutex};

use agent::{
    Inbox, StateSaver, ToolRegistry, TurnContext,
    testing::{DiscardState, SavedStates},
    tools::{EchoTool, TodoWriteTool},
};
use domain::{
    event::{AgentEvent, EventSink},
    ids::SessionId,
    todo::{TodoItem, TodoStatus},
    tool::Toolset,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    backend::{CodexConfig, Shared},
    rpc::RpcClient,
};

#[derive(Default)]
struct Sink(Mutex<Vec<AgentEvent>>);

impl EventSink for Sink {
    fn emit(&self, event: AgentEvent) {
        self.0.lock().unwrap().push(event);
    }
}

#[derive(Default)]
struct NoInbox;

impl Inbox for NoInbox {
    fn drain(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// 가짜 app-server 쪽 연결.
struct FakeServer {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    writer: WriteHalf<DuplexStream>,
}

impl FakeServer {
    async fn recv(&mut self) -> Value {
        let line = self.lines.next_line().await.unwrap().unwrap();
        serde_json::from_str(&line).unwrap()
    }

    /// 다음 요청을 받아 메서드를 확인하고 `result`로 답한다.
    async fn expect(&mut self, method: &str, result: Value) -> Value {
        let request = self.recv().await;
        assert_eq!(request["method"], method, "unexpected request: {request}");
        self.send(json!({ "id": request["id"], "result": result }))
            .await;
        request
    }

    async fn send(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.writer.write_all(line.as_bytes()).await.unwrap();
    }

    async fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "method": method, "params": params }))
            .await;
    }
}

fn setup() -> (CodexConversation, FakeServer) {
    let (client_end, server_end) = tokio::io::duplex(64 * 1024);
    let (client_read, client_write) = tokio::io::split(client_end);
    let (server_read, server_write) = tokio::io::split(server_end);
    let client = RpcClient::connect(client_read, client_write);
    let config = CodexConfig {
        program: PathBuf::from("codex"),
        home: PathBuf::from("codex-home"),
        model: "gpt-6.1-terra".into(),
        effort: "medium".into(),
    };
    let shared = Shared::with_client(
        config,
        ToolRegistry::new()
            .with_toolset(
                Toolset::new("test", "Test", "")
                    .with(EchoTool)
                    .with(TodoWriteTool),
            )
            .unwrap(),
        client,
    );
    let server = FakeServer {
        lines: BufReader::new(server_read).lines(),
        writer: server_write,
    };
    (CodexConversation::new(Arc::new(shared), None), server)
}

async fn run(
    conversation: &mut CodexConversation,
    sink: &Sink,
    cancel: &CancellationToken,
) -> TurnEndReason {
    run_saving(conversation, sink, cancel, &DiscardState).await
}

async fn run_saving(
    conversation: &mut CodexConversation,
    sink: &Sink,
    cancel: &CancellationToken,
    saved: &dyn StateSaver,
) -> TurnEndReason {
    let mut inbox = NoInbox;
    conversation
        .run_turn(
            vec!["hi".into()],
            TurnContext {
                inbox: &mut inbox,
                sink,
                cancel,
                session_id: &SessionId::new("test"),
                state: saved,
            },
        )
        .await
}

const THREAD: &str = "th";
const TURN: &str = "tu";

async fn start_turn(server: &mut FakeServer) {
    let start = server
        .expect("thread/start", json!({ "thread": { "id": THREAD } }))
        .await;
    assert_eq!(start["params"]["dynamicTools"][0]["name"], "echo");
    let turn = server
        .expect("turn/start", json!({ "turn": { "id": TURN } }))
        .await;
    assert_eq!(turn["params"]["input"][0]["text"], "hi");
    assert_eq!(turn["params"]["effort"], "medium");
}

#[tokio::test]
async fn streams_text_and_runs_our_tool_for_codex() {
    let (mut conversation, mut server) = setup();
    let sink = Sink::default();
    let cancel = CancellationToken::new();
    let saved = SavedStates::default();

    let script = async {
        start_turn(&mut server).await;
        let ids = json!({ "threadId": THREAD, "turnId": TURN });
        server
            .notify("item/started", json!({ "threadId": THREAD, "turnId": TURN, "item": { "type": "agentMessage", "id": "m1" } }))
            .await;
        server
            .notify(
                "item/agentMessage/delta",
                json!({ "threadId": THREAD, "turnId": TURN, "itemId": "m1", "delta": "확인" }),
            )
            .await;
        server
            .notify("item/started", json!({ "threadId": THREAD, "turnId": TURN, "item": { "type": "dynamicToolCall", "id": "c1", "tool": "echo" } }))
            .await;
        server
            .send(json!({
                "id": 0,
                "method": "item/tool/call",
                "params": { "threadId": THREAD, "turnId": TURN, "callId": "c1", "namespace": null, "tool": "echo", "arguments": { "text": "hi" } }
            }))
            .await;
        let response = server.recv().await;
        assert_eq!(response["id"], 0);
        assert_eq!(
            response["result"],
            json!({ "contentItems": [{ "type": "inputText", "text": "hi" }], "success": true })
        );
        // 다른 턴의 알림은 무시해야 한다.
        server
            .notify(
                "item/agentMessage/delta",
                json!({ "threadId": THREAD, "turnId": "other", "itemId": "x", "delta": "무시" }),
            )
            .await;
        server
            .notify("thread/tokenUsage/updated", json!({ "threadId": THREAD, "turnId": TURN, "tokenUsage": { "last": { "inputTokens": 5, "outputTokens": 1 } } }))
            .await;
        let mut completed = ids.clone();
        completed["turn"] = json!({ "id": TURN, "status": "completed" });
        server.notify("turn/completed", completed).await;
    };
    let (reason, ()) = tokio::join!(
        run_saving(&mut conversation, &sink, &cancel, &saved),
        script
    );

    assert_eq!(reason, TurnEndReason::Completed);
    // 스레드를 열자마자 상태를 저장해, 턴 도중에 꺼져도 이어 갈 수 있다.
    assert_eq!(saved.0.lock().unwrap()[0], json!({ "thread_id": THREAD }));
    let events = sink.0.lock().unwrap().clone();
    let texts: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["확인"]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallStarted { name, .. } if name == "echo"))
    );
    assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolCallFinished { summary, is_error: false, .. } if summary == "hi")));
    assert!(events.iter().any(
        |e| matches!(e, AgentEvent::ResponseFinished { usage, .. } if usage.input_tokens == 5)
    ));
    assert!(matches!(
        events.last(),
        Some(AgentEvent::TurnFinished {
            reason: TurnEndReason::Completed
        })
    ));
}

#[tokio::test]
async fn cancel_interrupts_the_codex_turn() {
    let (mut conversation, mut server) = setup();
    let sink = Sink::default();
    let cancel = CancellationToken::new();

    let script = async {
        start_turn(&mut server).await;
        cancel.cancel();
        let interrupt = server.expect("turn/interrupt", json!({})).await;
        assert_eq!(
            interrupt["params"],
            json!({ "threadId": THREAD, "turnId": TURN })
        );
        server
            .notify(
                "turn/completed",
                json!({ "threadId": THREAD, "turn": { "id": TURN, "status": "interrupted" } }),
            )
            .await;
    };
    let (reason, ()) = tokio::join!(run(&mut conversation, &sink, &cancel), script);

    assert_eq!(reason, TurnEndReason::Cancelled);
}

#[tokio::test]
async fn declines_builtin_approval_requests() {
    let (mut conversation, mut server) = setup();
    let sink = Sink::default();
    let cancel = CancellationToken::new();

    let script = async {
        start_turn(&mut server).await;
        server
            .send(json!({
                "id": 7,
                "method": "item/commandExecution/requestApproval",
                "params": { "threadId": THREAD, "turnId": TURN, "command": "rm -rf /" }
            }))
            .await;
        let response = server.recv().await;
        assert_eq!(
            response,
            json!({ "id": 7, "result": { "decision": "decline" } })
        );
        server
            .notify("turn/completed", json!({ "threadId": THREAD, "turn": { "id": TURN, "status": "failed", "error": { "message": "boom" } } }))
            .await;
    };
    let (reason, ()) = tokio::join!(run(&mut conversation, &sink, &cancel), script);

    assert_eq!(reason, TurnEndReason::Error);
    let errors: Vec<String> = sink
        .0
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Error { message } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 2);
    assert!(errors[0].contains("requestApproval"));
    assert_eq!(errors[1], "boom");
}

#[tokio::test]
async fn todo_write_emits_the_plan_for_codex() {
    let (mut conversation, mut server) = setup();
    let sink = Sink::default();
    let cancel = CancellationToken::new();

    let script = async {
        start_turn(&mut server).await;
        server
            .send(json!({
                "id": 1,
                "method": "item/tool/call",
                "params": { "threadId": THREAD, "turnId": TURN, "callId": "c1", "namespace": null, "tool": "todo_write",
                    "arguments": { "todos": [{ "content": "검색", "status": "completed" }, { "content": "구매", "status": "pending" }] } }
            }))
            .await;
        let response = server.recv().await;
        assert_eq!(response["result"]["success"], true);
        server
            .notify(
                "turn/completed",
                json!({ "threadId": THREAD, "turn": { "id": TURN, "status": "completed" } }),
            )
            .await;
    };
    let (reason, ()) = tokio::join!(run(&mut conversation, &sink, &cancel), script);

    assert_eq!(reason, TurnEndReason::Completed);
    let todos: Vec<Vec<TodoItem>> = sink
        .0
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            AgentEvent::TodoUpdated { todos } => Some(todos.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        todos,
        [vec![
            TodoItem {
                content: "검색".into(),
                status: TodoStatus::Completed
            },
            TodoItem {
                content: "구매".into(),
                status: TodoStatus::Pending
            },
        ]]
    );
}

async fn finish_turn(server: &mut FakeServer, thread: &str) {
    server
        .notify(
            "turn/completed",
            json!({ "threadId": thread, "turn": { "id": TURN, "status": "completed" } }),
        )
        .await;
}

#[tokio::test]
async fn resumes_a_saved_thread_instead_of_starting_one() {
    let (conversation, mut server) = setup();
    let mut conversation =
        CodexConversation::new(Arc::clone(&conversation.shared), Some("saved".into()));
    let sink = Sink::default();
    let cancel = CancellationToken::new();

    let script = async {
        let resume = server
            .expect("thread/resume", json!({ "thread": { "id": "saved" } }))
            .await;
        assert_eq!(resume["params"]["threadId"], "saved");
        assert_eq!(resume["params"]["excludeTurns"], true);
        assert!(resume["params"].get("dynamicTools").is_none());
        let turn = server
            .expect("turn/start", json!({ "turn": { "id": TURN } }))
            .await;
        assert_eq!(turn["params"]["threadId"], "saved");
        finish_turn(&mut server, "saved").await;
    };
    let (reason, ()) = tokio::join!(run(&mut conversation, &sink, &cancel), script);

    assert_eq!(reason, TurnEndReason::Completed);
    assert_eq!(conversation.state(), json!({ "thread_id": "saved" }));
}

#[tokio::test]
async fn starts_a_new_thread_when_the_saved_one_cannot_be_resumed() {
    let (conversation, mut server) = setup();
    let mut conversation =
        CodexConversation::new(Arc::clone(&conversation.shared), Some("gone".into()));
    let sink = Sink::default();
    let cancel = CancellationToken::new();

    let script = async {
        let resume = server.recv().await;
        assert_eq!(resume["method"], "thread/resume");
        server
            .send(json!({ "id": resume["id"], "error": { "code": -32600, "message": "no rollout found" } }))
            .await;
        start_turn(&mut server).await;
        finish_turn(&mut server, THREAD).await;
    };
    let (reason, ()) = tokio::join!(run(&mut conversation, &sink, &cancel), script);

    assert_eq!(reason, TurnEndReason::Completed);
    assert_eq!(conversation.state(), json!({ "thread_id": THREAD }));
    let events = sink.0.lock().unwrap().clone();
    assert!(events.iter().any(
        |e| matches!(e, AgentEvent::Error { message } if message.contains("no rollout found"))
    ));
}

#[tokio::test]
async fn reads_account_usage_and_merges_rate_limit_notifications() {
    let (conversation, mut server) = setup();
    let shared = Arc::clone(&conversation.shared);

    let script = async {
        let read = server
            .expect(
                "account/rateLimits/read",
                json!({ "rateLimits": {
                    "planType": "plus",
                    "primary": { "usedPercent": 10, "windowDurationMins": 300, "resetsAt": 100 },
                    "secondary": { "usedPercent": 20, "windowDurationMins": 10080, "resetsAt": 200 },
                    "rateLimitReachedType": null
                } }),
            )
            .await;
        assert_eq!(read["params"]["excludeResetCreditDetails"], true);
    };
    let (usage, ()) = tokio::join!(shared.account_usage(), script);
    let usage = usage.unwrap();
    assert_eq!(usage.plan.as_deref(), Some("plus"));
    assert_eq!(usage.primary.as_ref().map(|w| w.used_percent), Some(10.0));

    // 스레드에 속하지 않는 일부 갱신 알림. 빠진 값(플랜, 보조 창)은 유지한다.
    server
        .notify(
            "account/rateLimits/updated",
            json!({ "rateLimits": {
                "planType": null,
                "primary": { "usedPercent": 55, "windowDurationMins": 300, "resetsAt": 100 },
                "secondary": null
            } }),
        )
        .await;
    let mut merged = None;
    for _ in 0..100 {
        merged = shared
            .cached_usage()
            .filter(|u| u.primary.as_ref().map(|w| w.used_percent) == Some(55.0));
        if merged.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let merged = merged.expect("notification merged");
    assert_eq!(merged.plan.as_deref(), Some("plus"));
    assert_eq!(merged.secondary, usage.secondary);

    // 최근에 읽었으므로 다시 묻지 않고 병합된 값을 돌려준다.
    assert_eq!(shared.account_usage().await, Some(merged));
}
