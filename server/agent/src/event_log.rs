//! 세션 이벤트 로그. 모든 이벤트에 순번을 붙여 보관하고, 구독자에게 실시간으로 보낸다.
//! 저장소를 붙이면 이벤트를 저장소에도 남긴다.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use domain::{
    event::{AgentEvent, EventSink, SessionEvent},
    ids::SessionId,
    session::SessionStore,
};
use tokio::sync::broadcast;

const LIVE_BUFFER: usize = 1024;

pub struct EventLog {
    events: Mutex<Vec<SessionEvent>>,
    live: broadcast::Sender<SessionEvent>,
    store: Option<(SessionId, Arc<dyn SessionStore>)>,
}

impl EventLog {
    pub fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            live: broadcast::channel(LIVE_BUFFER).0,
            store: None,
        }
    }

    /// 저장된 이벤트(`seq`가 1부터 빈틈없이 이어진다)에서 시작하고, 새 이벤트를 저장소에도 남긴다.
    pub fn persistent(
        id: SessionId,
        store: Arc<dyn SessionStore>,
        saved: Vec<SessionEvent>,
    ) -> Self {
        Self {
            events: Mutex::new(saved),
            live: broadcast::channel(LIVE_BUFFER).0,
            store: Some((id, store)),
        }
    }

    /// `after` 이후의 이벤트와, 그 다음부터 받을 실시간 수신기를 돌려준다.
    /// 둘 사이에 빠지는 이벤트가 없도록 같은 잠금 안에서 처리한다.
    pub fn subscribe(&self, after: u64) -> (Vec<SessionEvent>, broadcast::Receiver<SessionEvent>) {
        let events = self.lock();
        let receiver = self.live.subscribe();
        let start = usize::try_from(after)
            .unwrap_or(usize::MAX)
            .min(events.len());
        (events[start..].to_vec(), receiver)
    }

    /// 마지막 턴(마지막 `TurnStarted` 이후)에 모델이 쓴 글. 오류가 있었으면 오류 글.
    pub(crate) fn last_turn_text(&self) -> String {
        let events = self.lock();
        let start = events
            .iter()
            .rposition(|entry| matches!(entry.event, AgentEvent::TurnStarted))
            .map_or(0, |at| at + 1);
        let mut text = String::new();
        let mut error = None;
        for entry in &events[start..] {
            match &entry.event {
                AgentEvent::TextDelta { text: delta } => text.push_str(delta),
                AgentEvent::Error { message } => error = Some(message.clone()),
                _ => {}
            }
        }
        error.unwrap_or(text)
    }

    /// 마지막 이벤트의 기록 시각(Unix 밀리초). 이벤트가 없거나 시각이 없으면 `None`.
    pub fn last_at(&self) -> Option<u64> {
        self.lock().last().and_then(|entry| entry.at_ms)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<SessionEvent>> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for EventLog {
    fn default() -> Self {
        Self::new()
    }
}

impl EventSink for EventLog {
    fn emit(&self, event: AgentEvent) {
        let mut events = self.lock();
        let entry = SessionEvent {
            seq: events.len() as u64 + 1,
            at_ms: Some(now_ms()),
            event,
        };
        if let Some((id, store)) = &self.store {
            store.append_event(id, &entry);
        }
        events.push(entry.clone());
        // 구독자가 없으면 실패하지만, 로그에는 남았으므로 무시한다.
        let _ = self.live.send(entry);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscribe_returns_backlog_after_seq_and_live_events() {
        let log = EventLog::new();
        log.emit(AgentEvent::TurnStarted);
        log.emit(AgentEvent::TextDelta { text: "a".into() });

        let (backlog, mut live) = log.subscribe(1);
        assert_eq!(backlog.len(), 1);
        assert_eq!(backlog[0].seq, 2);

        log.emit(AgentEvent::TextDelta { text: "b".into() });
        assert_eq!(live.try_recv().unwrap().seq, 3);
    }
}
