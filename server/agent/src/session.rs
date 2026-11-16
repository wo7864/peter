//! 세션: 대화 이력을 가진 액터. 사용자 메시지를 받아 턴을 실행하고, 이벤트를 로그에 남긴다.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use domain::{
    event::{AgentEvent, EventSink},
    ids::SessionId,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{
    conversation::{Conversation, ConversationFactory, TurnContext},
    event_log::EventLog,
    turn::Inbox,
};

pub struct Session {
    id: SessionId,
    log: Arc<EventLog>,
    inbox: mpsc::UnboundedSender<String>,
    cancel: Arc<Mutex<CancellationToken>>,
    running: Arc<AtomicBool>,
}

impl Session {
    fn spawn(id: SessionId, conversation: Box<dyn Conversation>) -> Self {
        let (inbox, receiver) = mpsc::unbounded_channel();
        let session = Self {
            id,
            log: Arc::new(EventLog::new()),
            inbox,
            cancel: Arc::new(Mutex::new(CancellationToken::new())),
            running: Arc::new(AtomicBool::new(false)),
        };
        tokio::spawn(run_actor(
            conversation,
            Arc::clone(&session.log),
            receiver,
            Arc::clone(&session.cancel),
            Arc::clone(&session.running),
        ));
        session
    }

    pub fn id(&self) -> &SessionId {
        &self.id
    }

    pub fn log(&self) -> &EventLog {
        &self.log
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// 사용자 메시지를 보낸다. 턴이 진행 중이면 다음 모델 요청에 함께 들어간다.
    pub fn send(&self, text: String) {
        self.log.emit(AgentEvent::UserMessage {
            text: text.clone(),
            queued: self.is_running(),
        });
        // 수신 쪽 액터는 세션이 살아 있는 동안 종료되지 않는다.
        let _ = self.inbox.send(text);
    }

    /// 진행 중인 턴을 중단한다. 진행 중이 아니면 아무 일도 하지 않는다.
    pub fn cancel(&self) {
        lock(&self.cancel).cancel();
    }
}

async fn run_actor(
    mut conversation: Box<dyn Conversation>,
    log: Arc<EventLog>,
    mut inbox: mpsc::UnboundedReceiver<String>,
    cancel_slot: Arc<Mutex<CancellationToken>>,
    running: Arc<AtomicBool>,
) {
    while let Some(first) = inbox.recv().await {
        let mut texts = vec![first];
        texts.extend(inbox.drain());

        let cancel = CancellationToken::new();
        *lock(&cancel_slot) = cancel.clone();
        running.store(true, Ordering::SeqCst);

        let context = TurnContext {
            inbox: &mut inbox,
            sink: log.as_ref(),
            cancel: &cancel,
        };
        let reason = conversation.run_turn(texts, context).await;
        tracing::debug!(?reason, "turn finished");

        running.store(false, Ordering::SeqCst);
    }
}

impl Inbox for mpsc::UnboundedReceiver<String> {
    fn drain(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.try_recv().ok()).collect()
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub running: bool,
}

/// 세션 생성·조회. 지금은 메모리에만 보관한다.
pub struct SessionManager {
    factory: Box<dyn ConversationFactory>,
    sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    order: Mutex<Vec<SessionId>>,
}

impl SessionManager {
    pub fn new(factory: impl ConversationFactory + 'static) -> Self {
        Self {
            factory: Box::new(factory),
            sessions: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
        }
    }

    pub fn create(&self) -> Arc<Session> {
        let id = SessionId::new(uuid::Uuid::new_v4().to_string());
        let session = Arc::new(Session::spawn(id.clone(), self.factory.create()));
        lock(&self.sessions).insert(id.clone(), Arc::clone(&session));
        lock(&self.order).push(id);
        session
    }

    pub fn get(&self, id: &SessionId) -> Option<Arc<Session>> {
        lock(&self.sessions).get(id).cloned()
    }

    /// 최근에 만든 세션이 먼저 온다.
    pub fn list(&self) -> Vec<SessionSummary> {
        let sessions = lock(&self.sessions);
        lock(&self.order)
            .iter()
            .rev()
            .filter_map(|id| sessions.get(id))
            .map(|session| SessionSummary {
                id: session.id.clone(),
                running: session.is_running(),
            })
            .collect()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use domain::event::{SessionEvent, TurnEndReason};

    use super::*;
    use crate::{
        conversation::AgentRuntime,
        registry::ToolRegistry,
        testing::{MockProvider, text_response},
        turn::AgentConfig,
    };

    fn manager(provider: MockProvider) -> SessionManager {
        SessionManager::new(AgentRuntime {
            provider: Arc::new(provider),
            tools: ToolRegistry::new(),
            config: AgentConfig {
                system_prompt: "test".into(),
                max_iterations: 5,
            },
        })
    }

    async fn wait_for_turn_end(session: &Session) -> Vec<SessionEvent> {
        for _ in 0..100 {
            let (events, _) = session.log().subscribe(0);
            if events
                .iter()
                .any(|e| matches!(e.event, AgentEvent::TurnFinished { .. }))
            {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("turn did not finish");
    }

    #[tokio::test]
    async fn send_runs_a_turn_and_logs_numbered_events() {
        let provider = MockProvider::new(vec![text_response("hello")]);
        let manager = manager(provider);
        let session = manager.create();

        session.send("hi".into());
        let events = wait_for_turn_end(&session).await;

        let seqs: Vec<u64> = events.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, (1..=events.len() as u64).collect::<Vec<_>>());
        assert!(matches!(
            events[0].event,
            AgentEvent::UserMessage { queued: false, .. }
        ));
        assert!(matches!(
            events.last().unwrap().event,
            AgentEvent::TurnFinished {
                reason: TurnEndReason::Completed
            }
        ));
        assert_eq!(manager.list().len(), 1);
    }
}
