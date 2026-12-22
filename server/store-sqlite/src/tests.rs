//! 임시 파일 DB로 저장 → 다시 열기 왕복을 확인한다.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use domain::event::{AgentEvent, TurnEndReason};
use serde_json::json;

use super::*;

/// 테스트가 끝나면 DB 파일(WAL 포함)을 지운다.
struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!(
            "store-sqlite-test-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        Self(std::env::temp_dir().join(name).join("agent.db"))
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn meta(id: &str, created_at: u64) -> SessionMeta {
    SessionMeta {
        id: SessionId::new(id),
        created_at,
        title: None,
        backend: "codex".into(),
        model: "gpt-6.1-terra".into(),
        work_dir: None,
        repo: None,
        branch: None,
    }
}

fn event(seq: u64, event: AgentEvent) -> SessionEvent {
    SessionEvent {
        seq,
        at_ms: Some(1_000 + seq),
        event,
    }
}

#[test]
fn round_trips_sessions_events_and_state_across_reopen() {
    let db = TempDb::new();
    let a = SessionId::new("a");
    let events = vec![
        event(
            1,
            AgentEvent::UserMessage {
                voice_ms: None,
                text: "hi".into(),
                queued: false,
                from: None,
                attachments: Vec::new(),
            },
        ),
        event(2, AgentEvent::TurnStarted),
        event(3, AgentEvent::TextDelta { text: "he".into() }),
        event(4, AgentEvent::TextDelta { text: "llo".into() }),
        event(
            5,
            AgentEvent::TurnFinished {
                reason: TurnEndReason::Completed,
            },
        ),
    ];
    {
        let store = SqliteStore::open(&db.0).unwrap();
        store.create(&meta("a", 10)).unwrap();
        store.create(&meta("b", 20)).unwrap();
        for e in &events {
            store.append_event(&a, e);
        }
        store.set_title(&a, "hi").unwrap();
        store.save_state(&a, &json!({ "thread_id": "th" })).unwrap();
        store.flush();
    }

    let store = SqliteStore::open(&db.0).unwrap();
    let list = store.list().unwrap();
    assert_eq!(
        list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert_eq!(list[1].title.as_deref(), Some("hi"));
    assert_eq!(list[1].created_at, 10);
    assert_eq!(store.events(&a).unwrap(), events);
    assert_eq!(
        store.load_state(&a).unwrap(),
        Some(json!({ "thread_id": "th" }))
    );
    assert_eq!(store.load_state(&SessionId::new("b")).unwrap(), None);
}

#[test]
fn reads_see_events_appended_just_before() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = SessionId::new("s");
    store.create(&meta("s", 1)).unwrap();
    store.append_event(&id, &event(1, AgentEvent::TurnStarted));
    assert_eq!(store.events(&id).unwrap().len(), 1);
}

#[test]
fn delete_removes_session_and_its_events() {
    let store = SqliteStore::open_in_memory().unwrap();
    let id = SessionId::new("s");
    store.create(&meta("s", 1)).unwrap();
    store.append_event(&id, &event(1, AgentEvent::TurnStarted));
    store.delete(&id).unwrap();

    assert_eq!(store.get(&id).unwrap(), None);
    assert!(store.events(&id).unwrap().is_empty());
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn saves_updates_and_deletes_schedules() {
    let store = SqliteStore::open_in_memory().unwrap();
    let mut schedule = Schedule {
        id: ScheduleId::new("g"),
        name: "보상 수령".into(),
        prompt: "게임 열고 보상 받기".into(),
        interval_minutes: 240,
        daily_at: Some(540),
        enabled: true,
        created_at: 1,
        next_run_at: 2,
        last_run_at: None,
        last_session_id: None,
    };
    store.save_schedule(&schedule).unwrap();
    schedule.last_run_at = Some(3);
    schedule.last_session_id = Some(SessionId::new("s"));
    store.save_schedule(&schedule).unwrap();

    assert_eq!(store.list_schedules().unwrap(), [schedule.clone()]);
    assert_eq!(
        store.get_schedule(&schedule.id).unwrap(),
        Some(schedule.clone())
    );
    assert!(store.delete_schedule(&schedule.id).unwrap());
    assert!(!store.delete_schedule(&schedule.id).unwrap());
    assert!(store.list_schedules().unwrap().is_empty());
}

#[test]
fn upgrades_v2_events_without_timestamps() {
    let db = TempDb::new();
    std::fs::create_dir_all(db.0.parent().unwrap()).unwrap();
    {
        let connection = Connection::open(&db.0).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, created_at INTEGER NOT NULL, title TEXT, backend TEXT NOT NULL, model TEXT NOT NULL, state TEXT);
                 CREATE TABLE events (session_id TEXT NOT NULL, seq INTEGER NOT NULL, event TEXT NOT NULL, PRIMARY KEY (session_id, seq)) WITHOUT ROWID;
                 INSERT INTO sessions VALUES ('a', 1, NULL, 'codex', 'm', NULL);
                 INSERT INTO events VALUES ('a', 1, '{\"type\":\"turn_started\"}');
                 PRAGMA user_version = 2;",
            )
            .unwrap();
    }

    let store = SqliteStore::open(&db.0).unwrap();
    let a = SessionId::new("a");
    store.append_event(&a, &event(2, AgentEvent::TurnStarted));
    store.flush();
    let events = store.events(&a).unwrap();
    assert_eq!(events[0].at_ms, None);
    assert_eq!(events[1].at_ms, Some(1_002));
}

#[test]
fn upgrades_v2_schedules_with_daily_at() {
    let db = TempDb::new();
    std::fs::create_dir_all(db.0.parent().unwrap()).unwrap();
    {
        let connection = Connection::open(&db.0).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE schedules (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, prompt TEXT NOT NULL,
                    interval_minutes INTEGER NOT NULL, enabled INTEGER NOT NULL,
                    created_at INTEGER NOT NULL, next_run_at INTEGER NOT NULL,
                    last_run_at INTEGER, last_session_id TEXT
                );
                INSERT INTO schedules VALUES ('g', '보상', 'p', 60, 1, 1, 2, NULL, NULL);
                PRAGMA user_version = 2;",
            )
            .unwrap();
    }

    let store = SqliteStore::open(&db.0).unwrap();
    let mut schedule = store.get_schedule(&ScheduleId::new("g")).unwrap().unwrap();
    assert_eq!(schedule.daily_at, None);
    schedule.daily_at = Some(540);
    store.save_schedule(&schedule).unwrap();
    assert_eq!(store.list_schedules().unwrap(), [schedule]);
}

/// 게임존 쪽 v3 DB(schedules.daily_at만 있고 events.at은 없음)도 v4로 올린다. 실제 DB가 이 모양이다.
#[test]
fn upgrades_v3_with_daily_at_but_no_event_timestamps() {
    let db = TempDb::new();
    std::fs::create_dir_all(db.0.parent().unwrap()).unwrap();
    {
        let connection = Connection::open(&db.0).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, created_at INTEGER NOT NULL, title TEXT, backend TEXT NOT NULL, model TEXT NOT NULL, state TEXT);
                 CREATE TABLE events (session_id TEXT NOT NULL, seq INTEGER NOT NULL, event TEXT NOT NULL, PRIMARY KEY (session_id, seq)) WITHOUT ROWID;
                 CREATE TABLE schedules (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, prompt TEXT NOT NULL,
                    interval_minutes INTEGER NOT NULL, daily_at INTEGER, enabled INTEGER NOT NULL,
                    created_at INTEGER NOT NULL, next_run_at INTEGER NOT NULL,
                    last_run_at INTEGER, last_session_id TEXT
                 );
                 INSERT INTO sessions VALUES ('a', 1, NULL, 'codex', 'm', NULL);
                 INSERT INTO schedules VALUES ('g', '보상', 'p', 60, 540, 1, 1, 2, NULL, NULL);
                 PRAGMA user_version = 3;",
            )
            .unwrap();
    }

    let store = SqliteStore::open(&db.0).unwrap();
    let a = SessionId::new("a");
    store.append_event(&a, &event(1, AgentEvent::TurnStarted));
    store.flush();
    assert_eq!(store.events(&a).unwrap()[0].at_ms, Some(1_001));
    let schedule = store.get_schedule(&ScheduleId::new("g")).unwrap().unwrap();
    assert_eq!(schedule.daily_at, Some(540));
}

#[test]
fn projects_keep_folders_in_order() {
    use domain::project::{Project, ProjectStore};
    let store = SqliteStore::open_in_memory().unwrap();
    let mut project = Project {
        id: domain::ids::ProjectId::new("p"),
        name: "peter".into(),
        folders: vec!["C:/a".into(), "C:/b".into()],
        instructions: String::new(),
        memory: String::new(),
        coordinator: None,
        is_default: false,
        is_chief: false,
        icon: Some("rocket".into()),
        color: Some("#ff6b3d".into()),
        created_at: 1,
    };
    store.create_project(&project).unwrap();
    assert_eq!(
        store.get_project(&project.id).unwrap().unwrap().folders,
        ["C:/a", "C:/b"]
    );
    project.folders = vec!["C:/b".into()];
    project.is_default = true;
    store.update_project(&project).unwrap();
    let listed = store.list_projects().unwrap();
    assert_eq!(listed[0].folders, ["C:/b"]);
    assert!(listed[0].is_default);
    assert_eq!(listed[0].icon.as_deref(), Some("rocket"));
    assert_eq!(listed[0].color.as_deref(), Some("#ff6b3d"));
}

#[test]
fn upgrades_a_single_project_folder_to_a_folder_list() {
    use domain::project::ProjectStore;
    let db = TempDb::new();
    std::fs::create_dir_all(db.0.parent().unwrap()).unwrap();
    {
        let connection = Connection::open(&db.0).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE projects (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, work_dir TEXT,
                    instructions TEXT NOT NULL, memory TEXT NOT NULL, coordinator TEXT,
                    created_at INTEGER NOT NULL
                 );
                 INSERT INTO projects VALUES ('p', 'peter', 'C:/repo', '', '', NULL, 1);
                 INSERT INTO projects VALUES ('q', 'notes', NULL, '', '', NULL, 2);
                 PRAGMA user_version = 10;",
            )
            .unwrap();
    }
    let store = SqliteStore::open(&db.0).unwrap();
    let projects = store.list_projects().unwrap();
    let folders = |id: &str| {
        projects
            .iter()
            .find(|project| project.id.as_str() == id)
            .unwrap()
            .folders
            .clone()
    };
    assert_eq!(folders("p"), ["C:/repo"]);
    assert!(folders("q").is_empty());
}

#[test]
fn lists_artifact_versions_newest_first_without_content() {
    use domain::project::{Artifact, ProjectStore};
    let store = SqliteStore::open_in_memory().unwrap();
    let artifact = Artifact {
        id: domain::ids::ArtifactId::new("a"),
        title: "보고서".into(),
        kind: "markdown".into(),
        project: None,
        session: None,
        version: 0,
        created_at: 1,
        updated_at: 1,
    };
    store.publish_artifact(&artifact, "# 1", None).unwrap();
    store
        .publish_artifact(&artifact, "# 2", Some("표 추가"))
        .unwrap();
    let versions = store.artifact_versions(&artifact.id).unwrap();
    assert_eq!(
        versions.iter().map(|item| item.version).collect::<Vec<_>>(),
        [2, 1]
    );
    assert_eq!(versions[0].note.as_deref(), Some("표 추가"));
}

#[test]
fn saves_reads_and_cascades_attachments() {
    use domain::event::ImageAttachment;
    use domain::session::StoredAttachment;

    let store = SqliteStore::open_in_memory().unwrap();
    let session = SessionId::new("s-attach");
    store.create(&meta("s-attach", 1)).unwrap();

    let record = StoredAttachment {
        attachment: ImageAttachment {
            id: "att-1".into(),
            media_type: "image/png".into(),
            name: Some("clip.png".into()),
            size: 128,
        },
        session_id: session.clone(),
        path: "/tmp/att-1.png".into(),
        created_at: 42,
    };
    store.save_attachment(&record).unwrap();
    assert_eq!(
        store.get_attachment(&session, "att-1").unwrap(),
        Some(record)
    );
    assert_eq!(
        store
            .get_attachment(&SessionId::new("other"), "att-1")
            .unwrap(),
        None
    );

    // 세션을 삭제하면 첨부 메타데이터도 함께 지워진다.
    store.delete(&session).unwrap();
    assert_eq!(store.get_attachment(&session, "att-1").unwrap(), None);
}

#[test]
fn reads_legacy_user_message_event_without_attachments() {
    let raw = r#"{"type":"user_message","text":"legacy","queued":false}"#;
    let parsed: AgentEvent = serde_json::from_str(raw).unwrap();
    assert_eq!(
        parsed,
        AgentEvent::UserMessage {
            voice_ms: None,
            text: "legacy".into(),
            queued: false,
            from: None,
            attachments: Vec::new(),
        }
    );
}
