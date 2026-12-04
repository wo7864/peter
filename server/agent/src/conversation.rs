//! 대화 포트. 세션은 턴 실행을 `Conversation`에 맡긴다.
//! 우리 루프(`NativeConversation`)와 외부 에이전트 런타임(예: Codex app-server)이 같은 포트를 구현한다.

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    event::{EventSink, TurnEndReason},
    ids::SessionId,
    message::{ContentBlock, Message, Role, ToolResultContent},
    provider::Provider,
};
use serde_json::{Value, json};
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
    /// 이 대화의 세션. 도구가 출처 기록 등에 쓴다.
    pub session_id: &'a SessionId,
}

/// 세션 하나의 대화 상태와 턴 실행.
#[async_trait]
pub trait Conversation: Send {
    /// `texts`로 턴을 시작해 끝까지 실행한다. `TurnStarted`/`TurnFinished` 이벤트도 여기서 낸다.
    async fn run_turn(&mut self, texts: Vec<String>, context: TurnContext<'_>) -> TurnEndReason;

    /// 서버를 재시작한 뒤 대화를 이어 가는 데 필요한 상태. `ConversationFactory::restore`가 받는다.
    fn state(&self) -> Value;
}

/// 세션 목록에 보여 줄 백엔드 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendInfo {
    pub backend: String,
    pub model: String,
}

/// 세션마다 대화를 만든다.
pub trait ConversationFactory: Send + Sync {
    fn create(&self) -> Box<dyn Conversation>;

    /// 저장해 둔 상태로 대화를 되살린다.
    fn restore(&self, state: Value) -> Result<Box<dyn Conversation>, String>;

    fn info(&self) -> BackendInfo;

    /// 세션을 지울 때 백엔드 쪽 자원(예: Codex 스레드)을 정리한다.
    fn discard(&self, _state: &Value) {}
}

/// 우리 에이전트 루프의 실행 환경. 모든 세션이 공유한다.
pub struct AgentRuntime {
    pub provider: Arc<dyn Provider>,
    pub tools: ToolRegistry,
    pub config: AgentConfig,
    pub info: BackendInfo,
}

impl AgentRuntime {
    fn conversation(&self, history: Vec<Message>) -> NativeConversation {
        NativeConversation {
            provider: Arc::clone(&self.provider),
            tools: self.tools.clone(),
            config: self.config.clone(),
            history,
        }
    }
}

impl ConversationFactory for AgentRuntime {
    fn create(&self) -> Box<dyn Conversation> {
        Box::new(self.conversation(Vec::new()))
    }

    fn restore(&self, mut state: Value) -> Result<Box<dyn Conversation>, String> {
        let history = serde_json::from_value(state["history"].take())
            .map_err(|error| format!("saved history cannot be read: {error}"))?;
        Ok(Box::new(self.conversation(history)))
    }

    fn info(&self) -> BackendInfo {
        self.info.clone()
    }
}

/// 저장한 이력에서 이미지를 대신하는 글. 복원한 뒤 모델은 필요하면 새로 스크린샷을 찍는다.
const OMITTED_IMAGE: &str = "[이전 스크린샷 생략]";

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
            session_id: Some(context.session_id),
        };
        turn.run(&mut self.history, context.inbox).await
    }

    /// 이미지를 자리표시 글로 바꾼 이력. DB가 스크린샷으로 커지지 않게 한다.
    fn state(&self) -> Value {
        let history: Vec<Message> = self.history.iter().map(without_images).collect();
        json!({ "history": history })
    }
}

fn without_images(message: &Message) -> Message {
    let content = message
        .content
        .iter()
        .map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => ContentBlock::ToolResult {
                tool_use_id: tool_use_id.clone(),
                content: content
                    .iter()
                    .map(|part| match part {
                        ToolResultContent::Image { .. } => ToolResultContent::Text {
                            text: OMITTED_IMAGE.into(),
                        },
                        text @ ToolResultContent::Text { .. } => text.clone(),
                    })
                    .collect(),
                is_error: *is_error,
            },
            other => other.clone(),
        })
        .collect();
    Message {
        role: message.role,
        content,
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

    #[test]
    fn state_replaces_images_with_a_placeholder() {
        let message = Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: domain::ids::ToolCallId::new("t"),
                content: vec![
                    ToolResultContent::Text { text: "ok".into() },
                    ToolResultContent::Image {
                        media_type: "image/png".into(),
                        data: "AAA".into(),
                    },
                ],
                is_error: false,
            }],
        };
        let ContentBlock::ToolResult { content, .. } = &without_images(&message).content[0] else {
            panic!("not a tool result");
        };
        assert_eq!(
            content,
            &vec![
                ToolResultContent::Text { text: "ok".into() },
                ToolResultContent::Text {
                    text: OMITTED_IMAGE.into()
                },
            ]
        );
    }
}
