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
    BackendInfo, Conversation, ConversationFactory, ConversationOptions, StateSaver, ToolRegistry,
    TurnContext,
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
    observe::Observe,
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
        Ok(Box::new(self.conversation(key, session, options)))
    }

    fn supports_work_dir(&self) -> bool {
        true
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
}

impl<C: Cli> CliConversation<C> {
    async fn drive(&mut self, texts: Vec<String>, context: &mut TurnContext<'_>) -> TurnEndReason {
        let mut input = texts;
        loop {
            let prompt = input.join("\n\n");
            let turn = self.shared.tracing.begin(context.session_id);
            let start_ms = now_millis();
            let mut reply = String::new();
            let mut error = None;
            let reason = match self.attempts(&prompt, context, &turn, &mut reply).await {
                Ok(reason) => reason,
                Err(failure) => {
                    error = Some(first_line(failure.message()));
                    context.sink.emit(AgentEvent::Error {
                        message: failure.message().to_owned(),
                    });
                    TurnEndReason::Error
                }
            };
            self.shared.tracing.record(Span {
                trace_id: turn.trace_id,
                id: turn.root_id,
                name: "turn".into(),
                kind: SpanKind::Turn,
                start_ms,
                end_ms: now_millis(),
                session: Some(context.session_id.to_string()),
                input: Some(prompt),
                output: Some(reply),
                error,
                ..Span::default()
            });
            if reason != TurnEndReason::Completed {
                return reason;
            }
            // CLI 한 번이 도는 동안 도착한 메시지는 이어서 보낸다.
            input = context.inbox.drain();
            if input.is_empty() {
                return TurnEndReason::Completed;
            }
        }
    }

    /// 일시적 실패면 몇 번 다시 해 본다. 사용자에게 보인 출력(글, 도구 호출)이 있으면
    /// 같은 일을 두 번 하게 될 수 있으니 다시 하지 않는다.
    async fn attempts(
        &mut self,
        prompt: &str,
        context: &mut TurnContext<'_>,
        turn: &TurnTrace,
        reply: &mut String,
    ) -> Result<TurnEndReason, Failure> {
        let shared = Arc::clone(&self.shared);
        let mut tries = 0;
        let mut dropped_session = false;
        loop {
            let session = self.session.clone();
            let span_id = new_span_id();
            let session_name = context.session_id.to_string();
            let observe = Observe::new(
                context.sink,
                &shared.tracing,
                turn,
                &span_id,
                &session_name,
            );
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
            let started = now_millis();
            let clock = std::time::Instant::now();
            self.last_usage = TurnUsage::default();
            let outcome = self.once(prompt.to_owned(), &mut attempt).await;
            let visible = track.visible.load(Ordering::Relaxed);
            let (text, first_token_ms) = observe.finish();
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
                usage: Some(SpanUsage {
                    input_tokens: self.last_usage.input_tokens,
                    output_tokens: self.last_usage.output_tokens,
                    cache_read_tokens: self.last_usage.cache_read_tokens,
                }),
                cost_usd: self.last_usage.cost_usd,
                first_token_ms,
                error: outcome
                    .as_ref()
                    .err()
                    .map(|failure| first_line(failure.message())),
                metadata: vec![
                    ("provider".into(), shared.cli.provider().into()),
                    ("attempt".into(), (tries + 1).to_string()),
                    ("resumed".into(), session.is_some().to_string()),
                ],
            };
            if matches!(outcome, Ok(TurnEndReason::Cancelled)) {
                generation.metadata.push(("cancelled".into(), "true".into()));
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
                context.state.save(&cli_state(&self.key, None));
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
                && tries < shared.policy.retries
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
            context
                .state
                .save(&cli_state(&self.key, self.session.as_deref()));
            context.sink.emit(AgentEvent::ThinkingDelta {
                text: format!(
                    "{} CLI 실패({}), 다시 시도합니다({tries}/{}).\n",
                    shared.cli.provider(),
                    first_line(failure.message()),
                    shared.policy.retries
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
        context: &mut TurnContext<'_>,
    ) -> Result<TurnEndReason, Failure> {
        let shared = Arc::clone(&self.shared);
        let mut bridge = shared
            .bridge
            .open(&self.key)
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
        if let Some(session) = result.session_id.clone() {
            self.session = Some(session);
        }
        if let Some(quota) = result.quota.clone() {
            shared.meter.set_quota(quota);
        }
        shared.meter.record(&result.usage);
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
        texts: Vec<String>,
        mut context: TurnContext<'_>,
    ) -> TurnEndReason {
        context.sink.emit(AgentEvent::TurnStarted);
        let reason = self.drive(texts, &mut context).await;
        context.sink.emit(AgentEvent::TurnFinished {
            reason: reason.clone(),
        });
        reason
    }

    fn state(&self) -> Value {
        cli_state(&self.key, self.session.as_deref())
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
