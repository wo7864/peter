//! 작업 라우터. 메시지마다 무거운 생각·계획은 Claude로, 코딩·가벼운 일은 Gemini로 보낸다.
//!
//! - 사용자가 맨 앞에 `/claude`·`/think`·`/plan` 또는 `/gemini`·`/code`·`/quick`을 쓰면 그대로 따른다.
//! - 아니면 [`classify`]의 규칙(키워드·길이)으로 고른다. 규칙은 추정이라 바꾸기 쉽게 한곳에 모았다.
//! - 두 모델은 대화 기록을 따로 가진다. 한쪽이 놓친 직전 대화는 다음에 그쪽으로 갈 때 요약 대신 원문(잘라서)으로 붙인다.

use std::sync::{Arc, Mutex};

use agent::{BackendInfo, Conversation, ConversationFactory, ConversationOptions, TurnContext};
use async_trait::async_trait;
use domain::{
    event::{AgentEvent, EventSink, TurnEndReason},
    usage::{AccountUsage, UsageSource},
};
use serde_json::{Value, json};

use crate::meter::lock;

/// 놓친 대화를 붙일 때 최대 글자 수.
const RECAP_CHARS: usize = 8000;
/// 기록해 두는 최근 대화 수.
const KEEP_EXCHANGES: usize = 20;
/// 이보다 긴 요청은 생각할 거리가 많다고 보고 Claude로 보낸다.
const LONG_REQUEST_CHARS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Claude,
    Gemini,
}

impl Route {
    fn index(self) -> usize {
        match self {
            Self::Claude => 0,
            Self::Gemini => 1,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Gemini => "gemini",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "claude" => Some(Self::Claude),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }
}

/// 무거운 생각·계획으로 보는 말(소문자로 비교).
const HEAVY_WORDS: &[&str] = &[
    "계획",
    "기획",
    "설계",
    "전략",
    "분석",
    "검토",
    "비교",
    "조사",
    "리서치",
    "아키텍처",
    "장단점",
    "판단",
    "결정",
    "고민",
    "추론",
    "원인",
    "로드맵",
    "깊이",
    "심층",
    "꼼꼼",
    "plan",
    "design",
    "architect",
    "strategy",
    "analy",
    "research",
    "compare",
    "trade-off",
    "tradeoff",
    "review",
    "reason",
    "root cause",
    "think",
];

const DIRECT: &str = "직접 지정";

/// `(경로, 앞의 명령어를 뗀 글, 이유)`.
pub fn classify(text: &str, default: Route) -> (Route, String, &'static str) {
    let trimmed = text.trim_start();
    for (prefix, route) in [
        ("/claude", Route::Claude),
        ("/think", Route::Claude),
        ("/plan", Route::Claude),
        ("/gemini", Route::Gemini),
        ("/code", Route::Gemini),
        ("/quick", Route::Gemini),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return (route, rest.trim_start().to_owned(), DIRECT);
        }
    }
    let lower = text.to_lowercase();
    if HEAVY_WORDS.iter().any(|word| lower.contains(word)) {
        return (Route::Claude, text.to_owned(), "생각·계획 요청");
    }
    if text.chars().count() > LONG_REQUEST_CHARS {
        return (Route::Claude, text.to_owned(), "긴 요청");
    }
    (default, text.to_owned(), "기본")
}

/// 턴의 글 묶음을 분류한다. 세션이 맨 앞에 현재 시각 줄을 붙이므로, 접두어는 글마다 맨 앞에서 찾는다.
/// 접두어가 있는 글이 있으면 그 글에서 접두어를 떼고 그 경로로 보낸다. 없으면 합친 글로 [`classify`]한다.
fn classify_texts(texts: &[String], default: Route) -> (Route, String, &'static str) {
    for (index, text) in texts.iter().enumerate() {
        let (route, rest, reason) = classify(text, default);
        if reason == DIRECT {
            let mut texts = texts.to_vec();
            texts[index] = rest;
            return (route, texts.join("\n\n"), reason);
        }
    }
    classify(&texts.join("\n\n"), default)
}

pub struct RouterBackend {
    claude: Arc<dyn ConversationFactory>,
    gemini: Arc<dyn ConversationFactory>,
    claude_usage: Arc<dyn UsageSource>,
    gemini_usage: Arc<dyn UsageSource>,
    default: Route,
}

impl RouterBackend {
    pub fn new(
        claude: (Arc<dyn ConversationFactory>, Arc<dyn UsageSource>),
        gemini: (Arc<dyn ConversationFactory>, Arc<dyn UsageSource>),
        default: Route,
    ) -> Self {
        Self {
            claude: claude.0,
            claude_usage: claude.1,
            gemini: gemini.0,
            gemini_usage: gemini.1,
            default,
        }
    }

    pub fn usage_source(&self) -> Arc<dyn UsageSource> {
        Arc::new(RouterUsage(vec![
            Arc::clone(&self.claude_usage),
            Arc::clone(&self.gemini_usage),
        ]))
    }

    fn factory(&self, route: Route) -> &Arc<dyn ConversationFactory> {
        match route {
            Route::Claude => &self.claude,
            Route::Gemini => &self.gemini,
        }
    }
}

impl ConversationFactory for RouterBackend {
    fn create(&self, options: &ConversationOptions) -> Box<dyn Conversation> {
        Box::new(RoutedConversation {
            inner: [self.claude.create(options), self.gemini.create(options)],
            models: [self.claude.info().model, self.gemini.info().model],
            exchanges: Vec::new(),
            seen: [0, 0],
            default: self.default,
        })
    }

    fn restore(
        &self,
        state: Value,
        options: &ConversationOptions,
    ) -> Result<Box<dyn Conversation>, String> {
        let exchanges: Vec<Exchange> = state["exchanges"]
            .as_array()
            .map(|items| items.iter().filter_map(Exchange::from_json).collect())
            .unwrap_or_default();
        let seen = |name: &str| {
            state["seen"][name]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(exchanges.len())
                .min(exchanges.len())
        };
        Ok(Box::new(RoutedConversation {
            inner: [
                self.claude.restore(state["claude"].clone(), options)?,
                self.gemini.restore(state["gemini"].clone(), options)?,
            ],
            models: [self.claude.info().model, self.gemini.info().model],
            seen: [seen("claude"), seen("gemini")],
            exchanges,
            default: self.default,
        }))
    }

    fn supports_work_dir(&self) -> bool {
        self.claude.supports_work_dir() && self.gemini.supports_work_dir()
    }

    fn info(&self) -> BackendInfo {
        BackendInfo {
            backend: "router".into(),
            model: format!(
                "{} + {}",
                self.claude.info().model,
                self.gemini.info().model
            ),
        }
    }

    fn discard(&self, state: &Value) {
        for route in [Route::Claude, Route::Gemini] {
            self.factory(route).discard(&state[route.name()]);
        }
    }
}

#[derive(Debug, Clone)]
struct Exchange {
    route: Route,
    user: String,
    assistant: String,
}

impl Exchange {
    fn to_json(&self) -> Value {
        json!({ "route": self.route.name(), "user": self.user, "assistant": self.assistant })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            route: Route::parse(value["route"].as_str()?)?,
            user: value["user"].as_str()?.to_owned(),
            assistant: value["assistant"].as_str().unwrap_or_default().to_owned(),
        })
    }
}

struct RoutedConversation {
    /// `Route::index` 순서(Claude, Gemini).
    inner: [Box<dyn Conversation>; 2],
    models: [String; 2],
    exchanges: Vec<Exchange>,
    /// 각 모델이 이미 아는 대화 수(`exchanges` 기준).
    seen: [usize; 2],
    default: Route,
}

impl RoutedConversation {
    /// 이 모델이 놓친 대화를 붙인 입력.
    fn with_recap(&self, route: Route, text: String) -> String {
        let missed = &self.exchanges[self.seen[route.index()]..];
        if missed.is_empty() {
            return text;
        }
        let mut recap = String::new();
        for exchange in missed {
            recap.push_str(&format!(
                "[{}]\nUser: {}\nAssistant: {}\n\n",
                exchange.route.name(),
                exchange.user,
                exchange.assistant
            ));
        }
        let recap = crate::run::tail(&recap, RECAP_CHARS);
        format!(
            "<context>\nWhile you were away, another model handled these turns of this same conversation with the user:\n\n{recap}\n</context>\n\n{text}"
        )
    }

    fn remember(&mut self, route: Route, user: String, assistant: String) {
        self.exchanges.push(Exchange {
            route,
            user,
            assistant,
        });
        self.seen[route.index()] = self.exchanges.len();
        if self.exchanges.len() > KEEP_EXCHANGES {
            let drop = self.exchanges.len() - KEEP_EXCHANGES;
            self.exchanges.drain(..drop);
            for seen in &mut self.seen {
                *seen = seen.saturating_sub(drop);
            }
        }
    }
}

#[async_trait]
impl Conversation for RoutedConversation {
    async fn run_turn(&mut self, texts: Vec<String>, context: TurnContext<'_>) -> TurnEndReason {
        let (route, text, reason) = classify_texts(&texts, self.default);
        let model = &self.models[route.index()];
        tracing::info!(route = route.name(), %model, reason, "routed turn");
        let input = self.with_recap(route, text.clone());

        let collect = Collect {
            inner: context.sink,
            text: Mutex::default(),
            note: Mutex::new(Some(format!("→ {model} ({reason})\n"))),
        };
        let reason = self.inner[route.index()]
            .run_turn(
                vec![input],
                TurnContext {
                    inbox: context.inbox,
                    sink: &collect,
                    cancel: context.cancel,
                    session_id: context.session_id,
                },
            )
            .await;
        let assistant = std::mem::take(&mut *lock(&collect.text));
        self.remember(route, text, assistant);
        reason
    }

    fn state(&self) -> Value {
        json!({
            "router": 1,
            "claude": self.inner[0].state(),
            "gemini": self.inner[1].state(),
            "exchanges": self.exchanges.iter().map(Exchange::to_json).collect::<Vec<_>>(),
            "seen": { "claude": self.seen[0], "gemini": self.seen[1] },
        })
    }
}

/// 이벤트를 그대로 넘기면서 답 글만 모아 둔다. 턴이 시작되면 고른 모델을 생각 글로 한 번 알린다.
struct Collect<'a> {
    inner: &'a dyn EventSink,
    text: Mutex<String>,
    note: Mutex<Option<String>>,
}

impl EventSink for Collect<'_> {
    fn emit(&self, event: AgentEvent) {
        if let AgentEvent::TextDelta { text } = &event {
            lock(&self.text).push_str(text);
        }
        let started = matches!(event, AgentEvent::TurnStarted);
        self.inner.emit(event);
        if started && let Some(text) = lock(&self.note).take() {
            self.inner.emit(AgentEvent::ThinkingDelta { text });
        }
    }
}

struct RouterUsage(Vec<Arc<dyn UsageSource>>);

#[async_trait]
impl UsageSource for RouterUsage {
    /// 하나만 고르라면 Claude(무거운 일) 쪽.
    async fn usage(&self) -> Option<AccountUsage> {
        self.usages().await.into_iter().next()
    }

    async fn usages(&self) -> Vec<AccountUsage> {
        let mut usages = Vec::new();
        for source in &self.0 {
            usages.extend(source.usages().await);
        }
        usages
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_after_the_clock_line_still_counts() {
        let texts = vec![
            "[현재 시각: 2026-12-07 04:00]".to_owned(),
            "/think 이 코드 고쳐 줘".to_owned(),
        ];
        let (route, text, _) = classify_texts(&texts, Route::Gemini);
        assert_eq!(route, Route::Claude);
        assert_eq!(text, "[현재 시각: 2026-12-07 04:00]\n\n이 코드 고쳐 줘");
    }

    #[test]
    fn explicit_prefix_wins() {
        let (route, text, _) = classify("/think 이 코드 고쳐 줘", Route::Gemini);
        assert_eq!(route, Route::Claude);
        assert_eq!(text, "이 코드 고쳐 줘");
        let (route, text, _) = classify("/code 다음 분기 계획 세워 줘", Route::Claude);
        assert_eq!(route, Route::Gemini);
        assert_eq!(text, "다음 분기 계획 세워 줘");
        // 접두어 뒤에 글자가 붙으면 명령어가 아니다.
        let (route, _, _) = classify("/coder 이름", Route::Claude);
        assert_eq!(route, Route::Claude);
    }

    #[test]
    fn heavy_and_long_requests_go_to_claude() {
        assert_eq!(
            classify("이사 계획을 세워 줘", Route::Gemini).0,
            Route::Claude
        );
        assert_eq!(
            classify("Compare these two designs", Route::Gemini).0,
            Route::Claude
        );
        assert_eq!(classify(&"가".repeat(700), Route::Gemini).0, Route::Claude);
        assert_eq!(classify("카톡 열어 줘", Route::Gemini).0, Route::Gemini);
    }

    struct Stub;

    #[async_trait]
    impl Conversation for Stub {
        async fn run_turn(&mut self, _: Vec<String>, _: TurnContext<'_>) -> TurnEndReason {
            TurnEndReason::Completed
        }
        fn state(&self) -> Value {
            Value::Null
        }
    }

    fn routed() -> RoutedConversation {
        RoutedConversation {
            inner: [Box::new(Stub), Box::new(Stub)],
            models: ["c".into(), "g".into()],
            exchanges: Vec::new(),
            seen: [0, 0],
            default: Route::Gemini,
        }
    }

    #[test]
    fn recaps_only_missed_turns() {
        let mut conversation = routed();
        conversation.remember(Route::Gemini, "q1".into(), "a1".into());
        assert_eq!(
            conversation.with_recap(Route::Gemini, "next".into()),
            "next"
        );
        let recap = conversation.with_recap(Route::Claude, "next".into());
        assert!(recap.contains("User: q1\nAssistant: a1"));
        assert!(recap.ends_with("next"));
        conversation.remember(Route::Claude, "q2".into(), "a2".into());
        assert_eq!(conversation.seen, [2, 1]);
        let recap = conversation.with_recap(Route::Gemini, "x".into());
        assert!(recap.contains("q2") && !recap.contains("q1"));
    }

    #[test]
    fn keeps_a_bounded_history() {
        let mut conversation = routed();
        for n in 0..30 {
            conversation.remember(Route::Gemini, format!("q{n}"), String::new());
        }
        assert_eq!(conversation.exchanges.len(), KEEP_EXCHANGES);
        assert_eq!(conversation.seen, [0, KEEP_EXCHANGES]);
    }
}
