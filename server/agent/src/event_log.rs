//! 세션 이벤트 로그. 모든 이벤트에 순번을 붙여 보관하고, 구독자에게 실시간으로 보낸다.
//! 저장소를 붙이면 이벤트를 저장소에도 남긴다.

use domain::sys::now_millis;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use domain::{
    event::{AgentEvent, EventSink, SessionEvent},
    ids::SessionId,
    session::SessionStore,
};
use serde_json::Value;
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
    pub fn last_turn_text(&self) -> String {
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

    /// 지금 턴(마지막 `TurnStarted` 이후)에서 하는 일을 짧은 글로. 턴이 끝났으면 `None`.
    pub fn activity(&self) -> Option<String> {
        let events = self.lock();
        let start = events
            .iter()
            .rposition(|entry| matches!(entry.event, AgentEvent::TurnStarted))?;
        let turn = &events[start + 1..];
        if turn
            .iter()
            .any(|entry| matches!(entry.event, AgentEvent::TurnFinished { .. }))
        {
            return None;
        }
        let label = turn.iter().rev().find_map(|entry| match &entry.event {
            AgentEvent::ToolCallRunning { name, input, .. } => Some(tool_label(name, input)),
            AgentEvent::ToolCallStarted { name, .. } => Some(tool_label(name, &Value::Null)),
            AgentEvent::TextDelta { .. } => Some("답 쓰는 중".to_owned()),
            AgentEvent::ThinkingDelta { .. } => Some("생각하는 중".to_owned()),
            _ => None,
        });
        Some(label.unwrap_or_else(|| "시작하는 중".to_owned()))
    }

    /// 마지막 사용자 메시지 뒤에 띄운 결정 카드(`ask_user`)의 질문. 사용자가 답했으면 `None`.
    pub fn open_question(&self) -> Option<String> {
        self.open_decision().map(|(question, _)| question)
    }

    /// 답을 기다리는 결정 카드의 질문과 고를 답(label)들.
    pub fn open_decision(&self) -> Option<(String, Vec<String>)> {
        let events = self.lock();
        for entry in events.iter().rev() {
            match &entry.event {
                AgentEvent::UserMessage { .. } => return None,
                AgentEvent::ToolCallRunning { name, input, .. } if is_ask_user(name) => {
                    let question = input.get("question")?.as_str()?.trim();
                    if question.is_empty() {
                        return None;
                    }
                    let options = input
                        .get("options")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|option| option.as_str().or_else(|| option.get("label")?.as_str()))
                        .map(str::to_owned)
                        .collect();
                    return Some((question.to_owned(), options));
                }
                _ => {}
            }
        }
        None
    }

    /// 마지막 턴이 시작한 시각(Unix 밀리초).
    pub fn turn_started_at(&self) -> Option<u64> {
        self.lock()
            .iter()
            .rev()
            .find(|entry| matches!(entry.event, AgentEvent::TurnStarted))
            .and_then(|entry| entry.at_ms)
    }

    /// 마지막 답의 첫 줄(마크다운 머리 기호를 뺀). 답이 없으면 `None`.
    pub fn last_reply(&self) -> Option<String> {
        let events = self.lock();
        let mut parts = Vec::new();
        for entry in events.iter().rev() {
            match &entry.event {
                AgentEvent::TextDelta { text } => parts.push(text.as_str()),
                AgentEvent::UserMessage { .. } => break,
                _ if !parts.is_empty() => break,
                _ => {}
            }
        }
        let text: String = parts.into_iter().rev().collect();
        text.lines()
            .map(|line| {
                line.trim()
                    .trim_start_matches(['#', '>', '-', '*', ' '])
                    .trim()
            })
            .find(|line| !line.is_empty())
            .map(str::to_owned)
    }

    /// 현재 턴 종료 시각과 이유. 시작된 새 턴이나 메타데이터 변경을 완료로 세지 않는다.
    pub fn last_finish(&self) -> Option<(u64, domain::event::TurnEndReason)> {
        for entry in self.lock().iter().rev() {
            match &entry.event {
                AgentEvent::TurnFinished { reason } => return Some((entry.at_ms?, reason.clone())),
                AgentEvent::TurnStarted | AgentEvent::UserMessage { .. } => return None,
                _ => {}
            }
        }
        None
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
            at_ms: Some(now_millis()),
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

/// MCP로 붙으면 `mcp__peter__ask_user`처럼 앞이 붙는다.
fn is_ask_user(name: &str) -> bool {
    name == "ask_user" || name.ends_with("__ask_user")
}

/// 도구 호출을 사람이 읽을 한 줄로: 명령이면 명령, 파일이면 파일 이름.
fn tool_label(name: &str, input: &Value) -> String {
    let short = name.rsplit("__").next().unwrap_or(name);
    let text = |key: &str| input.get(key).and_then(Value::as_str).map(str::trim);
    if let Some(command) = text("command").filter(|command| !command.is_empty()) {
        let line = command.lines().next().unwrap_or(command);
        return clip(line, 60);
    }
    for key in ["file_path", "path", "notebook_path"] {
        if let Some(path) = text(key).filter(|path| !path.is_empty()) {
            let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
            return format!("{short} · {file}");
        }
    }
    if let Some(pattern) = text("pattern")
        .or_else(|| text("query"))
        .filter(|it| !it.is_empty())
    {
        return format!("{short} · {}", clip(pattern, 40));
    }
    short.to_owned()
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_finish_requires_a_completed_turn_boundary() {
        use domain::event::TurnEndReason;
        let log = EventLog::new();
        log.emit(AgentEvent::TurnStarted);
        assert!(log.last_finish().is_none());
        log.emit(AgentEvent::TurnFinished { reason: TurnEndReason::Error });
        let result = log.last_finish();
        assert!(matches!(result, Some((_, TurnEndReason::Error))));
        log.emit(AgentEvent::Error { message: "late".into() });
        assert_eq!(log.last_finish(), result);
        log.emit(AgentEvent::TurnStarted);
        assert!(log.last_finish().is_none());
    }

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

    fn running(log: &EventLog, name: &str, input: serde_json::Value) {
        log.emit(AgentEvent::ToolCallRunning {
            id: domain::ids::ToolCallId::new("t"),
            name: name.into(),
            input,
        });
    }

    #[test]
    fn activity_names_the_running_tool_until_the_turn_ends() {
        let log = EventLog::new();
        assert_eq!(log.activity(), None);
        log.emit(AgentEvent::TurnStarted);
        assert_eq!(log.activity().as_deref(), Some("시작하는 중"));
        running(
            &log,
            "Bash",
            serde_json::json!({ "command": "cargo test -p agent\necho done" }),
        );
        assert_eq!(log.activity().as_deref(), Some("cargo test -p agent"));
        running(
            &log,
            "Edit",
            serde_json::json!({ "file_path": r"C:\repo\src\reminders.rs" }),
        );
        assert_eq!(log.activity().as_deref(), Some("Edit · reminders.rs"));
        log.emit(AgentEvent::TurnFinished {
            reason: domain::event::TurnEndReason::Completed,
        });
        assert_eq!(log.activity(), None);
    }

    #[test]
    fn an_open_question_lasts_until_the_user_answers() {
        let log = EventLog::new();
        log.emit(AgentEvent::UserMessage {
            voice_ms: None,
            text: "go".into(),
            queued: false,
            from: None,
            attachments: Vec::new(),
        });
        running(
            &log,
            "mcp__peter__ask_user",
            serde_json::json!({ "question": "병합할까요?", "options": [] }),
        );
        assert_eq!(log.open_question().as_deref(), Some("병합할까요?"));
        running(
            &log,
            "mcp__peter__ask_user",
            serde_json::json!({ "question": "어느 쪽?", "options": [{ "label": "가" }, "나"] }),
        );
        assert_eq!(
            log.open_decision(),
            Some(("어느 쪽?".to_owned(), vec!["가".to_owned(), "나".to_owned()]))
        );
        log.emit(AgentEvent::UserMessage {
            voice_ms: None,
            text: "[결정] 병합".into(),
            queued: false,
            from: None,
            attachments: Vec::new(),
        });
        assert_eq!(log.open_question(), None);
    }

    #[test]
    fn last_reply_is_the_first_line_of_the_last_answer() {
        let log = EventLog::new();
        assert_eq!(log.last_reply(), None);
        log.emit(AgentEvent::UserMessage {
            voice_ms: None,
            text: "hi".into(),
            queued: false,
            from: None,
            attachments: Vec::new(),
        });
        log.emit(AgentEvent::TextDelta {
            text: "먼저 볼게요".into(),
        });
        running(&log, "Bash", serde_json::json!({ "command": "ls" }));
        log.emit(AgentEvent::TextDelta {
            text: "
## 정리"
                .into(),
        });
        log.emit(AgentEvent::TextDelta {
            text: "했어요
자세히는"
                .into(),
        });
        assert_eq!(log.last_reply().as_deref(), Some("정리했어요"));
        log.emit(AgentEvent::UserMessage {
            voice_ms: None,
            text: "또".into(),
            queued: false,
            from: None,
            attachments: Vec::new(),
        });
        assert_eq!(log.last_reply(), None);
    }
}
