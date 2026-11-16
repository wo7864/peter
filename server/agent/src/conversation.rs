//! 대화 포트. 세션은 턴 실행을 `Conversation`에 맡긴다.
//! 우리 루프(`NativeConversation`)와 외부 에이전트 런타임(예: Codex app-server)이 같은 포트를 구현한다.

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    event::{EventSink, TurnEndReason},
    message::{ContentBlock, Message, Role},
    provider::Provider,
};
use tokio_util::sync::CancellationToken;

use crate::{
    registry::ToolRegistry,
    turn::{AgentConfig, Inbox, Turn},
};

/// 한 턴을 실행하는 데 필요한 세션 쪽 자원.
pub struct TurnContext<'a> {
    /// 턴 진행 중에 도착한 사용자 메시지.
    pub inbox: &'a mut (dyn Inbox + Send),
    pub sink: &'a dyn EventSink,
    pub cancel: &'a CancellationToken,
}

/// 세션 하나의 대화 상태와 턴 실행.
#[async_trait]
pub trait Conversation: Send {
    /// `texts`로 턴을 시작해 끝까지 실행한다. `TurnStarted`/`TurnFinished` 이벤트도 여기서 낸다.
    async fn run_turn(&mut self, texts: Vec<String>, context: TurnContext<'_>) -> TurnEndReason;
}

/// 세션마다 새 대화를 만든다.
pub trait ConversationFactory: Send + Sync {
    fn create(&self) -> Box<dyn Conversation>;
}

/// 우리 에이전트 루프의 실행 환경. 모든 세션이 공유한다.
pub struct AgentRuntime {
    pub provider: Arc<dyn Provider>,
    pub tools: ToolRegistry,
    pub config: AgentConfig,
}

impl ConversationFactory for AgentRuntime {
    fn create(&self) -> Box<dyn Conversation> {
        Box::new(NativeConversation {
            provider: Arc::clone(&self.provider),
            tools: self.tools.clone(),
            config: self.config.clone(),
            history: Vec::new(),
        })
    }
}

/// 우리 루프로 동작하는 대화. 이력을 직접 들고 Provider를 호출한다.
pub struct NativeConversation {
    provider: Arc<dyn Provider>,
    tools: ToolRegistry,
    config: AgentConfig,
    history: Vec<Message>,
}

#[async_trait]
impl Conversation for NativeConversation {
    async fn run_turn(&mut self, texts: Vec<String>, context: TurnContext<'_>) -> TurnEndReason {
        append_user_texts(&mut self.history, texts);
        let turn = Turn {
            provider: self.provider.as_ref(),
            tools: &self.tools,
            config: &self.config,
            sink: context.sink,
            cancel: context.cancel,
        };
        turn.run(&mut self.history, context.inbox).await
    }
}

/// 이력 끝에 사용자 텍스트를 붙인다. 응답 전에 중단되어 마지막이 이미 사용자 메시지면 그 메시지에 합친다.
fn append_user_texts(history: &mut Vec<Message>, texts: Vec<String>) {
    let blocks = texts.into_iter().map(|text| ContentBlock::Text { text });
    match history.last_mut() {
        Some(last) if last.role == Role::User => last.content.extend(blocks),
        _ => history.push(Message {
            role: Role::User,
            content: blocks.collect(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_texts_merge_into_trailing_user_message() {
        let mut history = vec![Message::user_text("first")];
        append_user_texts(&mut history, vec!["second".into()]);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].content.len(), 2);
    }
}
