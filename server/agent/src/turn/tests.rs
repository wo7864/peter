use std::time::Duration;

use domain::{
    event::{AgentEvent, TurnEndReason},
    message::{ContentBlock, Message, Role},
    provider::StopReason,
    todo::{TodoItem, TodoStatus},
    tool::{ToolKind, Toolset},
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{AgentConfig, Inbox, Turn};
use crate::{
    compaction::CompactionConfig,
    registry::ToolRegistry,
    testing::{
        FakeTool, MockProvider, RecordingSink, completed, text_response, tool_response,
        tool_response_with_stop,
    },
    tools::agent_toolset,
};

#[derive(Default)]
struct VecInbox(Vec<String>);

impl Inbox for VecInbox {
    fn drain(&mut self) -> Vec<String> {
        std::mem::take(&mut self.0)
    }
}

fn config(max_iterations: u32) -> AgentConfig {
    AgentConfig {
        system_prompt: "test".into(),
        max_iterations,
        compaction: CompactionConfig::default(),
    }
}

struct Harness {
    provider: MockProvider,
    tools: ToolRegistry,
    config: AgentConfig,
    sink: RecordingSink,
    cancel: CancellationToken,
    history: Vec<Message>,
}

impl Harness {
    fn new(provider: MockProvider, tools: ToolRegistry) -> Self {
        Self {
            provider,
            tools,
            config: config(10),
            sink: RecordingSink::default(),
            cancel: CancellationToken::new(),
            history: vec![Message::user_text("go")],
        }
    }

    async fn run(&mut self, inbox: &mut (dyn Inbox + Send)) -> TurnEndReason {
        let turn = Turn {
            provider: &self.provider,
            tools: &self.tools,
            config: &self.config,
            sink: &self.sink,
            cancel: &self.cancel,
            session_id: None,
        };
        turn.run(&mut self.history, inbox).await
    }
}

fn tool_results(message: &Message) -> Vec<(String, bool, String)> {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => Some((tool_use_id.to_string(), *is_error, format!("{content:?}"))),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn loops_through_tool_calls_until_end_turn() {
    let provider = MockProvider::new(vec![
        tool_response(&[("t1", "echo", json!({ "text": "hi" }))]),
        text_response("done"),
    ]);
    let tools = ToolRegistry::new()
        .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
        .unwrap();
    let mut h = Harness::new(provider.clone(), tools);

    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::Completed);
    let roles: Vec<Role> = h.history.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [Role::User, Role::Assistant, Role::User, Role::Assistant]
    );
    assert_eq!(
        tool_results(&h.history[2]),
        [(
            "t1".into(),
            false,
            format!(
                "{:?}",
                [domain::message::ToolResultContent::Text { text: "hi".into() }]
            )
        )]
    );

    // 두 번째 요청에는 도구 결과가 들어 있어야 한다.
    assert_eq!(provider.request_count(), 2);
    assert_eq!(provider.requests.lock().unwrap()[1].messages.len(), 3);

    let events = h.sink.events();
    assert!(matches!(events.first(), Some(AgentEvent::TurnStarted)));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallRunning { name, .. } if name == "echo"))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::ToolCallFinished {
            is_error: false,
            ..
        }
    )));
    assert!(matches!(
        events.last(),
        Some(AgentEvent::TurnFinished {
            reason: TurnEndReason::Completed
        })
    ));
}

#[tokio::test]
async fn unknown_tool_and_invalid_json_become_error_results() {
    let invalid = ContentBlock::ToolUse {
        id: domain::ids::ToolCallId::new("t2"),
        name: "echo".into(),
        input: json!({}),
        input_error: Some("unexpected end".into()),
    };
    let unknown = ContentBlock::ToolUse {
        id: domain::ids::ToolCallId::new("t1"),
        name: "nope".into(),
        input: json!({}),
        input_error: None,
    };
    let provider = MockProvider::new(vec![
        vec![completed(vec![unknown, invalid], StopReason::ToolUse)],
        text_response("ok"),
    ]);
    let mut h = Harness::new(
        provider,
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
            .unwrap(),
    );

    h.run(&mut VecInbox::default()).await;

    let results = tool_results(&h.history[2]);
    assert_eq!(results.len(), 2);
    assert!(results[0].1 && results[0].2.contains("Unknown tool"));
    assert!(results[1].1 && results[1].2.contains("INVALID_JSON"));
}

#[tokio::test]
async fn cancel_during_tool_closes_every_call_and_stops() {
    let mut slow = FakeTool::new("slow", ToolKind::Act);
    slow.delay_ms = 5_000;
    let after = FakeTool::new("after", ToolKind::Act);
    let after_calls = after.calls.clone();
    let provider = MockProvider::new(vec![tool_response(&[
        ("t1", "slow", json!({})),
        ("t2", "after", json!({})),
    ])]);
    let mut h = Harness::new(
        provider.clone(),
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(slow).with(after))
            .unwrap(),
    );

    let cancel = h.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel.cancel();
    });
    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::Cancelled);
    let results = tool_results(h.history.last().unwrap());
    assert_eq!(results.len(), 2, "every tool_use needs a tool_result");
    assert!(results.iter().all(|(_, is_error, _)| *is_error));
    assert!(
        after_calls.lock().unwrap().is_empty(),
        "later calls must not run"
    );
    assert_eq!(provider.request_count(), 1);
}

#[tokio::test]
async fn cancel_while_waiting_for_model_leaves_history_unchanged() {
    // 응답이 없으므로 스트림이 끝나지 않는다.
    let mut h = Harness::new(MockProvider::new(vec![]), ToolRegistry::new());
    let cancel = h.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });

    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::Cancelled);
    assert_eq!(h.history.len(), 1);
}

#[tokio::test]
async fn observe_calls_run_in_parallel() {
    let mut a = FakeTool::new("a", ToolKind::Observe);
    a.delay_ms = 200;
    let mut b = FakeTool::new("b", ToolKind::Observe);
    b.delay_ms = 200;
    let provider = MockProvider::new(vec![
        tool_response(&[("t1", "a", json!({})), ("t2", "b", json!({}))]),
        text_response("ok"),
    ]);
    let mut h = Harness::new(
        provider,
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(a).with(b))
            .unwrap(),
    );

    let started = std::time::Instant::now();
    h.run(&mut VecInbox::default()).await;

    assert!(
        started.elapsed() < Duration::from_millis(390),
        "took {:?}",
        started.elapsed()
    );
    let ids: Vec<String> = tool_results(&h.history[2])
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(ids, ["t1", "t2"], "results keep the model's order");
}

#[tokio::test]
async fn stops_at_max_iterations() {
    let responses = (0..3)
        .map(|i| tool_response(&[(&format!("t{i}"), "echo", json!({ "text": i.to_string() }))]))
        .collect();
    let mut h = Harness::new(
        MockProvider::new(responses),
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
            .unwrap(),
    );
    h.config = config(3);

    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::MaxIterations);
    assert_eq!(h.history.last().unwrap().role, Role::User);
}

#[tokio::test]
async fn warns_after_three_identical_calls() {
    let same = || tool_response(&[("t", "echo", json!({ "text": "x" }))]);
    let provider = MockProvider::new(vec![same(), same(), same(), text_response("ok")]);
    let mut h = Harness::new(
        provider,
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
            .unwrap(),
    );

    h.run(&mut VecInbox::default()).await;

    let has_note = |m: &Message| {
        m.content.iter().any(
            |b| matches!(b, ContentBlock::Text { text } if text.contains("identical arguments")),
        )
    };
    assert!(!has_note(&h.history[4]));
    assert!(has_note(&h.history[6]));
}

#[tokio::test]
async fn queued_messages_join_the_next_request() {
    let provider = MockProvider::new(vec![
        tool_response(&[("t1", "echo", json!({ "text": "x" }))]),
        text_response("first done"),
        text_response("second done"),
    ]);
    let mut h = Harness::new(
        provider.clone(),
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
            .unwrap(),
    );

    // 첫 도구 결과와 함께 한 번, 응답이 끝난 뒤 또 한 번 사용자 메시지가 들어온다.
    struct Scripted(Vec<Vec<String>>);
    impl Inbox for Scripted {
        fn drain(&mut self) -> Vec<String> {
            if self.0.is_empty() {
                Vec::new()
            } else {
                self.0.remove(0)
            }
        }
    }
    let mut inbox = Scripted(vec![vec!["also this".into()], vec!["one more".into()]]);
    let reason = h.run(&mut inbox).await;

    assert_eq!(reason, TurnEndReason::Completed);
    assert_eq!(provider.request_count(), 3);
    let with_results = &h.history[2];
    assert!(
        matches!(with_results.content.last(), Some(ContentBlock::Text { text }) if text == "also this")
    );
    assert_eq!(h.history[4], Message::user_text("one more"));
}

#[tokio::test]
async fn max_tokens_closes_truncated_tool_calls() {
    let provider = MockProvider::new(vec![tool_response_with_stop(
        &[("t1", "echo", json!({ "text": "x" }))],
        StopReason::MaxTokens,
    )]);
    let mut h = Harness::new(
        provider,
        ToolRegistry::new()
            .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
            .unwrap(),
    );

    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::MaxTokens);
    let results = tool_results(h.history.last().unwrap());
    assert_eq!(results.len(), 1);
    assert!(results[0].1);
}

#[tokio::test]
async fn todo_write_emits_the_plan_while_the_tool_runs() {
    let provider = MockProvider::new(vec![
        tool_response(&[(
            "t1",
            "todo_write",
            json!({ "todos": [{ "content": "앱 열기", "status": "in_progress" }] }),
        )]),
        text_response("done"),
    ]);
    let tools = ToolRegistry::new().with_toolset(agent_toolset()).unwrap();
    let mut harness = Harness::new(provider, tools);

    let reason = harness.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::Completed);
    let events = harness.sink.events();
    let position = |predicate: &dyn Fn(&AgentEvent) -> bool| events.iter().position(predicate);
    let running = position(&|e| matches!(e, AgentEvent::ToolCallRunning { .. })).unwrap();
    let updated = position(&|e| {
        *e == AgentEvent::TodoUpdated {
            todos: vec![TodoItem {
                content: "앱 열기".into(),
                status: TodoStatus::InProgress,
            }],
        }
    })
    .unwrap();
    let finished = position(&|e| {
        matches!(
            e,
            AgentEvent::ToolCallFinished {
                is_error: false,
                ..
            }
        )
    })
    .unwrap();
    assert!(running < updated && updated < finished);
}

fn echo_tools() -> ToolRegistry {
    ToolRegistry::new()
        .with_toolset(Toolset::new("test", "Test", "").with(crate::tools::EchoTool))
        .unwrap()
}

fn first_text(message: &Message) -> &str {
    match &message.content[0] {
        ContentBlock::Text { text } => text,
        other => panic!("not text: {other:?}"),
    }
}

#[tokio::test]
async fn compacts_old_history_once_over_the_threshold() {
    let provider = MockProvider::new(vec![
        tool_response(&[("t1", "echo", json!({ "text": "a" }))]),
        tool_response(&[("t2", "echo", json!({ "text": "b" }))]),
        text_response("SUMMARY"),
        text_response("done"),
    ]);
    let mut h = Harness::new(provider.clone(), echo_tools());
    h.config.compaction = CompactionConfig {
        context_window: 1000,
        keep_recent: 1,
        ..CompactionConfig::default()
    };
    // 임계치(800토큰)를 넘는 첫 메시지.
    h.history = vec![Message::user_text("x".repeat(3000))];

    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::Completed);
    // 앞의 두 요청은 요약할 구간이 없어 그대로 보낸다. 세 번째가 요약 요청이다.
    let requests = provider.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 4);
    let summary_request = &requests[2].messages;
    assert_eq!(summary_request.len(), 3);
    assert!(matches!(
        summary_request[2].content.last(),
        Some(ContentBlock::Text { text }) if text == crate::compaction::SUMMARY_REQUEST
    ));

    // 요약 메시지 + 남긴 최근 응답과 그 결과로 다시 요청한다.
    let after = &requests[3].messages;
    let roles: Vec<Role> = after.iter().map(|m| m.role).collect();
    assert_eq!(roles, [Role::User, Role::Assistant, Role::User]);
    assert!(first_text(&after[0]).contains("SUMMARY"));
    assert!(matches!(
        &after[1].content[0],
        ContentBlock::ToolUse { id, .. } if id.to_string() == "t2"
    ));
    assert_eq!(h.history.len(), 4);

    let events = h.sink.events();
    let compacted: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Compacted { summary, replaced } => Some((summary, replaced)),
            _ => None,
        })
        .collect();
    assert_eq!(compacted.len(), 1);
    assert_eq!(compacted[0].0, "SUMMARY");
    assert_eq!(compacted[0].1.len(), 3);
    // 요약 응답은 UI로 흘려보내지 않는다.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::TextDelta { text } if text == "SUMMARY"))
    );
}

#[tokio::test]
async fn context_overflow_error_compacts_and_retries() {
    let overflow = domain::provider::ProviderError::Http {
        status: 400,
        message: "prompt is too long: 210000 tokens > 200000 maximum".into(),
    };
    let ok = |events: Vec<domain::provider::StreamEvent>| events.into_iter().map(Ok).collect();
    let provider = MockProvider::from_results(vec![
        ok(tool_response(&[("t1", "echo", json!({ "text": "a" }))])),
        ok(tool_response(&[("t2", "echo", json!({ "text": "b" }))])),
        vec![Err(overflow)],
        ok(text_response("SUMMARY")),
        ok(text_response("done")),
    ]);
    let mut h = Harness::new(provider.clone(), echo_tools());
    h.config.compaction.keep_recent = 1;

    let reason = h.run(&mut VecInbox::default()).await;

    assert_eq!(reason, TurnEndReason::Completed);
    assert_eq!(provider.request_count(), 5);
    assert!(first_text(&h.history[0]).contains("SUMMARY"));
    let events = h.sink.events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::Compacted { .. }))
    );
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
}
