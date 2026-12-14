//! 작업 라우터. 메시지마다 무거운 생각·계획은 생각 역할(오케스트레이터)로, 코딩·가벼운 일은 코딩 역할로 보낸다.
//! 두 역할은 각각 어떤 CLI·모델이든 맡을 수 있다(예: 생각은 Gemini Neon, 코딩은 Gemini Hydrogen).
//!
//! - 사용자가 맨 앞에 `/claude`·`/think`·`/plan` 또는 `/gemini`·`/code`·`/quick`을 쓰면 그대로 따른다.
//! - 아니면 [`classify`]의 규칙(키워드·길이)으로 고른다. 규칙은 추정이라 바꾸기 쉽게 한곳에 모았다.
//! - 두 모델은 대화 기록을 따로 가진다. 한쪽이 놓친 직전 대화는 다음에 그쪽으로 갈 때 요약 대신 원문(잘라서)으로 붙인다.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use agent::{
    AttachedImage, BackendInfo, Conversation, ConversationFactory, ConversationOptions, RoleOption,
    RouterControl, RouterRoles, StateSaver, TurnContext, TurnMessage, TurnOptions,
};
use async_trait::async_trait;
use domain::{
    event::{AgentEvent, EventSink, TurnEndReason},
    usage::{AccountUsage, UsageSource},
};
use serde_json::{Value, json};

use crate::{cli::is_visible, health::Health};
use domain::sys::lock;

/// 놓친 대화를 붙일 때 최대 글자 수.
const RECAP_CHARS: usize = 3000;
/// 기록해 두는 최근 대화 수.
const KEEP_EXCHANGES: usize = 20;
/// 이보다 긴 요청은 생각할 거리가 많다고 보고 생각 역할로 보낸다.
const LONG_REQUEST_CHARS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// 생각·계획(오케스트레이터) 역할.
    Think,
    /// 코딩·가벼운 일 역할.
    Code,
}

impl Route {
    fn index(self) -> usize {
        match self {
            Self::Think => 0,
            Self::Code => 1,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Think => "think",
            Self::Code => "code",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Think => Self::Code,
            Self::Code => Self::Think,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "think" | "claude" => Some(Self::Think),
            "code" | "gemini" => Some(Self::Code),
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
const DEFAULT: &str = "기본";

/// `(경로, 앞의 명령어를 뗀 글, 이유)`.
pub fn classify(text: &str, default: Route) -> (Route, String, &'static str) {
    let trimmed = text.trim_start();
    for (prefix, route) in [
        ("/claude", Route::Think),
        ("/think", Route::Think),
        ("/plan", Route::Think),
        ("/gemini", Route::Code),
        ("/code", Route::Code),
        ("/quick", Route::Code),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return (route, rest.trim_start().to_owned(), DIRECT);
        }
    }
    let lower = text.to_lowercase();
    if HEAVY_WORDS.iter().any(|word| lower.contains(word)) {
        return (Route::Think, text.to_owned(), "생각·계획 요청");
    }
    if text.chars().count() > LONG_REQUEST_CHARS {
        return (Route::Think, text.to_owned(), "긴 요청");
    }
    (default, text.to_owned(), DEFAULT)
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

/// 라우터가 쓰는 모델 하나.
pub struct RouteSide {
    pub factory: Arc<dyn ConversationFactory>,
    pub usage: Arc<dyn UsageSource>,
    /// 한도에 걸렸는지. 걸려 있으면 다른 모델로 보낸다.
    pub health: Arc<Health>,
}

/// 역할에 고를 수 있는 모델 하나.
pub struct RouteOption {
    /// `claude:claude-opus-5-5`처럼 저장·API에서 쓰는 값.
    pub id: String,
    /// 화면에 보일 이름.
    pub label: String,
    /// 같은 계정을 쓰는 모델끼리 같은 값(`claude`, `gemini`). 사용량을 한 번만 세는 데 쓴다.
    pub kind: &'static str,
    pub side: RouteSide,
}

struct Slot {
    id: String,
    label: String,
    kind: &'static str,
    model: String,
    side: RouteSide,
}

/// 고를 수 있는 모델들과 역할별 지금 선택. 모든 대화가 함께 본다.
struct Shared {
    slots: Vec<Slot>,
    /// `Route::index` 순서(Think, Code)로 `slots`의 위치.
    selected: Mutex<[usize; 2]>,
    /// 선택을 저장하는 파일.
    persist: Option<PathBuf>,
}

impl Shared {
    fn find(&self, id: &str) -> Option<usize> {
        self.slots.iter().position(|slot| slot.id == id)
    }

    fn selected(&self) -> [usize; 2] {
        *lock(&self.selected)
    }

    fn save(&self, selected: [usize; 2]) {
        let Some(path) = &self.persist else { return };
        let body = json!({
            Route::Think.name(): self.slots[selected[0]].id,
            Route::Code.name(): self.slots[selected[1]].id,
        });
        if let Err(error) = std::fs::write(path, body.to_string()) {
            tracing::warn!(path = %path.display(), %error, "failed to save the router roles");
        }
    }

    fn load(&self) -> Option<[Option<usize>; 2]> {
        let text = std::fs::read_to_string(self.persist.as_ref()?).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        let pick = |route: Route| self.find(value[route.name()].as_str()?);
        Some([pick(Route::Think), pick(Route::Code)])
    }
}

impl RouterControl for Shared {
    fn roles(&self) -> RouterRoles {
        let selected = self.selected();
        RouterRoles {
            think: self.slots[selected[0]].id.clone(),
            code: self.slots[selected[1]].id.clone(),
            options: self
                .slots
                .iter()
                .map(|slot| RoleOption {
                    id: slot.id.clone(),
                    label: slot.label.clone(),
                })
                .collect(),
        }
    }

    fn select(&self, role: &str, id: &str) -> Result<RouterRoles, String> {
        let route = Route::parse(role).ok_or_else(|| format!("알 수 없는 역할: {role}"))?;
        let index = self
            .find(id)
            .ok_or_else(|| format!("고를 수 없는 모델: {id}"))?;
        let selected = {
            let mut selected = lock(&self.selected);
            selected[route.index()] = index;
            *selected
        };
        tracing::info!(role = route.name(), model = id, "router role changed");
        self.save(selected);
        Ok(self.roles())
    }
}

pub struct RouterBackend {
    shared: Arc<Shared>,
    default: Route,
    /// [`HEAVY_WORDS`]에 더해 생각 역할로 보낼 말(이 라우터에서만).
    heavy: &'static [&'static str],
}

impl RouterBackend {
    /// 모델이 둘뿐인 라우터(고를 수 없음).
    pub fn new(think: RouteSide, code: RouteSide, default: Route) -> Self {
        let options = vec![
            RouteOption {
                id: Route::Think.name().into(),
                label: Route::Think.name().into(),
                kind: "think",
                side: think,
            },
            RouteOption {
                id: Route::Code.name().into(),
                label: Route::Code.name().into(),
                kind: "code",
                side: code,
            },
        ];
        Self::with_options(
            options,
            Route::Think.name(),
            Route::Code.name(),
            default,
            None,
        )
        .expect("both ids are in the options")
    }

    /// 고를 수 있는 모델 `options`로 만든다. `think`·`code`는 처음 고를 모델의 `id`.
    /// `persist` 파일에 저장된 선택이 있으면 그것이 우선한다.
    pub fn with_options(
        options: Vec<RouteOption>,
        think: &str,
        code: &str,
        default: Route,
        persist: Option<PathBuf>,
    ) -> Result<Self, String> {
        let slots: Vec<Slot> = options
            .into_iter()
            .map(|option| Slot {
                model: option.side.factory.info().model,
                id: option.id,
                label: option.label,
                kind: option.kind,
                side: option.side,
            })
            .collect();
        let find = |id: &str| {
            slots
                .iter()
                .position(|slot| slot.id == id)
                .ok_or_else(|| format!("라우터에 없는 모델: {id}"))
        };
        let selected = [find(think)?, find(code)?];
        let shared = Shared {
            slots,
            selected: Mutex::new(selected),
            persist,
        };
        if let Some(saved) = shared.load() {
            let mut selected = lock(&shared.selected);
            for (target, saved) in selected.iter_mut().zip(saved) {
                if let Some(index) = saved {
                    *target = index;
                }
            }
        }
        Ok(Self {
            shared: Arc::new(shared),
            default,
            heavy: &[],
        })
    }

    /// 이 말이 들어간 요청도 생각 역할로 보낸다(예: 가계부의 상담).
    pub fn with_heavy_words(mut self, words: &'static [&'static str]) -> Self {
        self.heavy = words;
        self
    }

    /// 실행 중에 역할의 모델을 바꾸는 손잡이.
    pub fn control(&self) -> Arc<dyn RouterControl> {
        Arc::clone(&self.shared) as Arc<dyn RouterControl>
    }

    /// 모든 모델의 사용량. 같은 계정(`kind`)은 한 번만 센다.
    pub fn usage_source(&self) -> Arc<dyn UsageSource> {
        let mut kinds = Vec::new();
        let mut sources = Vec::new();
        for slot in &self.shared.slots {
            if !kinds.contains(&slot.kind) {
                kinds.push(slot.kind);
                sources.push(Arc::clone(&slot.side.usage));
            }
        }
        Arc::new(RouterUsage(sources))
    }

    fn slot(&self, route: Route) -> &Slot {
        &self.shared.slots[self.shared.selected()[route.index()]]
    }

    fn conversation(
        &self,
        options: &ConversationOptions,
        inner: [Box<dyn Conversation>; 2],
        chosen: [usize; 2],
    ) -> RoutedConversation {
        RoutedConversation {
            inner,
            models: chosen.map(|i| self.shared.slots[i].model.clone()),
            health: chosen.map(|i| Arc::clone(&self.shared.slots[i].side.health)),
            chosen,
            shared: Some(Arc::clone(&self.shared)),
            options: options.clone(),
            exchanges: Vec::new(),
            seen: [0, 0],
            default: self.default,
            heavy: self.heavy,
        }
    }
}

impl ConversationFactory for RouterBackend {
    fn unavailable_reason(&self) -> Option<String> {
        self.shared
            .selected()
            .iter()
            .all(|&i| self.shared.slots[i].side.health.is_unavailable())
            .then(|| "모델 사용량 한도·연속 실패".to_owned())
    }

    fn create(&self, options: &ConversationOptions) -> Box<dyn Conversation> {
        let chosen = self.shared.selected();
        let inner = chosen.map(|i| self.shared.slots[i].side.factory.create(options));
        Box::new(self.conversation(options, inner, chosen))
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
        let chosen = self.shared.selected();
        let mut seen = [seen(Route::Think.name()), seen(Route::Code.name())];
        let mut inner = Vec::new();
        for route in [Route::Think, Route::Code] {
            let factory = &self.shared.slots[chosen[route.index()]];
            let saved = &state[route.name()];
            // 저장될 때와 다른 모델이 이제 이 역할을 맡았으면 CLI 쪽 맥락을 이을 수 없다.
            // 새로 시작하고 놓친 대화는 원문으로 붙인다.
            let picked = state["picked"][route.name()].as_str();
            let same = picked.map_or(true, |id| id == factory.id);
            let restored = if same {
                factory.side.factory.restore(saved.clone(), options)
            } else {
                Err(String::new())
            };
            inner.push(match restored {
                Ok(conversation) => conversation,
                Err(_) => {
                    seen[route.index()] = 0;
                    factory.side.factory.create(options)
                }
            });
        }
        let [think, code]: [Box<dyn Conversation>; 2] =
            inner.try_into().map_err(|_| "two roles".to_owned())?;
        let mut conversation = self.conversation(options, [think, code], chosen);
        conversation.exchanges = exchanges;
        conversation.seen = seen;
        Ok(Box::new(conversation))
    }

    fn supports_work_dir(&self) -> bool {
        self.shared
            .slots
            .iter()
            .all(|slot| slot.side.factory.supports_work_dir())
    }

    fn info(&self) -> BackendInfo {
        BackendInfo {
            backend: "router".into(),
            model: format!(
                "{} + {}",
                self.slot(Route::Think).model,
                self.slot(Route::Code).model
            ),
        }
    }

    fn discard(&self, state: &Value) {
        for route in [Route::Think, Route::Code] {
            let slot = state["picked"][route.name()]
                .as_str()
                .and_then(|id| self.shared.find(id))
                .map_or_else(|| self.slot(route), |index| &self.shared.slots[index]);
            slot.side.factory.discard(&state[route.name()]);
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
    /// `Route::index` 순서(Think, Code).
    inner: [Box<dyn Conversation>; 2],
    /// 각 역할이 지금 쓰는 `Shared::slots`의 위치.
    chosen: [usize; 2],
    shared: Option<Arc<Shared>>,
    /// 모델을 바꿀 때 새 대화를 만드는 데 쓴다.
    options: ConversationOptions,
    models: [String; 2],
    exchanges: Vec<Exchange>,
    /// 각 모델이 이미 아는 대화 수(`exchanges` 기준).
    seen: [usize; 2],
    default: Route,
    heavy: &'static [&'static str],
    health: [Arc<Health>; 2],
}

/// 안쪽 대화가 알려 주는 상태를 라우터의 상태에 끼워 넣어 저장한다.
struct NestedSaver<'a> {
    outer: &'a dyn StateSaver,
    /// 턴을 시작할 때의 라우터 상태.
    base: Value,
    key: &'static str,
}

impl StateSaver for NestedSaver<'_> {
    fn save(&self, state: &Value) {
        let mut whole = self.base.clone();
        whole[self.key] = state.clone();
        self.outer.save(&whole);
    }
}

impl RoutedConversation {
    fn saver<'a>(&self, route: Route, outer: &'a dyn StateSaver) -> NestedSaver<'a> {
        NestedSaver {
            outer,
            base: self.state(),
            key: route.name(),
        }
    }

    /// 설정에서 역할의 모델을 바꿨으면 그 역할의 대화를 새 모델로 다시 만든다.
    /// 새 모델은 CLI 쪽 기록이 없으므로 지금까지의 대화를 원문으로 붙여 준다.
    fn sync_roles(&mut self) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let selected = shared.selected();
        for route in [Route::Think, Route::Code] {
            let i = route.index();
            if self.chosen[i] == selected[i] {
                continue;
            }
            let slot = &shared.slots[selected[i]];
            tracing::info!(role = route.name(), model = %slot.id, "router role switched");
            self.inner[i] = slot.side.factory.create(&self.options);
            self.models[i] = slot.model.clone();
            self.health[i] = Arc::clone(&slot.side.health);
            self.chosen[i] = selected[i];
            self.seen[i] = 0;
        }
    }

    /// 이 모델이 놓친 대화를 붙인 입력. 이어 하던 CLI에는 마지막 한 번만, 새 CLI에는 글자 한도까지 붙인다.
    fn with_recap(&self, route: Route, text: String) -> String {
        let seen = self.seen[route.index()];
        let mut missed = &self.exchanges[seen..];
        if missed.is_empty() {
            return text;
        }
        if seen > 0 {
            missed = &missed[missed.len() - 1..];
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
    async fn run_turn(
        &mut self,
        messages: Vec<TurnMessage>,
        context: TurnContext<'_>,
    ) -> TurnEndReason {
        self.sync_roles();
        let texts: Vec<String> = messages
            .iter()
            .map(|m| m.text.clone())
            .filter(|t| !t.is_empty())
            .collect();
        let options = TurnOptions::merged(&messages);
        let images: Vec<AttachedImage> = messages.into_iter().flat_map(|m| m.images).collect();
        let (mut route, text, mut reason) = classify_texts(&texts, self.default);
        if reason == DEFAULT && self.heavy.iter().any(|word| text.contains(word)) {
            (route, reason) = (Route::Think, "생각·계획 요청");
        }
        // 고른 모델이 한도에 걸려 있으면 처음부터 다른 모델로 보낸다.
        if self.health[route.index()].is_unavailable()
            && !self.health[route.other().index()].is_unavailable()
        {
            route = route.other();
            reason = "다른 모델 한도 초과";
        }
        let model = &self.models[route.index()];
        tracing::info!(route = route.name(), %model, reason, images = images.len(), "routed turn");
        let mut options = options;
        options.trace.route = Some(route.name().to_owned());
        if reason == "다른 모델 한도 초과" {
            options.trace.failover = Some("quota".to_owned());
        }
        let collect = Collect::new(context.sink, true);
        let saver = self.saver(route, context.state);
        let mut end = self.inner[route.index()]
            .run_turn(
                vec![TurnMessage {
                    text: self.with_recap(route, text.clone()),
                    images: images.clone(),
                    options: options.clone(),
                }],
                TurnContext {
                    inbox: &mut *context.inbox,
                    sink: &collect,
                    cancel: context.cancel,
                    session_id: context.session_id,
                    state: &saver,
                },
            )
            .await;
        let held = collect.take_held();
        let fallback = end == TurnEndReason::Error
            && !collect.visible.load(Ordering::Relaxed)
            && !context.cancel.is_cancelled()
            // 두 역할이 같은 모델이면 넘길 곳이 없다.
            && self.chosen[0] != self.chosen[1]
            && !self.health[route.other().index()].is_unavailable();
        let mut assistant = std::mem::take(&mut *lock(&collect.text));
        if fallback {
            // 보인 출력 없이 실패했다(재시도까지 끝남). 같은 요청을 다른 모델로 넘긴다.
            let failed = route;
            route = route.other();
            let why = held
                .iter()
                .find_map(|event| match event {
                    AgentEvent::Error { message } => Some(message.lines().next().unwrap_or("")),
                    _ => None,
                })
                .unwrap_or("오류");
            tracing::warn!(
                from = failed.name(),
                to = route.name(),
                why,
                "router fallback"
            );
            let collect = Collect::new(context.sink, false);
            // 턴 시작은 이미 알렸다.
            collect.started();
            let saver = self.saver(route, context.state);
            end = self.inner[route.index()]
                .run_turn(
                    vec![TurnMessage {
                        text: self.with_recap(route, text.clone()),
                        images: images.clone(),
                        // 이미 한 번 실패한 요청이라 넘겨받은 모델은 다시 시도하지 않는다.
                        options: {
                            let mut handed = TurnOptions {
                                no_retry: true,
                                ..options.clone()
                            };
                            handed.trace.route = Some(route.name().to_owned());
                            handed.trace.failover = Some("error".to_owned());
                            handed
                        },
                    }],
                    TurnContext {
                        inbox: context.inbox,
                        sink: &collect,
                        cancel: context.cancel,
                        session_id: context.session_id,
                        state: &saver,
                    },
                )
                .await;
            assistant = std::mem::take(&mut *lock(&collect.text));
        } else {
            for event in held {
                context.sink.emit(event);
            }
        }
        let remembered = if images.is_empty() {
            text
        } else if text.trim().is_empty() {
            format!("[이미지 {}장 첨부]", images.len())
        } else {
            format!("{text}\n[이미지 {}장 첨부]", images.len())
        };
        self.remember(route, remembered, assistant);
        end
    }

    fn state(&self) -> Value {
        let picked = self.shared.as_ref().map_or(Value::Null, |shared| {
            json!({
                Route::Think.name(): shared.slots[self.chosen[0]].id,
                Route::Code.name(): shared.slots[self.chosen[1]].id,
            })
        });
        json!({
            "router": 1,
            "picked": picked,
            Route::Think.name(): self.inner[0].state(),
            Route::Code.name(): self.inner[1].state(),
            "exchanges": self.exchanges.iter().map(Exchange::to_json).collect::<Vec<_>>(),
            "seen": { Route::Think.name(): self.seen[0], Route::Code.name(): self.seen[1] },
        })
    }
}

/// 이벤트를 그대로 넘기면서 답 글만 모아 둔다.
/// `hold`면 오류와 턴 끝 이벤트를 붙잡아 둔다(다른 모델로 넘길지 정한 뒤 내보내거나 버린다).
/// 넘겨받은 쪽은 턴 시작 이벤트를 다시 내지 않는다.
struct Collect<'a> {
    inner: &'a dyn EventSink,
    text: Mutex<String>,
    visible: AtomicBool,
    hold: bool,
    held: Mutex<Vec<AgentEvent>>,
    /// 턴 시작을 이미 알렸으면 참. 그 뒤의 턴 시작 이벤트는 넘기지 않는다.
    started: AtomicBool,
}

impl<'a> Collect<'a> {
    fn new(inner: &'a dyn EventSink, hold: bool) -> Self {
        Self {
            inner,
            text: Mutex::default(),
            visible: AtomicBool::new(false),
            hold,
            held: Mutex::default(),
            started: AtomicBool::new(false),
        }
    }

    /// 턴 시작을 이미 알린 것으로 친다.
    fn started(&self) {
        self.started.store(true, Ordering::Relaxed);
    }

    fn take_held(&self) -> Vec<AgentEvent> {
        std::mem::take(&mut *lock(&self.held))
    }
}

impl EventSink for Collect<'_> {
    fn emit(&self, event: AgentEvent) {
        if let AgentEvent::TextDelta { text } = &event {
            lock(&self.text).push_str(text);
        }
        if is_visible(&event) {
            self.visible.store(true, Ordering::Relaxed);
        }
        if self.hold
            && matches!(
                event,
                AgentEvent::Error { .. } | AgentEvent::TurnFinished { .. }
            )
        {
            lock(&self.held).push(event);
            return;
        }
        if matches!(event, AgentEvent::TurnStarted) {
            if self.started.swap(true, Ordering::Relaxed) {
                return;
            }
            self.inner.emit(event);
            return;
        }
        self.inner.emit(event);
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

    async fn status(&self) -> Vec<domain::status::ProviderStatus> {
        let mut status = Vec::new();
        for source in &self.0 {
            status.extend(source.status().await);
        }
        status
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
        let (route, text, _) = classify_texts(&texts, Route::Code);
        assert_eq!(route, Route::Think);
        assert_eq!(text, "[현재 시각: 2026-12-07 04:00]\n\n이 코드 고쳐 줘");
    }

    #[test]
    fn explicit_prefix_wins() {
        let (route, text, _) = classify("/think 이 코드 고쳐 줘", Route::Code);
        assert_eq!(route, Route::Think);
        assert_eq!(text, "이 코드 고쳐 줘");
        let (route, text, _) = classify("/code 다음 분기 계획 세워 줘", Route::Think);
        assert_eq!(route, Route::Code);
        assert_eq!(text, "다음 분기 계획 세워 줘");
        // 접두어 뒤에 글자가 붙으면 명령어가 아니다.
        let (route, _, _) = classify("/coder 이름", Route::Think);
        assert_eq!(route, Route::Think);
    }

    #[test]
    fn heavy_and_long_requests_go_to_claude() {
        assert_eq!(classify("이사 계획을 세워 줘", Route::Code).0, Route::Think);
        assert_eq!(
            classify("Compare these two designs", Route::Code).0,
            Route::Think
        );
        assert_eq!(classify(&"가".repeat(700), Route::Code).0, Route::Think);
        assert_eq!(classify("카톡 열어 줘", Route::Code).0, Route::Code);
    }

    struct Stub;

    #[async_trait]
    impl Conversation for Stub {
        async fn run_turn(&mut self, _: Vec<TurnMessage>, _: TurnContext<'_>) -> TurnEndReason {
            TurnEndReason::Completed
        }
        fn state(&self) -> Value {
            Value::Null
        }
    }

    fn routed() -> RoutedConversation {
        RoutedConversation {
            inner: [Box::new(Stub), Box::new(Stub)],
            chosen: [0, 1],
            shared: None,
            options: ConversationOptions::default(),
            models: ["c".into(), "g".into()],
            exchanges: Vec::new(),
            seen: [0, 0],
            default: Route::Code,
            heavy: &[],
            health: [Arc::default(), Arc::default()],
        }
    }

    #[test]
    fn recaps_only_missed_turns() {
        let mut conversation = routed();
        conversation.remember(Route::Code, "q1".into(), "a1".into());
        assert_eq!(conversation.with_recap(Route::Code, "next".into()), "next");
        let recap = conversation.with_recap(Route::Think, "next".into());
        assert!(recap.contains("User: q1\nAssistant: a1"));
        assert!(recap.ends_with("next"));
        conversation.remember(Route::Think, "q2".into(), "a2".into());
        assert_eq!(conversation.seen, [2, 1]);
        let recap = conversation.with_recap(Route::Code, "x".into());
        assert!(recap.contains("q2") && !recap.contains("q1"));
    }

    /// 정해 둔 결과를 내는 대화. `say`가 있으면 글을 낸 뒤 끝낸다.
    struct Scripted {
        end: TurnEndReason,
        say: Option<&'static str>,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl Conversation for Scripted {
        async fn run_turn(
            &mut self,
            _: Vec<TurnMessage>,
            context: TurnContext<'_>,
        ) -> TurnEndReason {
            self.calls.fetch_add(1, Ordering::Relaxed);
            context.sink.emit(AgentEvent::TurnStarted);
            if let Some(text) = self.say {
                context
                    .sink
                    .emit(AgentEvent::TextDelta { text: text.into() });
            }
            if self.end == TurnEndReason::Error {
                context.sink.emit(AgentEvent::Error {
                    message: "boom".into(),
                });
            }
            context.sink.emit(AgentEvent::TurnFinished {
                reason: self.end.clone(),
            });
            self.end.clone()
        }
        fn state(&self) -> Value {
            Value::Null
        }
    }

    #[derive(Default)]
    struct Events(Mutex<Vec<AgentEvent>>);

    impl EventSink for Events {
        fn emit(&self, event: AgentEvent) {
            lock(&self.0).push(event);
        }
    }

    struct NoInbox;

    impl agent::Inbox for NoInbox {
        fn drain(&mut self) -> Vec<TurnMessage> {
            Vec::new()
        }
    }

    type Calls = [Arc<std::sync::atomic::AtomicUsize>; 2];

    fn scripted(
        claude: (TurnEndReason, Option<&'static str>),
        gemini: (TurnEndReason, Option<&'static str>),
    ) -> (RoutedConversation, Calls) {
        let calls: Calls = [Arc::default(), Arc::default()];
        let mut conversation = routed();
        conversation.inner = [
            Box::new(Scripted {
                end: claude.0,
                say: claude.1,
                calls: Arc::clone(&calls[0]),
            }),
            Box::new(Scripted {
                end: gemini.0,
                say: gemini.1,
                calls: Arc::clone(&calls[1]),
            }),
        ];
        (conversation, calls)
    }

    async fn turn(
        conversation: &mut RoutedConversation,
        text: &str,
    ) -> (TurnEndReason, Vec<AgentEvent>) {
        let events = Events::default();
        let cancel = tokio_util::sync::CancellationToken::new();
        let session = domain::ids::SessionId::new("s");
        let end = conversation
            .run_turn(
                vec![TurnMessage::text(text)],
                TurnContext {
                    inbox: &mut NoInbox,
                    sink: &events,
                    cancel: &cancel,
                    session_id: &session,
                    state: &agent::testing::DiscardState,
                },
            )
            .await;
        (end, events.0.into_inner().unwrap_or_default())
    }

    fn count(calls: &Calls) -> [usize; 2] {
        [
            calls[0].load(Ordering::Relaxed),
            calls[1].load(Ordering::Relaxed),
        ]
    }

    #[tokio::test]
    async fn a_silent_failure_falls_back_to_the_other_model() {
        let (mut conversation, calls) = scripted(
            (TurnEndReason::Error, None),
            (TurnEndReason::Completed, Some("ok")),
        );
        let (end, events) = turn(&mut conversation, "/think 계획").await;
        assert_eq!(end, TurnEndReason::Completed);
        assert_eq!(count(&calls), [1, 1]);
        // 턴 시작·끝은 한 번씩, 첫 모델의 오류는 내보내지 않는다.
        let starts = events
            .iter()
            .filter(|e| matches!(e, AgentEvent::TurnStarted))
            .count();
        let ends: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, AgentEvent::TurnFinished { .. }))
            .collect();
        assert_eq!(starts, 1);
        assert_eq!(
            ends,
            vec![&AgentEvent::TurnFinished {
                reason: TurnEndReason::Completed
            }]
        );
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
        assert_eq!(
            conversation.exchanges.last().map(|e| e.route),
            Some(Route::Code)
        );
    }

    #[tokio::test]
    async fn a_failure_after_visible_output_is_reported_as_is() {
        let (mut conversation, calls) = scripted(
            (TurnEndReason::Error, Some("half")),
            (TurnEndReason::Completed, Some("ok")),
        );
        let (end, events) = turn(&mut conversation, "/think 계획").await;
        assert_eq!(end, TurnEndReason::Error);
        assert_eq!(count(&calls), [1, 0]);
        assert!(events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
        assert!(matches!(
            events.last(),
            Some(AgentEvent::TurnFinished { .. })
        ));
    }

    #[tokio::test]
    async fn a_limited_model_is_skipped() {
        let (mut conversation, calls) = scripted(
            (TurnEndReason::Completed, Some("c")),
            (TurnEndReason::Completed, Some("g")),
        );
        conversation.health[0].record_failure(&crate::health::Failure::Limit {
            message: "limit".into(),
            resets_at: None,
        });
        let (end, _) = turn(&mut conversation, "/think 계획").await;
        assert_eq!(end, TurnEndReason::Completed);
        assert_eq!(count(&calls), [0, 1]);
    }

    #[tokio::test]
    async fn a_model_with_an_auth_error_is_skipped_until_it_works_again() {
        let (mut conversation, calls) = scripted(
            (TurnEndReason::Completed, Some("c")),
            (TurnEndReason::Completed, Some("g")),
        );
        conversation.health[0].record_failure(&crate::health::Failure::Fatal(
            "Not logged in · Please run /login".into(),
        ));
        let (end, _) = turn(&mut conversation, "/think 계획").await;
        assert_eq!(end, TurnEndReason::Completed);
        assert_eq!(count(&calls), [0, 1]);
        conversation.health[0].record_success();
        turn(&mut conversation, "/think 계획").await;
        assert_eq!(count(&calls), [1, 1]);
    }

    /// 만들 때마다 호출 수를 세는 공장.
    struct Counting {
        model: &'static str,
        created: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl ConversationFactory for Counting {
        fn create(&self, _: &ConversationOptions) -> Box<dyn Conversation> {
            self.created.fetch_add(1, Ordering::Relaxed);
            Box::new(Stub)
        }
        fn restore(
            &self,
            _: Value,
            o: &ConversationOptions,
        ) -> Result<Box<dyn Conversation>, String> {
            Ok(self.create(o))
        }
        fn info(&self) -> BackendInfo {
            BackendInfo {
                backend: "fake".into(),
                model: self.model.into(),
            }
        }
    }

    struct NoUsage;

    #[async_trait]
    impl UsageSource for NoUsage {
        async fn usage(&self) -> Option<AccountUsage> {
            None
        }
    }

    fn option(id: &str, model: &'static str) -> (RouteOption, Arc<std::sync::atomic::AtomicUsize>) {
        let created = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let option = RouteOption {
            id: id.into(),
            label: model.into(),
            kind: "fake",
            side: RouteSide {
                factory: Arc::new(Counting {
                    model,
                    created: Arc::clone(&created),
                }),
                usage: Arc::new(NoUsage),
                health: Arc::default(),
            },
        };
        (option, created)
    }

    #[tokio::test]
    async fn switching_a_role_rebuilds_that_conversation_and_persists() {
        let dir = std::env::temp_dir().join(format!("peter-router-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("roles.json");
        let _ = std::fs::remove_file(&file);
        let (opus, opus_made) = option("claude:opus", "opus");
        let (neon, neon_made) = option("gemini:neon", "neon");
        let (hydrogen, _) = option("gemini:hydrogen", "hydrogen");
        let router = RouterBackend::with_options(
            vec![opus, neon, hydrogen],
            "claude:opus",
            "gemini:hydrogen",
            Route::Code,
            Some(file.clone()),
        )
        .unwrap();
        let control = router.control();
        assert_eq!(control.roles().think, "claude:opus");
        assert_eq!(router.info().model, "opus + hydrogen");

        let mut conversation = router.create(&ConversationOptions::default());
        let state = conversation.state();
        assert_eq!(state["picked"]["think"], "claude:opus");
        let roles = control.select("think", "gemini:neon").unwrap();
        assert_eq!(roles.think, "gemini:neon");
        assert!(control.select("think", "nope").is_err());
        assert!(control.select("plan", "gemini:neon").is_err());
        assert_eq!(opus_made.load(Ordering::Relaxed), 1);

        // 다음 턴에 생각 역할만 Neon으로 다시 만든다.
        turn_on(&mut *conversation, "/think 계획").await;
        assert_eq!(neon_made.load(Ordering::Relaxed), 1);
        assert_eq!(conversation.state()["picked"]["think"], "gemini:neon");
        assert_eq!(router.info().model, "neon + hydrogen");

        // 다시 만들면 저장된 선택이 이어진다. 저장 당시 모델과 다르면 새로 시작한다.
        let again = RouterBackend::with_options(
            vec![
                option("claude:opus", "opus").0,
                option("gemini:neon", "neon").0,
                option("gemini:hydrogen", "hydrogen").0,
            ],
            "claude:opus",
            "gemini:hydrogen",
            Route::Code,
            Some(file),
        )
        .unwrap();
        assert_eq!(again.control().roles().think, "gemini:neon");
        let _ = std::fs::remove_dir_all(dir);
    }

    async fn turn_on(
        conversation: &mut dyn Conversation,
        text: &str,
    ) -> (TurnEndReason, Vec<AgentEvent>) {
        let events = Events::default();
        let cancel = tokio_util::sync::CancellationToken::new();
        let session = domain::ids::SessionId::new("s");
        let end = conversation
            .run_turn(
                vec![TurnMessage::text(text)],
                TurnContext {
                    inbox: &mut NoInbox,
                    sink: &events,
                    cancel: &cancel,
                    session_id: &session,
                    state: &agent::testing::DiscardState,
                },
            )
            .await;
        (end, events.0.into_inner().unwrap_or_default())
    }

    #[test]
    fn keeps_a_bounded_history() {
        let mut conversation = routed();
        for n in 0..30 {
            conversation.remember(Route::Code, format!("q{n}"), String::new());
        }
        assert_eq!(conversation.exchanges.len(), KEEP_EXCHANGES);
        assert_eq!(conversation.seen, [0, KEEP_EXCHANGES]);
    }
}
