//! CLI 실행 한 번의 이벤트를 그대로 넘기면서 추적에 쓸 것(답 글, 첫 글 시각, 도구 구간)을 모은다.

use std::{collections::HashMap, sync::Mutex};

use agent::{
    TraceTags, estimate_tokens,
    trace::{Tracing, TurnTrace, new_span_id},
};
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
    /// 끝난 도구 결과 요약의 토큰 추정 합(요약이라 실제보다 작을 수 있다).
    tool_result_tokens: u64,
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

    /// 이 실행에서 모델에게 돌려준 도구 결과의 토큰 추정.
    pub fn tool_result_tokens(&self) -> u64 {
        lock(&self.seen).tool_result_tokens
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
                    seen.tool_result_tokens += estimate_tokens(summary);
                    span.output = Some(summary.clone());
                    span.error = is_error.then(|| "tool failed".to_owned());
                    self.tracing.record(span);
                }
            }
            _ => {}
        }
    }
}

/// 모델 호출 구간(과 그 뿌리)에 붙일 속성. 본문은 담지 않는다.
pub(crate) struct CallAttrs<'a> {
    pub provider: &'a str,
    pub tags: &'a TraceTags,
    pub attempt: u32,
    pub resumed: bool,
    /// 새 CLI 세션으로 시작한 이유(`new`, `idle`, `context`, `missing_session`).
    pub fresh_reason: Option<&'a str>,
    pub retry: bool,
    /// 프롬프트 덩어리별 토큰 추정.
    pub sections: &'a [(String, u64)],
}

impl CallAttrs<'_> {
    pub fn role(&self) -> &str {
        self.tags.role.as_deref().unwrap_or("unknown")
    }

    pub fn metadata(&self) -> Vec<(String, String)> {
        let mut out = vec![
            ("provider".to_owned(), self.provider.to_owned()),
            ("role".to_owned(), self.role().to_owned()),
            ("attempt".to_owned(), self.attempt.to_string()),
            ("resumed".to_owned(), self.resumed.to_string()),
            (
                "turn_kind".to_owned(),
                if self.resumed { "resumed" } else { "fresh" }.to_owned(),
            ),
            ("retry".to_owned(), self.retry.to_string()),
            (
                "failover".to_owned(),
                self.tags.failover.clone().unwrap_or_else(|| "false".into()),
            ),
        ];
        // agy는 사용량을 대화 누적으로 주는데, 지금은 턴 몫으로 바꿔 기록한다. 이 표시가 없는 Gemini 기록은 누적값이다.
        if self.provider == "gemini" {
            out.push(("usage_mode".to_owned(), "delta".to_owned()));
        }
        if let Some(reason) = self.fresh_reason.filter(|_| !self.resumed) {
            out.push(("fresh_reason".into(), reason.to_owned()));
        }
        if let Some(project) = &self.tags.project {
            out.push(("project_id".into(), project.clone()));
        }
        if let Some(route) = &self.tags.route {
            out.push(("route".into(), route.clone()));
        }
        out.extend(
            self.sections
                .iter()
                .map(|(name, tokens)| (format!("est_tokens_{name}"), tokens.to_string())),
        );
        out
    }

    /// 추적 전체에 붙일 태그(대시보드에서 거르고 묶는 기준).
    pub fn trace_tags(&self, model: &str) -> Vec<String> {
        let mut out = vec![
            format!("role:{}", self.role()),
            format!("cli:{}", self.provider),
            format!("model:{model}"),
            format!("turn:{}", if self.resumed { "resumed" } else { "fresh" }),
        ];
        if let Some(route) = &self.tags.route {
            out.push(format!("route:{route}"));
        }
        if let Some(project) = &self.tags.project {
            out.push(format!("project:{project}"));
        }
        if self.retry {
            out.push("retry".into());
        }
        if self.tags.failover.is_some() {
            out.push("failover".into());
        }
        out
    }
}

/// 프롬프트 덩어리 목록에 이번 입력 몫과, 이어 하는 세션이 이미 들고 있는 몫을 더한다.
/// `prompt_tokens`는 이번에 CLI에 보내는 글 전체의 추정, `carried`는 `(세션 바탕, 대화 기록)` 추정이다.
pub(crate) fn prompt_sections(
    known: &[(String, u64)],
    prompt_tokens: u64,
    carried: Option<(u64, u64)>,
) -> Vec<(String, u64)> {
    let mut tags = TraceTags::default();
    for (name, tokens) in known {
        tags.add_section(name, *tokens);
    }
    let known_sum: u64 = known.iter().map(|(_, tokens)| tokens).sum();
    tags.add_section("message", prompt_tokens.saturating_sub(known_sum));
    if let Some((base, history)) = carried {
        tags.add_section("session_base", base);
        tags.add_section("history", history);
    }
    tags.sections
}

impl EventSink for Observe<'_> {
    fn emit(&self, event: AgentEvent) {
        if self.tracing.enabled() {
            self.watch(&event);
        }
        self.inner.emit(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_split_the_prompt_and_add_what_a_resumed_session_carries() {
        let known = vec![("memory".to_owned(), 30), ("search".to_owned(), 20)];
        let fresh = prompt_sections(&known, 100, None);
        assert_eq!(
            fresh,
            vec![
                ("memory".to_owned(), 30),
                ("search".to_owned(), 20),
                ("message".to_owned(), 50),
            ]
        );
        let resumed = prompt_sections(&[], 12, Some((400, 900)));
        assert_eq!(resumed[0], ("message".to_owned(), 12));
        assert_eq!(resumed[1], ("session_base".to_owned(), 400));
        assert_eq!(resumed[2], ("history".to_owned(), 900));
    }

    #[test]
    fn attributes_name_the_role_route_and_flags_without_content() {
        let tags = TraceTags {
            role: Some("coordinator".into()),
            project: Some("p1".into()),
            route: Some("think".into()),
            failover: Some("quota".into()),
            sections: Vec::new(),
        };
        let attrs = CallAttrs {
            provider: "claude",
            tags: &tags,
            attempt: 2,
            resumed: false,
            fresh_reason: Some("idle"),
            retry: true,
            sections: &[("memory".into(), 7)],
        };
        let metadata = attrs.metadata();
        let get = |key: &str| {
            metadata
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(get("role"), Some("coordinator"));
        assert_eq!(get("turn_kind"), Some("fresh"));
        assert_eq!(get("fresh_reason"), Some("idle"));
        assert_eq!(get("retry"), Some("true"));
        assert_eq!(get("failover"), Some("quota"));
        assert_eq!(get("route"), Some("think"));
        assert_eq!(get("est_tokens_memory"), Some("7"));
        let tags = attrs.trace_tags("claude-opus");
        for expected in [
            "role:coordinator",
            "cli:claude",
            "model:claude-opus",
            "turn:fresh",
            "route:think",
            "retry",
            "failover",
        ] {
            assert!(tags.iter().any(|tag| tag == expected), "{expected}");
        }
    }
}
