//! CLI 에이전트 공통부: 대화 팩토리와 턴 실행. CLI마다 다른 것(실행 인자, 출력 해석)은 `Cli`가 맡는다.

use domain::sys::now_millis;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use agent::{
    AttachedImage, BackendInfo, Conversation, ConversationFactory, ConversationOptions, Refresh,
    StateSaver, ToolRegistry, TraceTags, TurnContext, TurnMessage, TurnOptions, estimate_tokens,
    trace::{Tracing, TurnTrace, new_span_id},
};
use async_trait::async_trait;
use domain::{
    event::{AgentEvent, EventSink, TurnEndReason},
    provider::{StopReason, Usage},
    status::{CliCall, ProviderStatus},
    trace::{Span, SpanKind, SpanUsage},
    usage::{AccountUsage, UsageSource},
};
use serde_json::{Value, json};

use crate::{
    bridge::ToolBridge,
    check::{CheckSpec, check},
    health::{Failure, Health, RetryPolicy},
    meter::{Meter, Quota, TurnUsage},
    observe::{CallAttrs, Observe, prompt_sections},
    run::{self, Launch, RunEnd, StreamParser},
};

/// 한 번의 CLI 실행에 필요한 값.
pub struct LaunchInput<'a> {
    /// 대화 키. 도구 다리 주소와 대화별 폴더 이름에 쓴다.
    pub key: &'a str,
    /// 도구 다리 MCP 주소.
    pub url: &'a str,
    /// 이어 갈 CLI 세션(대화) id.
    pub session: Option<&'a str>,
    /// 세션에 정한 작업 폴더. 있으면 CLI가 그 폴더에서 내장 도구(파일 편집, 명령 실행)로 일한다.
    /// 없으면 Peter 전용 폴더에서 우리 도구만 쓴다.
    pub work_dir: Option<&'a Path>,
    pub prompt: String,
    /// 사용자가 첨부한 로컬 이미지 파일 목록.
    pub images: &'a [AttachedImage],
    /// 이번 실행의 추론 강도. 없으면 CLI 설정값.
    pub effort: Option<&'a str>,
}

/// CLI 실행 한 번의 결과.
#[derive(Debug, Default)]
pub struct TurnResult {
    pub session_id: Option<String>,
    pub usage: TurnUsage,
    /// 실패했으면 그 이유. 결과 줄을 못 받았으면 `None`이고 `completed`도 거짓이다.
    pub error: Option<String>,
    /// 결과 줄을 받았고 성공했는지.
    pub completed: bool,
    /// 이번 실행에서 알게 된 계정 한도.
    pub quota: Option<Quota>,
    /// 승인이 없어 거부되는 바람에 CLI가 일을 마치지 못하고 끝낸 내장 기능 이름.
    pub denied: Option<String>,
}

pub trait CliParser: StreamParser {
    fn finish(&mut self) -> TurnResult;
    /// 지금까지 본 CLI 세션 id.
    fn session_id(&self) -> Option<&str>;
}

#[async_trait]
pub trait Cli: Send + Sync + 'static {
    fn provider(&self) -> &'static str;
    fn model(&self) -> &str;
    fn launch(&self, input: LaunchInput<'_>) -> Result<Launch, String>;
    /// 이 대화(`key`)의 한 번의 실행 출력을 읽는 파서.
    fn parser(&self, key: &str) -> Box<dyn CliParser>;
    /// 계정 한도를 직접 물어본다(가능할 때). 기본은 모름.
    async fn read_quota(&self) -> Option<Quota> {
        None
    }
    /// 대화를 지울 때 CLI 쪽 자원을 정리한다.
    fn discard(&self, _key: &str, _session: Option<&str>) {}
    /// 시작할 때 점검할 기준(실행 파일, 쓰는 옵션, 확인한 버전).
    fn check_spec(&self) -> CheckSpec<'_>;
}

/// 저장할 대화 상태. `CliBackend::restore`가 읽는다.
fn cli_state(key: &str, session: Option<&str>) -> Value {
    json!({ "key": key, "session": session })
}

pub(crate) struct Shared<C> {
    pub cli: C,
    pub bridge: Arc<ToolBridge>,
    pub meter: Arc<Meter>,
    pub health: Arc<Health>,
    pub policy: RetryPolicy,
    pub tracing: Arc<Tracing>,
}

/// CLI 하나를 백엔드로 쓰는 대화 팩토리.
pub struct CliBackend<C: Cli> {
    shared: Arc<Shared<C>>,
}

impl<C: Cli> CliBackend<C> {
    pub fn new(cli: C, bridge: Arc<ToolBridge>) -> Self {
        Self::with_policy(cli, bridge, RetryPolicy::from_env())
    }

    pub fn with_policy(cli: C, bridge: Arc<ToolBridge>, policy: RetryPolicy) -> Self {
        let meter = Arc::new(Meter::new(cli.provider(), cli.model().to_owned()));
        Self {
            shared: Arc::new(Shared {
                cli,
                bridge,
                meter,
                health: Arc::default(),
                policy,
                tracing: Arc::default(),
            }),
        }
    }

    /// 이 CLI의 모든 실행을 추적에 남긴다. 대화를 만들기 전에 부른다.
    pub fn with_tracing(mut self, tracing: Arc<Tracing>) -> Self {
        if let Some(shared) = Arc::get_mut(&mut self.shared) {
            shared.tracing = tracing;
        }
        self
    }

    /// CLI 버전과 옵션을 뒤에서 점검해 상태에 남긴다. 문제가 있으면 경고 로그도 남긴다.
    pub fn spawn_check(&self) {
        let shared = Arc::clone(&self.shared);
        tokio::spawn(async move {
            let result = check(&shared.cli.check_spec()).await;
            match &result.warning {
                Some(warning) => tracing::warn!(version = ?result.version, "{warning}"),
                None => tracing::info!(
                    provider = shared.cli.provider(),
                    version = ?result.version,
                    "cli check passed"
                ),
            }
            shared.health.set_check(result.version, result.warning);
        });
    }

    /// 이 CLI의 최근 상태(한도에 걸렸는지). 라우터가 모델을 고를 때 본다.
    pub fn health(&self) -> Arc<Health> {
        Arc::clone(&self.shared.health)
    }

    pub fn usage_source(&self) -> Arc<dyn UsageSource> {
        Arc::new(CliUsage(Arc::clone(&self.shared)))
    }

    pub(crate) fn conversation(
        &self,
        key: String,
        session: Option<String>,
        options: &ConversationOptions,
    ) -> CliConversation<C> {
        CliConversation {
            shared: Arc::clone(&self.shared),
            key,
            session,
            work_dir: options.work_dir.clone(),
            last_usage: TurnUsage::default(),
            denied: None,
            last_run_ms: None,
            context_tokens: 0,
            base_tokens: 0,
            turns: 0,
        }
    }
}

impl<C: Cli> ConversationFactory for CliBackend<C> {
    fn create(&self, options: &ConversationOptions) -> Box<dyn Conversation> {
        Box::new(self.conversation(new_key(), None, options))
    }

    fn restore(
        &self,
        state: Value,
        options: &ConversationOptions,
    ) -> Result<Box<dyn Conversation>, String> {
        let key = state["key"].as_str().map_or_else(new_key, str::to_owned);
        let session = state["session"].as_str().map(str::to_owned);
        let mut conversation = self.conversation(key, session, options);
        conversation.last_run_ms = state["last_run_ms"].as_u64();
        conversation.context_tokens = state["context_tokens"].as_u64().unwrap_or(0);
        conversation.base_tokens = state["base_tokens"].as_u64().unwrap_or(0);
        conversation.turns = state["turns"].as_u64().unwrap_or(0);
        Ok(Box::new(conversation))
    }

    fn supports_work_dir(&self) -> bool {
        true
    }

    fn unavailable_reason(&self) -> Option<String> {
        self.shared
            .health
            .is_unavailable()
            .then(|| "모델 사용량 한도·연속 실패".to_owned())
    }

    fn info(&self) -> BackendInfo {
        BackendInfo {
            backend: self.shared.cli.provider().into(),
            model: self.shared.cli.model().into(),
        }
    }

    fn discard(&self, state: &Value) {
        if let Some(key) = state["key"].as_str() {
            self.shared.cli.discard(key, state["session"].as_str());
        }
    }
}

pub(crate) fn new_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

struct CliUsage<C>(Arc<Shared<C>>);

#[async_trait]
impl<C: Cli> UsageSource for CliUsage<C> {
    async fn usage(&self) -> Option<AccountUsage> {
        if let Some(quota) = self.0.cli.read_quota().await {
            self.0.meter.set_quota(quota);
        }
        Some(self.0.meter.snapshot())
    }

    async fn status(&self) -> Vec<ProviderStatus> {
        vec![
            self.0
                .health
                .status(self.0.cli.provider(), self.0.cli.model()),
        ]
    }
}

pub struct CliConversation<C> {
    shared: Arc<Shared<C>>,
    key: String,
    session: Option<String>,
    work_dir: Option<PathBuf>,
    /// 마지막 실행이 쓴 양. 상태 기록에 쓴다.
    last_usage: TurnUsage,
    /// 마지막 실행에서 거부된 내장 기능.
    denied: Option<String>,
    /// 마지막 실행이 끝난 시각(Unix 밀리초). 오래 쉬었는지 볼 때 쓴다.
    last_run_ms: Option<u64>,
    /// 마지막 모델 호출이 읽은 맥락 크기(토큰).
    context_tokens: u64,
    /// 지금 CLI 세션의 첫 호출이 읽은 맥락 크기. CLI 기본·머리말 몫을 대화와 나눠 볼 때 쓴다.
    base_tokens: u64,
    /// 지금 CLI 세션에서 끝낸 실행 수. 새 세션을 시작하면 0부터 다시 센다.
    turns: u64,
}

/// 한 번의 `attempts`에 넘기는 추적 속성.
struct Tagged<'a> {
    tags: &'a TraceTags,
    /// 새 CLI 세션으로 시작한 이유. 이어 하는 중이면 `None`.
    fresh_reason: Option<&'static str>,
}

/// 이어 하던 세션을 버린 이유를 추적에 쓰는 짧은 말로.
fn fresh_code(why: &str) -> &'static str {
    if why.contains("맥락") {
        "context"
    } else {
        "idle"
    }
}

/// 턴 하나(모델 호출 여러 번)가 쓴 양. 추적의 뿌리 구간에 요약으로 남긴다.
#[derive(Default)]
struct TurnStats {
    calls: u32,
    retry: bool,
    resumed: Option<bool>,
    fresh_reason: Option<String>,
    usage: SpanUsage,
    cost: Option<f64>,
    sections: Vec<(String, u64)>,
}

impl TurnStats {
    fn add(
        &mut self,
        attrs: &CallAttrs<'_>,
        usage: SpanUsage,
        cost: Option<f64>,
        sections: &[(String, u64)],
    ) {
        self.calls += 1;
        self.retry |= attrs.retry;
        if self.resumed.is_none() {
            self.resumed = Some(attrs.resumed);
            self.fresh_reason = attrs.fresh_reason.map(str::to_owned);
            self.sections = sections.to_vec();
        }
        self.usage.input_tokens += usage.input_tokens;
        self.usage.output_tokens += usage.output_tokens;
        self.usage.cache_read_tokens += usage.cache_read_tokens;
        self.usage.cache_write_tokens += usage.cache_write_tokens;
        if let Some(cost) = cost {
            *self.cost.get_or_insert(0.0) += cost;
        }
    }

    /// 뿌리 구간(본문·시각은 부르는 쪽이 채운다).
    fn root(&self, provider: &str, model: &str, tags: &TraceTags) -> Span {
        let resumed = self.resumed.unwrap_or(false);
        let attrs = CallAttrs {
            provider,
            tags,
            attempt: self.calls.max(1),
            resumed,
            fresh_reason: self.fresh_reason.as_deref(),
            retry: self.retry,
            sections: &self.sections,
        };
        let mut metadata = attrs.metadata();
        metadata.push(("model".into(), model.to_owned()));
        metadata.push(("model_calls".into(), self.calls.to_string()));
        metadata.push((
            "prompt_tokens".into(),
            self.usage.prompt_tokens().to_string(),
        ));
        metadata.push(("input_tokens".into(), self.usage.input_tokens.to_string()));
        metadata.push(("output_tokens".into(), self.usage.output_tokens.to_string()));
        metadata.push((
            "cache_read_tokens".into(),
            self.usage.cache_read_tokens.to_string(),
        ));
        metadata.push((
            "cache_write_tokens".into(),
            self.usage.cache_write_tokens.to_string(),
        ));
        if let Some(cost) = self.cost {
            metadata.push(("cost_usd".into(), format!("{cost:.6}")));
        }
        Span {
            name: format!("turn/{}", attrs.role()),
            kind: SpanKind::Turn,
            metadata,
            tags: attrs.trace_tags(model),
            ..Span::default()
        }
    }
}

/// 거부로 끊긴 턴을 한 요청 안에서 이어 주는 최대 횟수.
const DENIED_FOLLOW_UPS: u32 = 2;

/// 거부된 뒤 CLI에 이어 보내는 말. 거부를 허락 없이 돌아가지 않도록 폴더 조건을 함께 준다.
fn denied_follow_up(names: &str) -> String {
    format!(
        "[Peter 자동 안내] 내장 기능({names})은 승인할 수 없어 거부됐다. 같은 내장 기능을 다시 부르지 말고 하던 일을 이어서 한다. \
         명령 실행과 파일 작업은 `shell` 도구를 쓴다. 단, 프로젝트 폴더나 사용자가 허락한 작업 폴더 밖을 다루거나 되돌리기 어려운 작업이면 \
         실행하지 말고 사용자에게 먼저 허락을 구한다."
    )
}

impl<C: Cli> CliConversation<C> {
    async fn drive(
        &mut self,
        messages: Vec<TurnMessage>,
        context: &mut TurnContext<'_>,
    ) -> TurnEndReason {
        let mut input = messages;
        let mut follow_ups = 0;
        let mut options = TurnOptions::merged(&input);
        // 추적 속성의 정체(역할·프로젝트·라우터 경로)는 처음 입력의 것을 이어 쓴다.
        let mut identity = options.trace.clone();
        identity.sections.clear();
        loop {
            let mut tags = identity.clone();
            tags.merge(&TurnOptions::merged(&input).trace);
            let mut fresh_reason = self.session.is_none().then_some("new");
            let mut prompt = input
                .iter()
                .map(|m| m.text.as_str())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            if let Some(refresh) = options.refresh.take()
                && let Some(why) = self.stale(&refresh)
            {
                tracing::info!(key = %self.key, why, "starting a fresh cli session with a recap");
                fresh_reason = Some(fresh_code(why));
                self.session = None;
                context.state.save(&self.state());
                context.sink.emit(AgentEvent::ThinkingDelta {
                    text: format!("{why} 요약을 붙여 새 세션으로 시작합니다.\n"),
                });
                let preface = refresh.preface;
                let (preface, parts) = tokio::task::spawn_blocking(move || preface.build_sized())
                    .await
                    .unwrap_or_default();
                for (name, tokens) in parts {
                    tags.add_section(&name, tokens);
                }
                prompt = format!("{preface}\n\n{prompt}");
            }
            let images: Vec<AttachedImage> = input.into_iter().flat_map(|m| m.images).collect();
            let turn = self.shared.tracing.begin(context.session_id);
            let start_ms = now_millis();
            let mut reply = String::new();
            let mut error = None;
            let mut stats = TurnStats::default();
            let reason = match self
                .attempts(
                    &prompt,
                    &images,
                    &options,
                    context,
                    &turn,
                    &mut reply,
                    &Tagged {
                        tags: &tags,
                        fresh_reason,
                    },
                    &mut stats,
                )
                .await
            {
                Ok(reason) => reason,
                Err(failure) => {
                    error = Some(first_line(failure.message()));
                    context.sink.emit(AgentEvent::Error {
                        message: failure.message().to_owned(),
                    });
                    TurnEndReason::Error
                }
            };
            let mut root = stats.root(self.shared.cli.provider(), self.shared.cli.model(), &tags);
            root.trace_id = turn.trace_id;
            root.id = turn.root_id;
            root.start_ms = start_ms;
            root.end_ms = now_millis();
            root.session = Some(context.session_id.to_string());
            root.input = Some(prompt);
            root.output = Some(reply);
            root.error = error;
            self.shared.tracing.record(root);
            if reason != TurnEndReason::Completed {
                return reason;
            }
            // CLI 한 번이 도는 동안 도착한 메시지는 이어서 보낸다.
            input = context.inbox.drain();
            let more = TurnOptions::merged(&input);
            if more.effort.is_some() {
                options.effort = more.effort;
            }
            if more.tools.is_some() {
                options.tools = more.tools;
            }
            if !more.hidden.is_empty() {
                options.hidden = more.hidden;
            }
            if let Some(names) = self.denied.take() {
                if follow_ups < DENIED_FOLLOW_UPS && !context.cancel.is_cancelled() {
                    follow_ups += 1;
                    context.sink.emit(AgentEvent::ThinkingDelta {
                        text: format!("내장 기능({names})이 거부돼 다른 방법으로 이어 합니다.\n"),
                    });
                    input.insert(0, TurnMessage::text(denied_follow_up(&names)));
                } else {
                    context.sink.emit(AgentEvent::Error {
                        message: format!(
                            "{} CLI가 승인이 필요한 내장 기능을 쓰려다 거부됐습니다: {names}",
                            self.shared.cli.provider()
                        ),
                    });
                }
            }
            if input.is_empty() {
                return TurnEndReason::Completed;
            }
        }
    }

    /// 이어 하던 CLI 세션을 버려야 하면 그 이유. 세션이 없으면 버릴 것도 없다.
    fn stale(&self, refresh: &Refresh) -> Option<&'static str> {
        self.session.as_ref()?;
        if refresh.max_context_tokens > 0 && self.context_tokens > refresh.max_context_tokens {
            return Some("대화 맥락이 커져");
        }
        if refresh.max_turns > 0 && self.turns >= refresh.max_turns {
            return Some("대화가 길어져");
        }
        let idle = self
            .last_run_ms
            .map(|last| now_millis().saturating_sub(last))?;
        (refresh.idle_ms > 0 && idle > refresh.idle_ms).then_some("오래 쉬어")
    }

    /// 일시적 실패면 몇 번 다시 해 본다. 사용자에게 보인 출력(글, 도구 호출)이 있으면
    /// 같은 일을 두 번 하게 될 수 있으니 다시 하지 않는다.
    async fn attempts(
        &mut self,
        prompt: &str,
        images: &[AttachedImage],
        options: &TurnOptions,
        context: &mut TurnContext<'_>,
        turn: &TurnTrace,
        reply: &mut String,
        tagged: &Tagged<'_>,
        stats: &mut TurnStats,
    ) -> Result<TurnEndReason, Failure> {
        let shared = Arc::clone(&self.shared);
        let retries = if options.no_retry {
            0
        } else {
            shared.policy.retries
        };
        let mut tries = 0;
        let mut dropped_session = false;
        loop {
            let session = self.session.clone();
            let span_id = new_span_id();
            let session_name = context.session_id.to_string();
            let observe =
                Observe::new(context.sink, &shared.tracing, turn, &span_id, &session_name);
            let track = Track {
                inner: &observe,
                visible: AtomicBool::new(false),
            };
            let mut attempt = TurnContext {
                inbox: &mut *context.inbox,
                sink: &track,
                cancel: context.cancel,
                session_id: context.session_id,
                state: context.state,
            };
            // 이어 하는 세션이면 CLI가 이미 들고 있는 맥락(바탕 + 대화 기록)을 덩어리에 더한다.
            // 맥락 크기를 알려 주지 않는 CLI(Gemini·Codex는 한 턴 안의 모델 단계 사용량을 합쳐 보낸다)는
            // 0으로 채우지 않고 뺀다.
            let carried = (session.is_some() && self.context_tokens > 0).then(|| {
                (
                    self.base_tokens,
                    self.context_tokens.saturating_sub(self.base_tokens),
                )
            });
            let mut sections =
                prompt_sections(&tagged.tags.sections, estimate_tokens(prompt), carried);
            let started = now_millis();
            let clock = std::time::Instant::now();
            self.last_usage = TurnUsage::default();
            let outcome = self
                .once(prompt.to_owned(), images, options, &mut attempt)
                .await;
            let visible = track.visible.load(Ordering::Relaxed);
            let (text, first_token_ms) = observe.finish();
            let tool_tokens = observe.tool_result_tokens();
            if tool_tokens > 0 {
                sections.push(("tool_results".into(), tool_tokens));
            }
            let attrs = CallAttrs {
                provider: shared.cli.provider(),
                tags: tagged.tags,
                attempt: tries + 1,
                resumed: session.is_some(),
                fresh_reason: if dropped_session {
                    Some("missing_session")
                } else {
                    tagged.fresh_reason
                },
                retry: tries > 0 || dropped_session,
                sections: &sections,
            };
            let usage = SpanUsage {
                // Claude의 입력에는 캐시 쓰기가 들어 있어 따로 뺀다.
                input_tokens: self
                    .last_usage
                    .input_tokens
                    .saturating_sub(self.last_usage.cache_write_tokens),
                output_tokens: self.last_usage.output_tokens,
                cache_read_tokens: self.last_usage.cache_read_tokens,
                cache_write_tokens: self.last_usage.cache_write_tokens,
            };
            stats.add(&attrs, usage, self.last_usage.cost_usd, &sections);
            let mut generation = Span {
                trace_id: turn.trace_id.clone(),
                id: span_id.clone(),
                parent: Some(turn.root_id.clone()),
                name: format!("{} cli", shared.cli.provider()),
                kind: SpanKind::Generation,
                start_ms: started,
                end_ms: now_millis(),
                session: Some(session_name.clone()),
                input: Some(prompt.to_owned()),
                output: Some(text.clone()),
                model: Some(shared.cli.model().to_owned()),
                usage: Some(usage),
                cost_usd: self.last_usage.cost_usd,
                first_token_ms,
                error: outcome
                    .as_ref()
                    .err()
                    .map(|failure| first_line(failure.message())),
                metadata: attrs.metadata(),
                tags: Vec::new(),
            };
            generation.metadata.push((
                "cost_source".into(),
                if self.last_usage.cost_usd.is_some() {
                    "cli"
                } else {
                    "none"
                }
                .into(),
            ));
            generation
                .metadata
                .push(("prompt_tokens".into(), usage.prompt_tokens().to_string()));
            if matches!(outcome, Ok(TurnEndReason::Cancelled)) {
                generation
                    .metadata
                    .push(("cancelled".into(), "true".into()));
            }
            shared.tracing.record(generation);
            reply.push_str(&text);
            let mut call = CliCall {
                at_ms: started,
                duration_ms: u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX),
                session: Some(context.session_id.to_string()),
                input_tokens: self.last_usage.input_tokens,
                output_tokens: self.last_usage.output_tokens,
                ..CliCall::default()
            };
            let failure = match outcome {
                Ok(reason) => {
                    call.outcome = if reason == TurnEndReason::Completed {
                        shared.health.record_success();
                        "completed"
                    } else {
                        "cancelled"
                    }
                    .into();
                    shared.health.record_call(call);
                    return Ok(reason);
                }
                Err(failure) => failure,
            };
            // 저장된 CLI 세션이 사라졌다(다른 모델 CLI의 id, 지워진 기록 등). 세션을 버리고 새로 시작한다.
            // 원문 대화는 라우터나 세션이 다시 붙여 주므로 한 번만 시도한다.
            if session.is_some()
                && !dropped_session
                && !visible
                && is_missing_session(&failure)
                && !context.cancel.is_cancelled()
            {
                dropped_session = true;
                call.outcome = failure.kind().into();
                call.error = Some(first_line(failure.message()));
                shared.health.record_call(call);
                tracing::warn!(
                    provider = shared.cli.provider(),
                    ?failure,
                    "saved cli session not found; starting a fresh one"
                );
                self.session = None;
                context.state.save(&self.state());
                context.sink.emit(AgentEvent::ThinkingDelta {
                    text: format!(
                        "{} CLI가 이어 하던 세션을 찾지 못해 새 세션으로 시작합니다.\n",
                        shared.cli.provider()
                    ),
                });
                continue;
            }
            let retry = matches!(failure, Failure::Transient(_))
                && !visible
                && tries < retries
                && !context.cancel.is_cancelled();
            call.outcome = failure.kind().into();
            call.retried = retry;
            call.error = Some(first_line(failure.message()));
            shared.health.record_call(call);
            tracing::warn!(
                provider = shared.cli.provider(),
                ?failure,
                visible,
                tries,
                retry,
                "cli turn failed"
            );
            if !retry {
                shared.health.record_failure(&failure);
                return Err(failure);
            }
            tries += 1;
            // 실패한 시도의 세션은 이번 요청이 반쯤 들어 있을 수 있어 버리고 원래 세션에서 다시 한다.
            self.session = session;
            context.state.save(&self.state());
            context.sink.emit(AgentEvent::ThinkingDelta {
                text: format!(
                    "{} CLI 실패({}), 다시 시도합니다({tries}/{}).\n",
                    shared.cli.provider(),
                    first_line(failure.message()),
                    retries
                ),
            });
            tokio::select! {
                () = context.cancel.cancelled() => return Ok(TurnEndReason::Cancelled),
                () = tokio::time::sleep(shared.policy.backoff * tries) => {}
            }
        }
    }

    async fn once(
        &mut self,
        prompt: String,
        images: &[AttachedImage],
        options: &TurnOptions,
        context: &mut TurnContext<'_>,
    ) -> Result<TurnEndReason, Failure> {
        let shared = Arc::clone(&self.shared);
        let mut bridge = shared
            .bridge
            .open(&self.key, options.tools.clone(), options.hidden.clone())
            .await
            .map_err(Failure::Fatal)?;
        let launch = shared
            .cli
            .launch(LaunchInput {
                key: &self.key,
                url: &bridge.url,
                session: self.session.as_deref(),
                work_dir: self.work_dir.as_deref(),
                prompt,
                images,
                effort: options.effort.as_deref(),
            })
            .map_err(Failure::Fatal)?;
        let mut parser = shared.cli.parser(&self.key);
        let tools: &ToolRegistry = shared.bridge.tools();
        let mut watch = Watch {
            parser: parser.as_mut(),
            saver: context.state,
            key: &self.key,
            known: self.session.clone(),
            lines: 0,
        };
        let end = run::run(
            launch,
            &mut bridge,
            tools,
            &mut watch,
            context,
            shared.policy.idle_timeout,
        )
        .await
        .map_err(Failure::Fatal)?;
        let lines = watch.lines;
        let result = parser.finish();
        let fresh = self.session.is_none();
        self.denied.clone_from(&result.denied);
        if let Some(session) = result.session_id.clone() {
            self.session = Some(session);
        }
        if let Some(quota) = result.quota.clone() {
            shared.meter.set_quota(quota);
        }
        shared.meter.record(&result.usage);
        self.last_run_ms = Some(now_millis());
        self.turns = if fresh { 1 } else { self.turns + 1 };
        if result.usage.context_tokens > 0 {
            self.context_tokens = result.usage.context_tokens;
            if fresh {
                self.base_tokens = result.usage.context_tokens;
            }
        }
        self.last_usage = result.usage.clone();
        context.sink.emit(AgentEvent::ResponseFinished {
            stop: StopReason::Other(shared.cli.provider().into()),
            usage: event_usage(&result.usage),
        });

        let provider = shared.cli.provider();
        match end {
            RunEnd::Cancelled => Ok(TurnEndReason::Cancelled),
            RunEnd::TimedOut { stderr } => {
                let mut message = format!(
                    "{provider} CLI가 {}초 동안 응답이 없어 중단했습니다.",
                    shared.policy.idle_timeout.as_secs()
                );
                if !stderr.is_empty() {
                    message = format!("{message}\n{stderr}");
                }
                Err(Failure::Transient(message))
            }
            RunEnd::Exited { success, stderr } => {
                if result.completed {
                    return Ok(TurnEndReason::Completed);
                }
                if lines > 0 && result.session_id.is_none() && result.error.is_none() {
                    // JSON 줄은 나왔는데 아는 줄이 하나도 없다. CLI 업데이트로 출력 형식이 바뀐 것이다.
                    let message = format!(
                        "{provider} CLI 출력 형식을 알아보지 못했습니다(JSON 줄 {lines}개). CLI 업데이트로 형식이 바뀌었을 수 있습니다."
                    );
                    shared.health.set_warning(message.clone());
                    return Err(Failure::Fatal(message));
                }
                let quota = result.quota.as_ref();
                if let Some(error) = result.error.filter(|error| !error.is_empty()) {
                    return Err(Failure::from_text(error, quota));
                }
                if !stderr.is_empty() {
                    // 결과 줄 없이 오류만 남겼다. 한도·일시적 오류가 아니면 다시 해도 같다고 본다.
                    return Err(Failure::from_text(stderr, quota));
                }
                // 출력 없이 죽었다. 대개 일시적이다.
                Err(Failure::Transient(format!(
                    "{provider} CLI가 결과 없이 끝났습니다(성공 종료: {success})."
                )))
            }
        }
    }
}

/// 파서에 줄을 넘기면서, CLI 세션 id를 처음 보거나 바뀌면 바로 저장한다.
struct Watch<'a> {
    parser: &'a mut dyn CliParser,
    saver: &'a dyn StateSaver,
    key: &'a str,
    known: Option<String>,
    /// 받은 JSON 줄 수.
    lines: usize,
}

impl StreamParser for Watch<'_> {
    fn line(&mut self, line: &Value, sink: &dyn EventSink) {
        self.lines += 1;
        self.parser.line(line, sink);
        let seen = self.parser.session_id();
        if seen.is_some() && seen != self.known.as_deref() {
            self.known = seen.map(str::to_owned);
            self.saver.save(&cli_state(self.key, seen));
        }
    }
}

fn first_line(text: &str) -> String {
    crate::run::tail(text.lines().next().unwrap_or_default(), 200)
}

/// 이벤트를 그대로 넘기면서 사용자에게 보이는 출력(글, 도구 호출)이 있었는지 적어 둔다.
pub(crate) struct Track<'a> {
    pub inner: &'a dyn EventSink,
    pub visible: AtomicBool,
}

impl EventSink for Track<'_> {
    fn emit(&self, event: AgentEvent) {
        if is_visible(&event) {
            self.visible.store(true, Ordering::Relaxed);
        }
        self.inner.emit(event);
    }
}

/// 다시 하면 사용자에게 중복으로 보일 이벤트.
pub(crate) fn is_visible(event: &AgentEvent) -> bool {
    matches!(
        event,
        AgentEvent::TextDelta { .. }
            | AgentEvent::ToolCallStarted { .. }
            | AgentEvent::ToolCallRunning { .. }
            | AgentEvent::ToolCallFinished { .. }
    )
}

#[async_trait]
impl<C: Cli> Conversation for CliConversation<C> {
    async fn run_turn(
        &mut self,
        messages: Vec<TurnMessage>,
        mut context: TurnContext<'_>,
    ) -> TurnEndReason {
        context.sink.emit(AgentEvent::TurnStarted);
        let reason = self.drive(messages, &mut context).await;
        context.sink.emit(AgentEvent::TurnFinished {
            reason: reason.clone(),
        });
        reason
    }

    fn state(&self) -> Value {
        let mut state = cli_state(&self.key, self.session.as_deref());
        state["last_run_ms"] = json!(self.last_run_ms);
        state["context_tokens"] = json!(self.context_tokens);
        state["base_tokens"] = json!(self.base_tokens);
        state["turns"] = json!(self.turns);
        state["input_tokens"] = json!(self.last_usage.input_tokens);
        state["cache_read_tokens"] = json!(self.last_usage.cache_read_tokens);
        state
    }
}

fn event_usage(usage: &TurnUsage) -> Usage {
    let clamp = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    Usage {
        input_tokens: clamp(usage.input_tokens),
        output_tokens: clamp(usage.output_tokens),
        cache_read_input_tokens: clamp(usage.cache_read_tokens),
        cache_creation_input_tokens: 0,
    }
}

/// 이어 하려던 CLI 세션이 없다는 오류인지(CLI마다 말이 다르다).
fn is_missing_session(failure: &Failure) -> bool {
    let lower = failure.message().to_lowercase();
    matches!(failure, Failure::Fatal(_))
        && [
            "no conversation found",
            "session not found",
            "conversation not found",
            "no session found",
        ]
        .iter()
        .any(|text| lower.contains(text))
}

#[cfg(test)]
mod missing_session_tests {
    use super::*;

    #[test]
    fn recognises_a_session_that_is_gone() {
        let gone = Failure::Fatal("No conversation found with session ID: 0a44".into());
        assert!(is_missing_session(&gone));
        assert!(!is_missing_session(&Failure::Fatal("auth failed".into())));
        assert!(!is_missing_session(&Failure::Transient(
            "no conversation found".into()
        )));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, atomic::AtomicUsize};

    use super::*;

    /// 처음 `denials`번은 내장 기능이 거부된 채 끝나는 CLI.
    struct Denying {
        denials: usize,
        runs: AtomicUsize,
        prompts: Arc<Mutex<Vec<String>>>,
    }

    struct Done(Option<String>);

    impl StreamParser for Done {
        fn line(&mut self, _: &Value, _: &dyn EventSink) {}
    }

    impl CliParser for Done {
        fn finish(&mut self) -> TurnResult {
            TurnResult {
                completed: true,
                denied: self.0.take(),
                ..TurnResult::default()
            }
        }
        fn session_id(&self) -> Option<&str> {
            None
        }
    }

    #[async_trait]
    impl Cli for Denying {
        fn provider(&self) -> &'static str {
            "fake"
        }
        fn model(&self) -> &str {
            "m"
        }
        fn launch(&self, input: LaunchInput<'_>) -> Result<Launch, String> {
            if let Ok(mut prompts) = self.prompts.lock() {
                prompts.push(input.prompt);
            }
            let (program, args) = if cfg!(windows) {
                ("cmd", vec!["/C", "exit 0"])
            } else {
                ("sh", vec!["-c", "exit 0"])
            };
            Ok(Launch {
                program: program.into(),
                args: args.into_iter().map(Into::into).collect(),
                envs: Vec::new(),
                cwd: std::env::temp_dir(),
                stdin: String::new(),
            })
        }
        fn parser(&self, _: &str) -> Box<dyn CliParser> {
            let run = self.runs.fetch_add(1, Ordering::Relaxed);
            Box::new(Done((run < self.denials).then(|| "Bash".to_owned())))
        }
        fn check_spec(&self) -> CheckSpec<'_> {
            unreachable!("not checked in tests")
        }
    }

    #[derive(Default)]
    struct Events(Mutex<Vec<AgentEvent>>);

    impl EventSink for Events {
        fn emit(&self, event: AgentEvent) {
            if let Ok(mut events) = self.0.lock() {
                events.push(event);
            }
        }
    }

    struct NoInbox;

    impl agent::Inbox for NoInbox {
        fn drain(&mut self) -> Vec<TurnMessage> {
            Vec::new()
        }
    }

    /// 보낸 프롬프트들과 오류 이벤트 수.
    async fn turn(denials: usize) -> (Vec<String>, usize) {
        let prompts: Arc<Mutex<Vec<String>>> = Arc::default();
        let backend = CliBackend::new(
            Denying {
                denials,
                runs: AtomicUsize::new(0),
                prompts: Arc::clone(&prompts),
            },
            Arc::new(ToolBridge::new(ToolRegistry::new())),
        );
        let mut conversation =
            backend.conversation("k".into(), None, &ConversationOptions::default());
        let events = Events::default();
        let end = conversation
            .run_turn(
                vec![TurnMessage::text("일 해 줘")],
                TurnContext {
                    inbox: &mut NoInbox,
                    sink: &events,
                    cancel: &tokio_util::sync::CancellationToken::new(),
                    session_id: &domain::ids::SessionId::new("s"),
                    state: &agent::testing::DiscardState,
                },
            )
            .await;
        assert_eq!(end, TurnEndReason::Completed);
        let errors = events.0.lock().map_or(0, |events| {
            events
                .iter()
                .filter(|event| matches!(event, AgentEvent::Error { .. }))
                .count()
        });
        let sent = prompts.lock().map(|p| p.clone()).unwrap_or_default();
        (sent, errors)
    }

    #[tokio::test]
    async fn a_denial_continues_the_turn() {
        let (sent, errors) = turn(1).await;
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1], denied_follow_up("Bash"));
        assert_eq!(errors, 0);
    }

    #[tokio::test]
    async fn repeated_denials_stop_with_an_error() {
        let (sent, errors) = turn(10).await;
        assert_eq!(sent.len(), 1 + DENIED_FOLLOW_UPS as usize);
        assert_eq!(errors, 1);
    }

    fn refresh_options() -> TurnOptions {
        TurnOptions {
            refresh: Some(Refresh {
                idle_ms: 60_000,
                max_context_tokens: 1000,
                max_turns: 0,
                preface: "RECAP".into(),
            }),
            ..TurnOptions::default()
        }
    }

    async fn refreshed_prompt(context_tokens: u64, idle_ms: u64) -> String {
        let prompts: Arc<Mutex<Vec<String>>> = Arc::default();
        let backend = CliBackend::new(
            Denying {
                denials: 0,
                runs: AtomicUsize::new(0),
                prompts: Arc::clone(&prompts),
            },
            Arc::new(ToolBridge::new(ToolRegistry::new())),
        );
        let mut conversation = backend.conversation(
            "k".into(),
            Some("old".into()),
            &ConversationOptions::default(),
        );
        conversation.context_tokens = context_tokens;
        conversation.last_run_ms = Some(now_millis().saturating_sub(idle_ms));
        let mut message = TurnMessage::text("다음 질문");
        message.options = refresh_options();
        conversation
            .run_turn(
                vec![message],
                TurnContext {
                    inbox: &mut NoInbox,
                    sink: &Events::default(),
                    cancel: &tokio_util::sync::CancellationToken::new(),
                    session_id: &domain::ids::SessionId::new("s"),
                    state: &agent::testing::DiscardState,
                },
            )
            .await;
        prompts.lock().map(|p| p[0].clone()).unwrap_or_default()
    }

    #[test]
    fn a_session_with_enough_turns_is_replaced() {
        let backend = CliBackend::new(
            Denying {
                denials: 0,
                runs: AtomicUsize::new(0),
                prompts: Arc::default(),
            },
            Arc::new(ToolBridge::new(ToolRegistry::new())),
        );
        let mut conversation = backend.conversation(
            "k".into(),
            Some("old".into()),
            &ConversationOptions::default(),
        );
        let refresh = Refresh {
            max_turns: 8,
            ..Refresh::default()
        };
        conversation.turns = 7;
        assert_eq!(conversation.stale(&refresh), None);
        conversation.turns = 8;
        assert_eq!(conversation.stale(&refresh), Some("대화가 길어져"));
        // 세션이 없으면 버릴 것도 없다.
        conversation.session = None;
        assert_eq!(conversation.stale(&refresh), None);
    }

    #[derive(Default)]
    struct Collected(Mutex<Vec<Span>>);

    impl domain::trace::Tracer for Collected {
        fn record(&self, span: Span) {
            if let Ok(mut spans) = self.0.lock() {
                spans.push(span);
            }
        }
    }

    #[tokio::test]
    async fn traces_carry_the_role_flags_and_prompt_sections() {
        let collected = Arc::new(Collected::default());
        let tracing = Arc::new(Tracing::new(
            Arc::clone(&collected) as _,
            agent::trace::ContentMode::Hash,
        ));
        let backend = CliBackend::new(
            Denying {
                denials: 0,
                runs: AtomicUsize::new(0),
                prompts: Arc::default(),
            },
            Arc::new(ToolBridge::new(ToolRegistry::new())),
        )
        .with_tracing(tracing);
        let mut conversation = backend.conversation(
            "k".into(),
            Some("old".into()),
            &ConversationOptions::default(),
        );
        conversation.last_run_ms = Some(now_millis().saturating_sub(120_000));
        let mut message = TurnMessage::text("다음 질문");
        message.options = TurnOptions {
            refresh: Some(Refresh {
                idle_ms: 60_000,
                max_context_tokens: 0,
                max_turns: 0,
                preface: agent::Preface::lazy_sized(|| {
                    ("RECAP".into(), vec![("memory".into(), 40)])
                }),
            }),
            trace: TraceTags {
                role: Some("thread".into()),
                project: Some("p1".into()),
                route: Some("code".into()),
                failover: Some("error".into()),
                sections: Vec::new(),
            },
            ..TurnOptions::default()
        };
        conversation
            .run_turn(
                vec![message],
                TurnContext {
                    inbox: &mut NoInbox,
                    sink: &Events::default(),
                    cancel: &tokio_util::sync::CancellationToken::new(),
                    session_id: &domain::ids::SessionId::new("s"),
                    state: &agent::testing::DiscardState,
                },
            )
            .await;
        let spans = collected.0.lock().map(|s| s.clone()).unwrap_or_default();
        let meta = |span: &Span, key: &str| {
            span.metadata
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };
        let root = spans.iter().find(|s| s.kind == SpanKind::Turn);
        let call = spans.iter().find(|s| s.kind == SpanKind::Generation);
        let (Some(root), Some(call)) = (root, call) else {
            panic!("expected a turn and a generation span");
        };
        assert_eq!(root.name, "turn/thread");
        assert!(root.tags.iter().any(|t| t == "role:thread"));
        assert!(root.tags.iter().any(|t| t == "failover"));
        for span in [root, call] {
            assert_eq!(meta(span, "role").as_deref(), Some("thread"));
            assert_eq!(meta(span, "project_id").as_deref(), Some("p1"));
            assert_eq!(meta(span, "route").as_deref(), Some("code"));
            assert_eq!(meta(span, "failover").as_deref(), Some("error"));
            assert_eq!(meta(span, "turn_kind").as_deref(), Some("fresh"));
            assert_eq!(meta(span, "fresh_reason").as_deref(), Some("idle"));
            assert_eq!(meta(span, "est_tokens_memory").as_deref(), Some("40"));
        }
        assert!(meta(call, "est_tokens_message").is_some());
        assert_eq!(meta(call, "cost_source").as_deref(), Some("none"));
        assert_eq!(meta(root, "model_calls").as_deref(), Some("1"));
        // 본문은 해시로만 나간다.
        assert!(
            call.input
                .as_deref()
                .is_some_and(|i| i.starts_with("hash="))
        );
    }

    async fn resumed_sections(context_tokens: u64, base_tokens: u64) -> Vec<(String, String)> {
        let collected = Arc::new(Collected::default());
        let backend = CliBackend::new(
            Denying {
                denials: 0,
                runs: AtomicUsize::new(0),
                prompts: Arc::default(),
            },
            Arc::new(ToolBridge::new(ToolRegistry::new())),
        )
        .with_tracing(Arc::new(Tracing::new(
            Arc::clone(&collected) as _,
            agent::trace::ContentMode::Off,
        )));
        let mut conversation = backend.conversation(
            "k".into(),
            Some("old".into()),
            &ConversationOptions::default(),
        );
        conversation.context_tokens = context_tokens;
        conversation.base_tokens = base_tokens;
        conversation
            .run_turn(
                vec![TurnMessage::text("다음 질문")],
                TurnContext {
                    inbox: &mut NoInbox,
                    sink: &Events::default(),
                    cancel: &tokio_util::sync::CancellationToken::new(),
                    session_id: &domain::ids::SessionId::new("s"),
                    state: &agent::testing::DiscardState,
                },
            )
            .await;
        collected
            .0
            .lock()
            .map(|spans| {
                spans
                    .iter()
                    .find(|span| span.kind == SpanKind::Generation)
                    .map(|span| span.metadata.clone())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn a_resumed_turn_splits_the_carried_context_only_when_the_cli_reports_it() {
        let value = |meta: &[(String, String)], key: &str| {
            meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        };
        let known = resumed_sections(5000, 1200).await;
        assert_eq!(value(&known, "turn_kind").as_deref(), Some("resumed"));
        assert_eq!(
            value(&known, "est_tokens_session_base").as_deref(),
            Some("1200")
        );
        assert_eq!(value(&known, "est_tokens_history").as_deref(), Some("3800"));
        let unknown = resumed_sections(0, 0).await;
        assert_eq!(value(&unknown, "turn_kind").as_deref(), Some("resumed"));
        assert_eq!(value(&unknown, "est_tokens_session_base"), None);
        assert_eq!(value(&unknown, "est_tokens_history"), None);
        assert!(value(&unknown, "est_tokens_message").is_some());
    }

    #[tokio::test]
    async fn a_large_or_idle_session_starts_fresh_with_the_preface() {
        assert_eq!(refreshed_prompt(5000, 0).await, "RECAP\n\n다음 질문");
        assert_eq!(refreshed_prompt(10, 120_000).await, "RECAP\n\n다음 질문");
        assert_eq!(refreshed_prompt(10, 0).await, "다음 질문");
    }
}
