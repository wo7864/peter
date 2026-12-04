//! 에이전트 작업 되돌리기. 작업마다 바꾸기 전 일정을 기록해 두고, 되돌릴 때 그 상태로 다시 쓴다.
//! Google 일정은 `dirty`로 표시해 동기화가 원격에도 반영한다.

use domain::{
    calendar::{EventChange, UndoEntry, UndoRecord},
    ids::UndoId,
};

use super::{Actor, CalendarError, CalendarService, Result, edit::touch, new_id, now_millis};

impl CalendarService {
    /// 에이전트 작업이면 되돌리기 기록을 남기고 그 ID를 돌려준다.
    pub(super) fn record_undo(
        &self,
        actor: Actor<'_>,
        entries: Vec<UndoEntry>,
    ) -> Result<Option<UndoId>> {
        let Actor::Agent { session } = actor else {
            return Ok(None);
        };
        let record = UndoRecord {
            id: UndoId::new(new_id()),
            session_id: session.cloned(),
            created_at: now_millis(),
            entries,
        };
        self.store.save_undo(&record)?;
        Ok(Some(record.id))
    }

    /// 기록한 작업을 원상 복구한다. 한 번만 할 수 있다.
    pub fn undo(&self, id: &UndoId) -> Result<EventChange> {
        let record = self.store.get_undo(id)?.ok_or_else(|| {
            CalendarError::NotFound(
                "nothing to undo (it was already undone or never recorded)".into(),
            )
        })?;
        let calendars = self.calendar_map()?;
        let mut shown = Vec::new();
        for entry in record.entries.iter().rev() {
            let current = self.store.get_event(&entry.event_id)?;
            match &entry.before {
                None => {
                    if let Some(current) = current
                        && let Some(calendar) = calendars.get(&current.calendar_id)
                    {
                        self.remove(&current, calendar)?;
                    }
                }
                Some(before) => {
                    let Some(calendar) = calendars.get(&before.calendar_id) else {
                        continue;
                    };
                    let mut restored = before.clone();
                    match &current {
                        // 원격 상태는 지금 것을 따른다(그새 동기화되었을 수 있다).
                        Some(current) => {
                            restored.remote_id = current.remote_id.clone();
                            restored.etag = current.etag.clone();
                            restored.remote_updated = current.remote_updated;
                            restored.html_link = current.html_link.clone();
                        }
                        // 원격에서도 지워졌으면 새로 넣는다.
                        None => {
                            restored.remote_id = None;
                            restored.etag = None;
                            restored.remote_updated = None;
                            restored.html_link = None;
                        }
                    }
                    restored.deleted = false;
                    touch(&mut restored, calendar);
                    self.save(&restored)?;
                    if restored.recurring_event_id.is_none() {
                        shown.push(self.primary_id(&restored));
                    }
                }
            }
        }
        self.store.delete_undo(id)?;
        self.changed();
        Ok(EventChange {
            events: shown
                .iter()
                .filter_map(|id| self.view_by_id(id).ok())
                .collect(),
            undo_id: None,
        })
    }
}
