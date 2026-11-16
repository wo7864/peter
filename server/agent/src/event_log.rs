//! 세션 이벤트 로그. 모든 이벤트에 순번을 붙여 보관하고, 구독자에게 실시간으로 보낸다.

use std::sync::{Mutex, MutexGuard, PoisonError};

use domain::event::{AgentEvent, EventSink, SessionEvent};
use tokio::sync::broadcast;

const LIVE_BUFFER: usize = 1024;

pub struct EventLog {
    events: Mutex<Vec<SessionEvent>>,
    live: broadcast::Sender<SessionEvent>,
}

impl EventLog {
    pub fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            live: broadcast::channel(LIVE_BUFFER).0,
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
            event,
        };
        events.push(entry.clone());
        // 구독자가 없으면 실패하지만, 로그에는 남았으므로 무시한다.
        let _ = self.live.send(entry);
    }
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
