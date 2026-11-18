//! 테스트용 가짜 구현.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use domain::{
    event::{AgentEvent, EventSink},
    ids::ToolCallId,
    message::{ContentBlock, Message, Role},
    provider::{
        ChatRequest, Provider, ProviderError, ProviderStream, StopReason, StreamEvent, ToolSpec,
        Usage,
    },
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

/// 응답 하나를 이루는 스트림 항목들.
type Response = Vec<Result<StreamEvent, ProviderError>>;

/// 미리 정해둔 응답을 순서대로 돌려주고, 받은 요청을 기록한다.
/// 응답이 바닥나면 끝나지 않는 스트림을 돌려준다(중단 테스트용).
#[derive(Clone, Default)]
pub struct MockProvider {
    responses: Arc<Mutex<VecDeque<Response>>>,
    pub requests: Arc<Mutex<Vec<ChatRequest>>>,
}

impl MockProvider {
    pub fn new(responses: Vec<Vec<StreamEvent>>) -> Self {
        Self::from_results(
            responses
                .into_iter()
                .map(|events| events.into_iter().map(Ok).collect())
                .collect(),
        )
    }

    /// 스트림 중간에 에러를 낼 수 있는 응답들.
    pub fn from_results(responses: Vec<Response>) -> Self {
        Self {
            responses: Arc::new(Mutex::new(responses.into())),
            requests: Arc::default(),
        }
    }

    pub fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

impl Provider for MockProvider {
    fn stream(&self, request: ChatRequest) -> ProviderStream {
        self.requests.lock().unwrap().push(request);
        match self.responses.lock().unwrap().pop_front() {
            Some(events) => stream::iter(events).boxed(),
            None => stream::pending().boxed(),
        }
    }
}

pub fn text_response(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        completed(
            vec![ContentBlock::Text { text: text.into() }],
            StopReason::EndTurn,
        ),
    ]
}

pub fn tool_response(calls: &[(&str, &str, Value)]) -> Vec<StreamEvent> {
    tool_response_with_stop(calls, StopReason::ToolUse)
}

pub fn tool_response_with_stop(
    calls: &[(&str, &str, Value)],
    stop: StopReason,
) -> Vec<StreamEvent> {
    let blocks = calls
        .iter()
        .map(|(id, name, input)| ContentBlock::ToolUse {
            id: ToolCallId::new(*id),
            name: (*name).into(),
            input: input.clone(),
            input_error: None,
        })
        .collect();
    vec![completed(blocks, stop)]
}

pub fn completed(content: Vec<ContentBlock>, stop: StopReason) -> StreamEvent {
    StreamEvent::Completed {
        message: Message {
            role: Role::Assistant,
            content,
        },
        stop,
        usage: Usage::default(),
    }
}

/// 받은 이벤트를 모아두는 싱크.
#[derive(Default)]
pub struct RecordingSink {
    pub events: Mutex<Vec<AgentEvent>>,
}

impl RecordingSink {
    pub fn events(&self) -> Vec<AgentEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl EventSink for RecordingSink {
    fn emit(&self, event: AgentEvent) {
        self.events.lock().unwrap().push(event);
    }
}

/// 실행 기록을 남기는 가짜 도구.
pub struct FakeTool {
    pub name: &'static str,
    pub kind: ToolKind,
    pub delay_ms: u64,
    pub calls: Arc<Mutex<Vec<Value>>>,
}

impl FakeTool {
    pub fn new(name: &'static str, kind: ToolKind) -> Self {
        Self {
            name,
            kind,
            delay_ms: 0,
            calls: Arc::default(),
        }
    }
}

#[async_trait]
impl Tool for FakeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name.into(),
            description: "fake".into(),
            input_schema: json!({ "type": "object" }),
        }
    }

    fn kind(&self) -> ToolKind {
        self.kind
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        self.calls.lock().unwrap().push(input.clone());
        if self.delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
        }
        ToolOutput::text(format!("{} ok", self.name))
    }
}
