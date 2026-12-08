//! CLI 실행 한 번의 이벤트를 그대로 넘기면서 추적에 쓸 것(답 글, 첫 글 시각, 도구 구간)을 모은다.

use std::{collections::HashMap, sync::Mutex};

use agent::trace::{Tracing, TurnTrace, new_span_id};
use domain::{
    event::{AgentEvent, EventSink},
    sys::{lock, now_millis},
    trace::{Span, SpanKind},
};

#[derive(Default)]
struct Seen {
    text: String,
    first_token_ms: Option<u64>,
    /// 진행 중인 도구 호출: id → 시작한 구간.
    tools: HashMap<String, Span>,
}

pub(crate) struct Observe<'a> {
    inner: &'a dyn EventSink,
    tracing: &'a Tracing,
    turn: &'a TurnTrace,
    /// 도구 구간의 부모(이 실행의 모델 호출 구간).
    parent: &'a str,
    session: &'a str,
    seen: Mutex<Seen>,
}

impl<'a> Observe<'a> {
    pub fn new(
        inner: &'a dyn EventSink,
        tracing: &'a Tracing,
        turn: &'a TurnTrace,
        parent: &'a str,
        session: &'a str,
    ) -> Self {
        Self {
            inner,
            tracing,
            turn,
            parent,
            session,
            seen: Mutex::default(),
        }
    }

    /// `(답 글, 첫 글 시각)`.
    pub fn finish(&self) -> (String, Option<u64>) {
        let mut seen = lock(&self.seen);
        (std::mem::take(&mut seen.text), seen.first_token_ms)
    }

    fn watch(&self, event: &AgentEvent) {
        let mut seen = lock(&self.seen);
        match event {
            AgentEvent::TextDelta { text } => {
                seen.first_token_ms.get_or_insert_with(now_millis);
                seen.text.push_str(text);
            }
            AgentEvent::ToolCallRunning { id, name, input } => {
                let span = Span {
                    trace_id: self.turn.trace_id.clone(),
                    id: new_span_id(),
                    parent: Some(self.parent.to_owned()),
                    name: name.clone(),
                    kind: SpanKind::Tool,
                    start_ms: now_millis(),
                    session: Some(self.session.to_owned()),
                    input: Some(input.to_string()),
                    ..Span::default()
                };
                seen.tools.insert(id.to_string(), span);
            }
            AgentEvent::ToolCallFinished {
                id,
                summary,
                is_error,
                ..
            } => {
                if let Some(mut span) = seen.tools.remove(&id.to_string()) {
                    span.end_ms = now_millis();
                    span.output = Some(summary.clone());
                    span.error = is_error.then(|| "tool failed".to_owned());
                    self.tracing.record(span);
                }
            }
            _ => {}
        }
    }
}

impl EventSink for Observe<'_> {
    fn emit(&self, event: AgentEvent) {
        if self.tracing.enabled() {
            self.watch(&event);
        }
        self.inner.emit(event);
    }
}
