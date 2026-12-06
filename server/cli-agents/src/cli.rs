//! CLI 에이전트 공통부: 대화 팩토리와 턴 실행. CLI마다 다른 것(실행 인자, 출력 해석)은 `Cli`가 맡는다.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use agent::{
    BackendInfo, Conversation, ConversationFactory, ConversationOptions, ToolRegistry, TurnContext,
};
use async_trait::async_trait;
use domain::{
    event::{AgentEvent, TurnEndReason},
    provider::{StopReason, Usage},
    usage::{AccountUsage, UsageSource},
};
use serde_json::{Value, json};

use crate::{
    bridge::ToolBridge,
    meter::{Meter, Quota, TurnUsage},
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
}

#[async_trait]
pub trait Cli: Send + Sync + 'static {
    fn provider(&self) -> &'static str;
    fn model(&self) -> &str;
    fn launch(&self, input: LaunchInput<'_>) -> Result<Launch, String>;
    fn parser(&self) -> Box<dyn CliParser>;
    /// 계정 한도를 직접 물어본다(가능할 때). 기본은 모름.
    async fn read_quota(&self) -> Option<Quota> {
        None
    }
    /// 대화를 지울 때 CLI 쪽 자원을 정리한다.
    fn discard(&self, _key: &str, _session: Option<&str>) {}
}

pub(crate) struct Shared<C> {
    pub cli: C,
    pub bridge: Arc<ToolBridge>,
    pub meter: Arc<Meter>,
}

/// CLI 하나를 백엔드로 쓰는 대화 팩토리.
pub struct CliBackend<C: Cli> {
    shared: Arc<Shared<C>>,
}

impl<C: Cli> CliBackend<C> {
    pub fn new(cli: C, bridge: Arc<ToolBridge>) -> Self {
        let meter = Arc::new(Meter::new(cli.provider(), cli.model().to_owned()));
        Self {
            shared: Arc::new(Shared { cli, bridge, meter }),
        }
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
}

pub struct CliConversation<C> {
    shared: Arc<Shared<C>>,
    key: String,
    session: Option<String>,
    work_dir: Option<PathBuf>,
}

impl<C: Cli> CliConversation<C> {
    async fn drive(&mut self, texts: Vec<String>, context: &mut TurnContext<'_>) -> TurnEndReason {
        let mut input = texts;
        loop {
            let reason = match self.once(input.join("\n\n"), context).await {
                Ok(reason) => reason,
                Err(message) => {
                    context.sink.emit(AgentEvent::Error { message });
                    TurnEndReason::Error
                }
            };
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

    async fn once(
        &mut self,
        prompt: String,
        context: &mut TurnContext<'_>,
    ) -> Result<TurnEndReason, String> {
        let shared = Arc::clone(&self.shared);
        let mut bridge = shared.bridge.open(&self.key).await?;
        let launch = shared.cli.launch(LaunchInput {
            key: &self.key,
            url: &bridge.url,
            session: self.session.as_deref(),
            work_dir: self.work_dir.as_deref(),
            prompt,
        })?;
        let mut parser = shared.cli.parser();
        let tools: &ToolRegistry = shared.bridge.tools();
        let end = run::run(launch, &mut bridge, tools, parser.as_mut(), context).await?;
        let result = parser.finish();
        if let Some(session) = result.session_id.clone() {
            self.session = Some(session);
        }
        if let Some(quota) = result.quota.clone() {
            shared.meter.set_quota(quota);
        }
        shared.meter.record(&result.usage);
        context.sink.emit(AgentEvent::ResponseFinished {
            stop: StopReason::Other(shared.cli.provider().into()),
            usage: event_usage(&result.usage),
        });

        match end {
            RunEnd::Cancelled => Ok(TurnEndReason::Cancelled),
            RunEnd::Exited { success, stderr } => {
                if result.completed {
                    return Ok(TurnEndReason::Completed);
                }
                let message = result
                    .error
                    .filter(|error| !error.is_empty())
                    .or_else(|| (!stderr.is_empty()).then(|| stderr.clone()))
                    .unwrap_or_else(|| {
                        format!(
                            "{} CLI가 결과 없이 끝났습니다(성공 종료: {success}).",
                            shared.cli.provider()
                        )
                    });
                Err(message)
            }
        }
    }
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
        json!({ "key": self.key, "session": self.session })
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
