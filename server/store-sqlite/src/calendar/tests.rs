//! 캘린더 테이블: 마이그레이션, 일정 CRUD·범위 조회, 되돌리기 기록, 알림, 설정.

use domain::{
    calendar::{
        AgentEditPolicy, Calendar, CalendarSettings, CalendarStore, Event, EventCreator, EventSpan,
        EventStatus, Reminder, UndoEntry, UndoRecord,
    },
    ids::{CalendarId, EventId, ReminderId, SessionId, UndoId},
    schedule::ScheduleStore,
};
use rusqlite::Connection;

use crate::SqliteStore;

fn event(id: &str, calendar: &str) -> Event {
    Event {
        id: EventId::new(id),
        calendar_id: CalendarId::new(calendar),
        remote_id: None,
        etag: None,
        remote_updated: None,
        title: format!("일정 {id}"),
        location: String::new(),
        notes: String::new(),
        start: "2026-12-03T15:00:00+09:00".into(),
        end: "2026-12-03T16:00:00+09:00".into(),
        time_zone: "Asia/Seoul".into(),
        all_day: false,
        recurrence: Vec::new(),
        recurring_event_id: None,
        original_start: None,
        status: EventStatus::Confirmed,
        reminders: Some(vec![30]),
        attendees: Vec::new(),
        html_link: None,
        created_by: EventCreator::Agent,
        origin_session_id: Some(SessionId::new("s1")),
        origin_note: None,
        created_at: 1,
        updated_at: 1,
        dirty: false,
        deleted: false,
    }
}

fn span(start_ms: i64, end_ms: i64) -> EventSpan {
    EventSpan { start_ms, end_ms }
}

fn store_with_local() -> SqliteStore {
    let store = SqliteStore::open_in_memory().unwrap();
    store.save_calendar(&Calendar::local()).unwrap();
    store
}

fn ids(events: Vec<Event>) -> Vec<String> {
    events
        .into_iter()
        .map(|event| event.id.to_string())
        .collect()
}

#[test]
fn upgrades_v3_database_with_calendar_tables() {
    let dir = std::env::temp_dir().join(format!(
        "store-sqlite-calendar-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("agent.db");
    {
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schedules (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, prompt TEXT NOT NULL,
                    interval_minutes INTEGER NOT NULL, daily_at INTEGER, enabled INTEGER NOT NULL,
                    created_at INTEGER NOT NULL, next_run_at INTEGER NOT NULL,
                    last_run_at INTEGER, last_session_id TEXT
                );
                INSERT INTO schedules VALUES ('g', 'reward', 'p', 60, NULL, 1, 1, 2, NULL, NULL);
                PRAGMA user_version = 3;",
            )
            .unwrap();
    }
    {
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.list_schedules().unwrap().len(), 1);
        store.save_calendar(&Calendar::local()).unwrap();
        store
            .save_event(&event("e", "local"), span(10, 20))
            .unwrap();
    }
    let store = SqliteStore::open(&path).unwrap();
    assert_eq!(store.list_calendars().unwrap(), [Calendar::local()]);
    assert!(store.get_event(&EventId::new("e")).unwrap().is_some());
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saves_queries_and_removes_events() {
    let store = store_with_local();
    let mut google = Calendar::local();
    google.id = CalendarId::new("g1");
    google.remote_id = Some("primary@example.com".into());
    google.sync_token = Some("token".into());
    store.save_calendar(&google).unwrap();
    assert_eq!(
        store.list_calendars().unwrap()[1].sync_token.as_deref(),
        Some("token")
    );

    store
        .save_event(&event("a", "local"), span(0, 100))
        .unwrap();
    let mut remote = event("b", "g1");
    remote.remote_id = Some("r1".into());
    remote.dirty = true;
    store.save_event(&remote, span(200, 300)).unwrap();
    let mut exception = event("c", "g1");
    exception.recurring_event_id = Some(EventId::new("b"));
    store.save_event(&exception, span(250, 260)).unwrap();

    assert_eq!(ids(store.events_between(50, 220).unwrap()), ["a", "b"]);
    assert!(store.events_between(100, 200).unwrap().is_empty());
    assert_eq!(
        store
            .find_remote_event(&CalendarId::new("g1"), "r1")
            .unwrap(),
        Some(remote.clone())
    );
    assert_eq!(
        ids(store.dirty_events(&CalendarId::new("g1")).unwrap()),
        ["b"]
    );
    assert_eq!(ids(store.exceptions(&EventId::new("b")).unwrap()), ["c"]);

    let mut tombstone = remote.clone();
    tombstone.deleted = true;
    store.save_event(&tombstone, span(200, 300)).unwrap();
    assert_eq!(ids(store.events_between(0, 1000).unwrap()), ["a", "c"]);
    assert_eq!(
        ids(store.dirty_events(&CalendarId::new("g1")).unwrap()),
        ["b"]
    );

    store.remove_event(&EventId::new("a")).unwrap();
    assert!(store.get_event(&EventId::new("a")).unwrap().is_none());

    // 캘린더를 다시 저장해도 일정은 남고, 캘린더를 지우면 그 일정도 지워진다.
    store.save_calendar(&google).unwrap();
    assert_eq!(
        store.calendar_events(&CalendarId::new("g1")).unwrap().len(),
        2
    );
    store.delete_calendar(&CalendarId::new("g1")).unwrap();
    assert!(
        store
            .calendar_events(&CalendarId::new("g1"))
            .unwrap()
            .is_empty()
    );
    store.log_overwritten(&remote, "conflict").unwrap();
}

#[test]
fn round_trips_undo_records_and_settings() {
    let store = store_with_local();
    let record = UndoRecord {
        id: UndoId::new("u1"),
        session_id: Some(SessionId::new("s1")),
        created_at: 5,
        entries: vec![
            UndoEntry {
                event_id: EventId::new("new"),
                before: None,
            },
            UndoEntry {
                event_id: EventId::new("old"),
                before: Some(event("old", "local")),
            },
        ],
    };
    store.save_undo(&record).unwrap();
    assert_eq!(store.get_undo(&UndoId::new("u1")).unwrap(), Some(record));
    store.delete_undo(&UndoId::new("u1")).unwrap();
    assert_eq!(store.get_undo(&UndoId::new("u1")).unwrap(), None);

    assert_eq!(store.load_settings().unwrap(), None);
    let settings = CalendarSettings {
        default_calendar: Some(CalendarId::new("local")),
        sync_minutes: 15,
        agent_edit: AgentEditPolicy::All,
    };
    store.save_settings(&settings).unwrap();
    assert_eq!(store.load_settings().unwrap(), Some(settings));
}

#[test]
fn reminders_are_recorded_once_and_tracked() {
    let store = store_with_local();
    let reminder = Reminder {
        id: ReminderId::new("r1"),
        instance_id: "e@2026-12-03T06:00:00Z".into(),
        calendar_id: CalendarId::new("local"),
        title: "치과".into(),
        location: String::new(),
        start: "2026-12-03T15:00:00+09:00".into(),
        all_day: false,
        time_zone: "Asia/Seoul".into(),
        minutes_before: 30,
        fire_at: 1_000,
        fired: true,
        delivered: false,
    };
    assert!(store.insert_reminder(&reminder).unwrap());
    let duplicate = Reminder {
        id: ReminderId::new("r2"),
        ..reminder.clone()
    };
    assert!(!store.insert_reminder(&duplicate).unwrap());
    assert_eq!(
        store.missed_reminders(0).unwrap(),
        std::slice::from_ref(&reminder)
    );
    assert!(store.missed_reminders(1_000).unwrap().is_empty());

    let snooze = Reminder {
        id: ReminderId::new("r3"),
        minutes_before: 0,
        fire_at: 2_000,
        fired: false,
        ..reminder.clone()
    };
    assert!(store.insert_reminder(&snooze).unwrap());
    assert!(store.due_reminders(1_999).unwrap().is_empty());
    assert_eq!(store.due_reminders(2_000).unwrap(), [snooze]);

    let delivered = Reminder {
        delivered: true,
        ..reminder
    };
    store.update_reminder(&delivered).unwrap();
    assert!(store.missed_reminders(0).unwrap().is_empty());
    assert_eq!(
        store.get_reminder(&ReminderId::new("r1")).unwrap(),
        Some(delivered)
    );
}

/// main의 v4(events.at까지 있는 DB)에서 열어도 캘린더 테이블이 생긴다.
#[test]
fn upgrades_v4_database_with_calendar_tables() {
    let dir = std::env::temp_dir().join(format!(
        "store-sqlite-calendar-v4-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("agent.db");
    {
        let store = SqliteStore::open(&path).unwrap();
        drop(store);
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "DROP TABLE calendar_events; DROP TABLE calendars; DROP TABLE calendar_undo;
                 DROP TABLE calendar_settings; DROP TABLE calendar_reminders; DROP TABLE calendar_event_log;
                 PRAGMA user_version = 4;",
            )
            .unwrap();
    }
    let store = SqliteStore::open(&path).unwrap();
    store.save_calendar(&Calendar::local()).unwrap();
    store
        .save_event(&event("e", "local"), span(10, 20))
        .unwrap();
    assert!(store.get_event(&EventId::new("e")).unwrap().is_some());
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}
