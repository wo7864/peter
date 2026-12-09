//! 테스트용 가짜 구현. 다른 크레이트의 테스트는 `testing` 기능으로 쓴다.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use domain::event::{AgentEvent, EventSink, TurnEndReason};
use serde_json::{Value, json};

use crate::conversation::{
    AttachedImage, BackendInfo, Conversation, ConversationFactory, ConversationOptions, StateSaver,
    TurnContext, TurnMessage,
};

/// 미리 정한 답을 턴마다 하나씩 내는 대화 공장. 답이 바닥나면 [`Fallback`]대로 한다.
#[derive(Clone)]
pub struct ScriptedFactory {
    replies: Arc<Mutex<VecDeque<String>>>,
    fallback: Fallback,
    /// 턴마다 받은 사용자 글과, 그 대화가 그 전에 끝낸 턴 수.
    pub received: Arc<Mutex<Vec<(usize, Vec<String>)>>>,
    /// 턴마다 받은 첨부 이미지 목록.
    pub received_images: Arc<Mutex<Vec<Vec<AttachedImage>>>>,
}

/// 준비한 답이 바닥난 뒤의 동작.
#[derive(Clone)]
pub enum Fallback {
    /// 취소될 때까지 답하지 않는다(턴이 멈춘 상태를 흉내 낸다).
    Hang,
    /// 같은 답을 계속 한다.
    Repeat(String),
}

impl ScriptedFactory {
    pub fn new(replies: &[&str]) -> Self {
        Self {
            replies: Arc::new(Mutex::new(
                replies.iter().map(|r| (*r).to_owned()).collect(),
            )),
            fallback: Fallback::Hang,
            received: Arc::default(),
            received_images: Arc::default(),
        }
    }

    pub fn hanging() -> Self {
        Self::new(&[])
    }

    pub fn always(reply: &str) -> Self {
        Self {
            fallback: Fallback::Repeat(reply.into()),
            ..Self::new(&[])
        }
    }

    fn conversation(&self, turns: usize) -> Box<dyn Conversation> {
        Box::new(ScriptedConversation {
            factory: self.clone(),
            turns,
        })
    }
}

impl ConversationFactory for ScriptedFactory {
    fn create(&self, _options: &ConversationOptions) -> Box<dyn Conversation> {
        self.conversation(0)
    }

    fn restore(
        &self,
        state: Value,
        _options: &ConversationOptions,
    ) -> Result<Box<dyn Conversation>, String> {
        let turns = state["turns"].as_u64().ok_or("no turn count")? as usize;
        Ok(self.conversation(turns))
    }

    fn info(&self) -> BackendInfo {
        BackendInfo {
            backend: "test".into(),
            model: "scripted".into(),
        }
    }
}

struct ScriptedConversation {
    factory: ScriptedFactory,
    turns: usize,
}

#[async_trait]
impl Conversation for ScriptedConversation {
    async fn run_turn(
        &mut self,
        messages: Vec<TurnMessage>,
        context: TurnContext<'_>,
    ) -> TurnEndReason {
        context.sink.emit(AgentEvent::TurnStarted);
        let texts = messages.iter().map(|m| m.text.clone()).collect();
        let images = messages
            .into_iter()
            .flat_map(|m| m.images)
            .collect::<Vec<_>>();
        self.factory
            .received
            .lock()
            .unwrap()
            .push((self.turns, texts));
        self.factory.received_images.lock().unwrap().push(images);
        let next = self.factory.replies.lock().unwrap().pop_front();
        let reply = next.or_else(|| match &self.factory.fallback {
            Fallback::Repeat(reply) => Some(reply.clone()),
            Fallback::Hang => None,
        });
        let reason = match reply {
            Some(text) => {
                context.sink.emit(AgentEvent::TextDelta { text });
                self.turns += 1;
                TurnEndReason::Completed
            }
            None => {
                context.cancel.cancelled().await;
                TurnEndReason::Cancelled
            }
        };
        context.sink.emit(AgentEvent::TurnFinished {
            reason: reason.clone(),
        });
        reason
    }

    fn state(&self) -> Value {
        json!({ "turns": self.turns })
    }
}

/// 받은 이벤트를 모아두는 싱크.
#[derive(Default)]
pub struct RecordingSink {
    pub events: Mutex<Vec<AgentEvent>>,
}

impl RecordingSink {
    pub fn events(&self) -> Vec<AgentEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl EventSink for RecordingSink {
    fn emit(&self, event: AgentEvent) {
        self.events.lock().unwrap().push(event);
    }
}

/// 저장하라는 요청을 버리는 저장기.
pub struct DiscardState;

impl StateSaver for DiscardState {
    fn save(&self, _state: &Value) {}
}

/// 저장하라는 요청을 순서대로 모아 두는 저장기.
#[derive(Default)]
pub struct SavedStates(pub Mutex<Vec<Value>>);

impl StateSaver for SavedStates {
    fn save(&self, state: &Value) {
        self.0.lock().unwrap().push(state.clone());
    }
}
