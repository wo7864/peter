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
    StateSaver, ToolRegistry, TurnContext, TurnMessage, TurnOptions,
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
        loop {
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
                self.session = None;
                context.state.save(&self.state());
                context.sink.emit(AgentEvent::ThinkingDelta {
                    text: format!("{why} 요약을 붙여 새 세션으로 시작합니다.\n"),
                });
                let preface = refresh.preface;
                let preface = tokio::task::spawn_blocking(move || preface.build())
                    .await
                    .unwrap_or_default();
                prompt = format!("{preface}\n\n{prompt}");
            }
            let images: Vec<AttachedImage> = input.into_iter().flat_map(|m| m.images).collect();
            let turn = self.shared.tracing.begin(context.session_id);
            let start_ms = now_millis();
            let mut reply = String::new();
            let mut error = None;
            let reason = match self
                .attempts(&prompt, &images, &options, context, &turn, &mut reply)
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
            let started = now_millis();
            let clock = std::time::Instant::now();
            self.last_usage = TurnUsage::default();
            let outcome = self
                .once(prompt.to_owned(), images, options, &mut attempt)
                .await;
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

    #[tokio::test]
    async fn a_large_or_idle_session_starts_fresh_with_the_preface() {
        assert_eq!(refreshed_prompt(5000, 0).await, "RECAP\n\n다음 질문");
        assert_eq!(refreshed_prompt(10, 120_000).await, "RECAP\n\n다음 질문");
        assert_eq!(refreshed_prompt(10, 0).await, "다음 질문");
    }
}
