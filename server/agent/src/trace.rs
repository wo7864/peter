//! 추적 묶기: 한 턴의 메모리 검색과 모델 호출·도구 실행을 같은 추적에 넣는다.
//!
//! 검색은 메시지를 보낼 때, 모델 호출은 그 뒤 세션 턴에서 일어난다. 그래서 세션마다 "다음 턴"의
//! 추적 id를 먼저 만들어 두고, 턴이 시작될 때 가져간다. 추적 대상이 없으면 아무것도 하지 않는다.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use domain::{
    ids::SessionId,
    sys::lock,
    trace::{Span, Tracer},
};

use crate::{memory::hash, redact::redact};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnTrace {
    pub trace_id: String,
    /// 뿌리 구간 id.
    pub root_id: String,
}

impl Default for TurnTrace {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnTrace {
    /// 새 추적 id와 뿌리 구간 id.
    pub fn new() -> Self {
        Self {
            trace_id: uuid::Uuid::new_v4().simple().to_string(),
            root_id: new_span_id(),
        }
    }
}

pub fn new_span_id() -> String {
    let mut id = uuid::Uuid::new_v4().simple().to_string();
    id.truncate(16);
    id
}

/// 메시지·도구 본문을 추적에 어떻게 내보낼지.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ContentMode {
    /// 보내지 않는다.
    #[default]
    Off,
    /// 본문 대신 해시와 글자 수만.
    Hash,
    /// 비밀값을 가린 본문.
    Full,
}

#[derive(Default)]
pub struct Tracing {
    tracer: Option<Arc<dyn Tracer>>,
    content: ContentMode,
    pending: Mutex<HashMap<SessionId, TurnTrace>>,
}

impl std::fmt::Debug for Tracing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tracing")
            .field("enabled", &self.enabled())
            .field("content", &self.content)
            .finish_non_exhaustive()
    }
}

impl Tracing {
    pub fn new(tracer: Arc<dyn Tracer>, content: ContentMode) -> Self {
        Self {
            tracer: Some(tracer),
            content,
            pending: Mutex::default(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.tracer.is_some()
    }

    /// 이 세션의 다음 턴 추적. 없으면 만든다.
    pub fn upcoming(&self, session: &SessionId) -> TurnTrace {
        lock(&self.pending)
            .entry(session.clone())
            .or_default()
            .clone()
    }

    /// 지금 시작하는 턴의 추적을 가져간다.
    pub fn begin(&self, session: &SessionId) -> TurnTrace {
        lock(&self.pending).remove(session).unwrap_or_default()
    }

    pub fn record(&self, mut span: Span) {
        let Some(tracer) = &self.tracer else {
            return;
        };
        let content = |body: Option<String>| match (self.content, body) {
            (ContentMode::Off, _) | (_, None) => None,
            (ContentMode::Hash, Some(body)) => Some(format!(
                "hash={:016x} chars={}",
                hash(&redact(&body)),
                body.chars().count()
            )),
            (ContentMode::Full, Some(body)) => Some(redact(&body).into_owned()),
        };
        span.input = content(span.input.take());
        span.output = content(span.output.take());
        span.error = span.error.take().map(|error| redact(&error).into_owned());
        tracer.record(span);
    }
}

#[cfg(test)]
mod tests {
    use domain::trace::SpanKind;

    use super::*;

    #[derive(Default)]
    struct Collected(Mutex<Vec<Span>>);

    impl Tracer for Collected {
        fn record(&self, span: Span) {
            lock(&self.0).push(span);
        }
    }

    #[test]
    fn a_turn_takes_the_trace_made_for_it() {
        let tracing = Tracing::default();
        let session = SessionId::new("s1");
        let upcoming = tracing.upcoming(&session);
        assert_eq!(tracing.begin(&session), upcoming);
        assert_ne!(tracing.begin(&session), upcoming);
        assert_eq!(upcoming.trace_id.len(), 32);
        assert_eq!(upcoming.root_id.len(), 16);
    }

    #[test]
    fn content_is_dropped_unless_captured() {
        let hashed = format!("hash={:016x} chars=6", hash("secret"));
        for (capture, expected) in [
            (ContentMode::Off, None),
            (ContentMode::Hash, Some(hashed)),
            (ContentMode::Full, Some("secret".to_owned())),
        ] {
            let collected = Arc::new(Collected::default());
            Tracing::new(Arc::clone(&collected) as _, capture).record(Span {
                kind: SpanKind::Generation,
                input: Some("secret".into()),
                ..Span::default()
            });
            assert_eq!(lock(&collected.0)[0].input, expected);
        }
    }
}
