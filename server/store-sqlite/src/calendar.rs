//! CalendarStore 어댑터. 일정은 조회용 열(범위, 원격 ID 등)과 전체 JSON을 함께 저장한다.

use domain::{
    calendar::{
        Calendar, CalendarSettings, CalendarStore, Event, EventSpan, Reminder, UndoEntry,
        UndoRecord,
    },
    ids::{CalendarId, EventId, ReminderId, SessionId, UndoId},
    session::StoreError,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::{SqliteStore, to_i64, to_u64};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS calendars (
    id TEXT PRIMARY KEY,
    remote_id TEXT,
    sync_token TEXT,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS calendar_events (
    id TEXT PRIMARY KEY,
    calendar_id TEXT NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
    remote_id TEXT,
    master_id TEXT,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    dirty INTEGER NOT NULL,
    deleted INTEGER NOT NULL,
    data TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS calendar_events_range ON calendar_events (start_ms, end_ms);
CREATE INDEX IF NOT EXISTS calendar_events_remote ON calendar_events (calendar_id, remote_id);
CREATE INDEX IF NOT EXISTS calendar_events_master ON calendar_events (master_id);
CREATE TABLE IF NOT EXISTS calendar_undo (
    undo_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_id TEXT NOT NULL,
    before TEXT,
    session_id TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (undo_id, seq)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS calendar_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS calendar_reminders (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL,
    minutes_before INTEGER NOT NULL,
    fire_at INTEGER NOT NULL,
    fired INTEGER NOT NULL,
    delivered INTEGER NOT NULL,
    data TEXT NOT NULL,
    UNIQUE (instance_id, minutes_before, fire_at)
);
CREATE TABLE IF NOT EXISTS calendar_event_log (
    event_id TEXT NOT NULL,
    at INTEGER NOT NULL,
    reason TEXT NOT NULL,
    data TEXT NOT NULL
);
";

const EVENT_COLUMNS: &str = "data";

fn to_json<T: Serialize>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
}

fn from_json<T: DeserializeOwned>(text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, error.into())
    })
}

fn read_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    from_json(&row.get::<_, String>(0)?)
}

fn query_events(
    connection: &Connection,
    filter: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<Event>> {
    let mut query = connection.prepare(&format!(
        "SELECT {EVENT_COLUMNS} FROM calendar_events WHERE {filter} ORDER BY start_ms, rowid"
    ))?;
    query.query_map(params, read_event)?.collect()
}

fn read_calendar(row: &rusqlite::Row<'_>) -> rusqlite::Result<Calendar> {
    let mut calendar: Calendar = from_json(&row.get::<_, String>(0)?)?;
    calendar.sync_token = row.get(1)?;
    Ok(calendar)
}

fn read_reminder(row: &rusqlite::Row<'_>) -> rusqlite::Result<Reminder> {
    let mut reminder: Reminder = from_json(&row.get::<_, String>(0)?)?;
    reminder.fired = row.get(1)?;
    reminder.delivered = row.get(2)?;
    Ok(reminder)
}

const REMINDER_COLUMNS: &str = "data, fired, delivered";

impl CalendarStore for SqliteStore {
    fn list_calendars(&self) -> Result<Vec<Calendar>, StoreError> {
        self.call(|connection| {
            let mut query =
                connection.prepare("SELECT data, sync_token FROM calendars ORDER BY rowid")?;
            query.query_map([], read_calendar)?.collect()
        })
    }

    fn save_calendar(&self, calendar: &Calendar) -> Result<(), StoreError> {
        let calendar = calendar.clone();
        self.call(move |connection| {
            let data = to_json(&calendar)?;
            // REPLACE는 행을 지우고 다시 넣어 일정이 함께 지워지므로 UPSERT로 쓴다.
            connection.execute(
                "INSERT INTO calendars (id, remote_id, sync_token, data) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (id) DO UPDATE SET remote_id = ?2, sync_token = ?3, data = ?4",
                params![
                    calendar.id.as_str(),
                    calendar.remote_id,
                    calendar.sync_token,
                    data
                ],
            )?;
            Ok(())
        })
    }

    fn delete_calendar(&self, id: &CalendarId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection.execute("DELETE FROM calendars WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    fn get_event(&self, id: &EventId) -> Result<Option<Event>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    &format!("SELECT {EVENT_COLUMNS} FROM calendar_events WHERE id = ?1"),
                    [id],
                    read_event,
                )
                .optional()
        })
    }

    fn find_remote_event(
        &self,
        calendar: &CalendarId,
        remote_id: &str,
    ) -> Result<Option<Event>, StoreError> {
        let (calendar, remote_id) = (calendar.as_str().to_owned(), remote_id.to_owned());
        self.call(move |connection| {
            connection
                .query_row(
                    &format!(
                        "SELECT {EVENT_COLUMNS} FROM calendar_events WHERE calendar_id = ?1 AND remote_id = ?2"
                    ),
                    params![calendar, remote_id],
                    read_event,
                )
                .optional()
        })
    }

    fn events_between(&self, from_ms: i64, to_ms: i64) -> Result<Vec<Event>, StoreError> {
        self.call(move |connection| {
            query_events(
                connection,
                "deleted = 0 AND start_ms < ?2 AND end_ms > ?1",
                params![from_ms, to_ms],
            )
        })
    }

    fn exceptions(&self, master: &EventId) -> Result<Vec<Event>, StoreError> {
        let master = master.as_str().to_owned();
        self.call(move |connection| {
            query_events(connection, "deleted = 0 AND master_id = ?1", [master])
        })
    }

    fn calendar_events(&self, calendar: &CalendarId) -> Result<Vec<Event>, StoreError> {
        let calendar = calendar.as_str().to_owned();
        self.call(move |connection| query_events(connection, "calendar_id = ?1", [calendar]))
    }

    fn dirty_events(&self, calendar: &CalendarId) -> Result<Vec<Event>, StoreError> {
        let calendar = calendar.as_str().to_owned();
        self.call(move |connection| {
            query_events(connection, "calendar_id = ?1 AND dirty = 1", [calendar])
        })
    }

    fn save_event(&self, event: &Event, span: EventSpan) -> Result<(), StoreError> {
        let event = event.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT OR REPLACE INTO calendar_events
                 (id, calendar_id, remote_id, master_id, start_ms, end_ms, dirty, deleted, data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    event.id.as_str(),
                    event.calendar_id.as_str(),
                    event.remote_id,
                    event.recurring_event_id.as_ref().map(EventId::as_str),
                    span.start_ms,
                    span.end_ms,
                    event.dirty,
                    event.deleted,
                    to_json(&event)?,
                ],
            )?;
            Ok(())
        })
    }

    fn remove_event(&self, id: &EventId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection.execute("DELETE FROM calendar_events WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    fn log_overwritten(&self, event: &Event, reason: &str) -> Result<(), StoreError> {
        let (event, reason) = (event.clone(), reason.to_owned());
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO calendar_event_log (event_id, at, reason, data) VALUES (?1, ?2, ?3, ?4)",
                params![
                    event.id.as_str(),
                    to_i64(crate::now_millis()),
                    reason,
                    to_json(&event)?
                ],
            )?;
            Ok(())
        })
    }

    fn save_undo(&self, record: &UndoRecord) -> Result<(), StoreError> {
        let record = record.clone();
        self.call(move |connection| {
            let tx = connection.transaction()?;
            tx.execute(
                "DELETE FROM calendar_undo WHERE undo_id = ?1",
                [record.id.as_str()],
            )?;
            for (seq, entry) in record.entries.iter().enumerate() {
                let before = entry.before.as_ref().map(to_json).transpose()?;
                tx.execute(
                    "INSERT INTO calendar_undo (undo_id, seq, event_id, before, session_id, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        record.id.as_str(),
                        i64::try_from(seq).unwrap_or(i64::MAX),
                        entry.event_id.as_str(),
                        before,
                        record.session_id.as_ref().map(SessionId::as_str),
                        to_i64(record.created_at),
                    ],
                )?;
            }
            tx.commit()
        })
    }

    fn get_undo(&self, id: &UndoId) -> Result<Option<UndoRecord>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            let mut query = connection.prepare(
                "SELECT event_id, before, session_id, created_at FROM calendar_undo WHERE undo_id = ?1 ORDER BY seq",
            )?;
            let rows = query
                .query_map([&id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let Some((_, _, session, created_at)) = rows.first().cloned() else {
                return Ok(None);
            };
            let entries = rows
                .into_iter()
                .map(|(event_id, before, _, _)| {
                    Ok(UndoEntry {
                        event_id: EventId::new(event_id),
                        before: before.as_deref().map(from_json).transpose()?,
                    })
                })
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Some(UndoRecord {
                id: UndoId::new(id.clone()),
                session_id: session.map(SessionId::new),
                created_at: to_u64(created_at),
                entries,
            }))
        })
    }

    fn delete_undo(&self, id: &UndoId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection.execute("DELETE FROM calendar_undo WHERE undo_id = ?1", [id])?;
            Ok(())
        })
    }

    fn load_settings(&self) -> Result<Option<CalendarSettings>, StoreError> {
        self.call(|connection| {
            connection
                .query_row(
                    "SELECT data FROM calendar_settings WHERE id = 1",
                    [],
                    |row| from_json(&row.get::<_, String>(0)?),
                )
                .optional()
        })
    }

    fn save_settings(&self, settings: &CalendarSettings) -> Result<(), StoreError> {
        let settings = settings.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT OR REPLACE INTO calendar_settings (id, data) VALUES (1, ?1)",
                [to_json(&settings)?],
            )?;
            Ok(())
        })
    }

    fn insert_reminder(&self, reminder: &Reminder) -> Result<bool, StoreError> {
        let reminder = reminder.clone();
        self.call(move |connection| {
            let inserted = connection.execute(
                "INSERT OR IGNORE INTO calendar_reminders
                 (id, instance_id, minutes_before, fire_at, fired, delivered, data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    reminder.id.as_str(),
                    reminder.instance_id,
                    reminder.minutes_before,
                    to_i64(reminder.fire_at),
                    reminder.fired,
                    reminder.delivered,
                    to_json(&reminder)?,
                ],
            )?;
            Ok(inserted > 0)
        })
    }

    fn update_reminder(&self, reminder: &Reminder) -> Result<(), StoreError> {
        let reminder = reminder.clone();
        self.call(move |connection| {
            connection.execute(
                "UPDATE calendar_reminders SET fired = ?2, delivered = ?3, data = ?4 WHERE id = ?1",
                params![
                    reminder.id.as_str(),
                    reminder.fired,
                    reminder.delivered,
                    to_json(&reminder)?
                ],
            )?;
            Ok(())
        })
    }

    fn get_reminder(&self, id: &ReminderId) -> Result<Option<Reminder>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    &format!("SELECT {REMINDER_COLUMNS} FROM calendar_reminders WHERE id = ?1"),
                    [id],
                    read_reminder,
                )
                .optional()
        })
    }

    fn due_reminders(&self, now: u64) -> Result<Vec<Reminder>, StoreError> {
        self.call(move |connection| {
            let mut query = connection.prepare(&format!(
                "SELECT {REMINDER_COLUMNS} FROM calendar_reminders WHERE fired = 0 AND fire_at <= ?1 ORDER BY fire_at"
            ))?;
            query.query_map([to_i64(now)], read_reminder)?.collect()
        })
    }

    fn missed_reminders(&self, since: u64) -> Result<Vec<Reminder>, StoreError> {
        self.call(move |connection| {
            let mut query = connection.prepare(&format!(
                "SELECT {REMINDER_COLUMNS} FROM calendar_reminders
                 WHERE fired = 1 AND delivered = 0 AND fire_at > ?1 ORDER BY fire_at"
            ))?;
            query.query_map([to_i64(since)], read_reminder)?.collect()
        })
    }
}

#[cfg(test)]
mod tests;
