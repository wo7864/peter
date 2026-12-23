//! SessionStore·ScheduleStore·CalendarStore·PushStore·ProjectStore 어댑터(SQLite).
//!
//! 연결 하나를 전용 스레드가 들고, 모든 작업을 채널로 받아 순서대로 처리한다.
//! 이벤트 덧붙이기는 기다리지 않고, 한꺼번에 쌓인 것을 트랜잭션 하나로 묶어 쓴다.

use domain::sys::now_millis;
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use domain::{
    event::{ImageAttachment, SessionEvent},
    ids::{ScheduleId, SessionId},
    schedule::{Schedule, ScheduleStore},
    session::{SessionMeta, SessionStore, StoreError, StoredAttachment},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

// 모든 문장이 `IF NOT EXISTS`라 이전 버전 DB에 다시 실행해도 빠진 테이블만 생긴다.
// 5: 캘린더 테이블(4는 events.at). 6: Web Push 구독. 7: sessions.work_dir. 8: sessions.repo·branch.
// 9: 프로젝트·세션 연결·아티팩트. 10: project_sessions.pending(스레드 대기열).
// 13: attachments(세션 첨부 이미지 메타데이터). 14: memory_chunks(검색 색인)·project_docs(검색할 기록).
// 15: memory_items(항목 시각)·memory_budgets(프로젝트별 메모리 예산).
const SCHEMA_VERSION: i32 = 16;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL,
    title TEXT,
    backend TEXT NOT NULL,
    model TEXT NOT NULL,
    state TEXT,
    work_dir TEXT,
    repo TEXT,
    branch TEXT
);
CREATE TABLE IF NOT EXISTS events (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    event TEXT NOT NULL,
    at INTEGER,
    PRIMARY KEY (session_id, seq)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS schedules (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    prompt TEXT NOT NULL,
    interval_minutes INTEGER NOT NULL,
    daily_at INTEGER,
    enabled INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    next_run_at INTEGER NOT NULL,
    last_run_at INTEGER,
    last_session_id TEXT
);
CREATE TABLE IF NOT EXISTS attachments (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL,
    name TEXT,
    size INTEGER NOT NULL,
    file_path TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_attachments_session ON attachments(session_id);
";

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

enum Command {
    Append {
        session: String,
        seq: u64,
        at: Option<u64>,
        event: String,
    },
    Run(Job),
}

pub struct SqliteStore {
    commands: Sender<Command>,
}

impl SqliteStore {
    /// 파일 DB를 연다. 폴더가 없으면 만든다.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                StoreError(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        let connection = Connection::open(path).map_err(store_error)?;
        Self::start(connection)
    }

    /// 메모리 DB. 테스트용이다.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::start(Connection::open_in_memory().map_err(store_error)?)
    }

    fn start(connection: Connection) -> Result<Self, StoreError> {
        migrate(&connection).map_err(store_error)?;
        let (commands, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("session-store".into())
            .spawn(move || run(connection, &receiver))
            .map_err(|error| StoreError(format!("cannot start the store thread: {error}")))?;
        Ok(Self { commands })
    }

    /// 쓰기 스레드에서 `job`을 실행하고 결과를 기다린다.
    fn call<T, F>(&self, job: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let (reply, result) = mpsc::channel();
        let job: Job = Box::new(move |connection| {
            let _ = reply.send(job(connection));
        });
        self.commands
            .send(Command::Run(job))
            .map_err(|_| StoreError("the store thread has stopped".into()))?;
        result
            .recv()
            .map_err(|_| StoreError("the store thread has stopped".into()))?
            .map_err(store_error)
    }
}

fn migrate(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "foreign_keys", true)?;
    // 지우거나 가린 글(비밀값 등)이 빈 페이지에 남지 않게 한다.
    connection.pragma_update(None, "secure_delete", true)?;
    let version: i32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version < SCHEMA_VERSION {
        connection.execute_batch(SCHEMA)?;
        connection.execute_batch(calendar::SCHEMA)?;
        connection.execute_batch(push::SCHEMA)?;
        connection.execute_batch(project::SCHEMA)?;
        connection.execute_batch(memory::SCHEMA)?;
        // v3이 두 갈래로 만들어졌다(events.at 또는 schedules.daily_at). 버전 대신 열이 있는지 보고 붙인다.
        if !has_column(connection, "events", "at")? {
            connection.execute_batch("ALTER TABLE events ADD COLUMN at INTEGER")?;
        }
        if !has_column(connection, "schedules", "daily_at")? {
            connection.execute_batch("ALTER TABLE schedules ADD COLUMN daily_at INTEGER")?;
        }
        if !has_column(connection, "sessions", "work_dir")? {
            connection.execute_batch("ALTER TABLE sessions ADD COLUMN work_dir TEXT")?;
        }
        if !has_column(connection, "sessions", "repo")? {
            connection.execute_batch(
                "ALTER TABLE sessions ADD COLUMN repo TEXT; ALTER TABLE sessions ADD COLUMN branch TEXT",
            )?;
        }
        if !has_column(connection, "project_sessions", "pending")? {
            connection.execute_batch("ALTER TABLE project_sessions ADD COLUMN pending TEXT")?;
        }
        // v11: 프로젝트 폴더가 하나(projects.work_dir)에서 여러 개(project_folders)로 바뀌었다.
        if has_column(connection, "projects", "work_dir")? {
            connection.execute_batch(
                "INSERT OR IGNORE INTO project_folders (project_id, position, path)
                     SELECT id, 0, work_dir FROM projects WHERE work_dir IS NOT NULL AND work_dir <> '';
                 ALTER TABLE projects DROP COLUMN work_dir;",
            )?;
        }
        if !has_column(connection, "projects", "is_default")? {
            connection.execute_batch(
                "ALTER TABLE projects ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        if !has_column(connection, "projects", "icon")? {
            connection.execute_batch(
                "ALTER TABLE projects ADD COLUMN icon TEXT; ALTER TABLE projects ADD COLUMN color TEXT",
            )?;
        }
        if !has_column(connection, "projects", "is_chief")? {
            connection.execute_batch(
                "ALTER TABLE projects ADD COLUMN is_chief INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        connection.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    Ok(())
}

fn has_column(connection: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    let mut query = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = query.query_map([], |row| row.get::<_, String>(1))?;
    for name in names {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn run(mut connection: Connection, commands: &Receiver<Command>) {
    let mut appends = Vec::new();
    while let Ok(first) = commands.recv() {
        for command in std::iter::once(first).chain(commands.try_iter()) {
            match command {
                Command::Append {
                    session,
                    seq,
                    at,
                    event,
                } => appends.push(Appended {
                    session,
                    seq,
                    at,
                    event,
                }),
                Command::Run(job) => {
                    write_events(&mut connection, &mut appends);
                    job(&mut connection);
                }
            }
        }
        write_events(&mut connection, &mut appends);
    }
}

struct Appended {
    session: String,
    seq: u64,
    at: Option<u64>,
    event: String,
}

fn write_events(connection: &mut Connection, appends: &mut Vec<Appended>) {
    if appends.is_empty() {
        return;
    }
    let result = (|| {
        let tx = connection.transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO events (session_id, seq, event, at) VALUES (?1, ?2, ?3, ?4)",
            )?;
            // 한 행이 실패해도(예: 지운 세션의 늦은 이벤트) 나머지는 저장한다.
            for Appended {
                session,
                seq,
                at,
                event,
            } in appends.iter()
            {
                let at = at.map(to_i64);
                if let Err(error) = insert.execute(params![session, to_i64(*seq), event, at]) {
                    tracing::warn!(%error, %session, seq, "failed to save a session event");
                }
            }
        }
        tx.commit()
    })();
    if let Err(error) = result {
        tracing::error!(%error, count = appends.len(), "failed to save session events");
    }
    appends.clear();
}

impl SessionStore for SqliteStore {
    fn create(&self, meta: &SessionMeta) -> Result<(), StoreError> {
        let meta = meta.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO sessions (id, created_at, title, backend, model, work_dir, repo, branch) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    meta.id.as_str(),
                    to_i64(meta.created_at),
                    meta.title,
                    meta.backend,
                    meta.model,
                    meta.work_dir,
                    meta.repo,
                    meta.branch
                ],
            )?;
            Ok(())
        })
    }

    fn get(&self, id: &SessionId) -> Result<Option<SessionMeta>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    "SELECT id, created_at, title, backend, model, work_dir, repo, branch FROM sessions WHERE id = ?1",
                    [id],
                    read_meta,
                )
                .optional()
        })
    }

    fn list(&self) -> Result<Vec<SessionMeta>, StoreError> {
        self.call(|connection| {
            let mut query = connection.prepare(
                "SELECT id, created_at, title, backend, model, work_dir, repo, branch FROM sessions ORDER BY created_at DESC, rowid DESC",
            )?;
            query.query_map([], read_meta)?.collect()
        })
    }

    fn set_title(&self, id: &SessionId, title: &str) -> Result<(), StoreError> {
        let (id, title) = (id.as_str().to_owned(), title.to_owned());
        self.call(move |connection| {
            connection.execute(
                "UPDATE sessions SET title = ?2 WHERE id = ?1",
                params![id, title],
            )?;
            Ok(())
        })
    }

    fn append_event(&self, id: &SessionId, event: &SessionEvent) {
        let json = match serde_json::to_string(&event.event) {
            Ok(json) => json,
            Err(error) => {
                tracing::error!(%error, seq = event.seq, "failed to serialize a session event");
                return;
            }
        };
        let command = Command::Append {
            session: id.as_str().to_owned(),
            seq: event.seq,
            at: event.at_ms,
            event: json,
        };
        if self.commands.send(command).is_err() {
            tracing::error!(
                seq = event.seq,
                "the store thread has stopped; event not saved"
            );
        }
    }

    fn events(&self, id: &SessionId) -> Result<Vec<SessionEvent>, StoreError> {
        let id = id.as_str().to_owned();
        let rows = self.call(move |connection| {
            let mut query = connection
                .prepare("SELECT seq, event, at FROM events WHERE session_id = ?1 ORDER BY seq")?;
            query
                .query_map([id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        rows.into_iter()
            .map(|(seq, json, at)| {
                let event = serde_json::from_str(&json)
                    .map_err(|error| StoreError(format!("event {seq} cannot be read: {error}")))?;
                Ok(SessionEvent {
                    seq: u64::try_from(seq).unwrap_or_default(),
                    at_ms: at.map(to_u64),
                    event,
                })
            })
            .collect()
    }

    fn save_state(&self, id: &SessionId, state: &Value) -> Result<(), StoreError> {
        let (id, state) = (id.as_str().to_owned(), state.to_string());
        self.call(move |connection| {
            connection.execute(
                "UPDATE sessions SET state = ?2 WHERE id = ?1",
                params![id, state],
            )?;
            Ok(())
        })
    }

    fn load_state(&self, id: &SessionId) -> Result<Option<Value>, StoreError> {
        let id = id.as_str().to_owned();
        let state: Option<String> = self.call(move |connection| {
            connection
                .query_row("SELECT state FROM sessions WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional()
                .map(Option::flatten)
        })?;
        state
            .map(|json| {
                serde_json::from_str(&json)
                    .map_err(|error| StoreError(format!("state cannot be read: {error}")))
            })
            .transpose()
    }

    fn delete(&self, id: &SessionId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    fn save_attachment(&self, record: &StoredAttachment) -> Result<(), StoreError> {
        let record = record.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO attachments (id, session_id, media_type, name, size, file_path, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    record.attachment.id,
                    record.session_id.as_str(),
                    record.attachment.media_type,
                    record.attachment.name,
                    to_i64(record.attachment.size),
                    record.path,
                    to_i64(record.created_at),
                ],
            )?;
            Ok(())
        })
    }

    fn get_attachment(
        &self,
        session: &SessionId,
        id: &str,
    ) -> Result<Option<StoredAttachment>, StoreError> {
        let session = session.as_str().to_owned();
        let id = id.to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    "SELECT id, session_id, media_type, name, size, file_path, created_at FROM attachments WHERE session_id = ?1 AND id = ?2",
                    params![session, id],
                    |row| {
                        Ok(StoredAttachment {
                            attachment: ImageAttachment {
                                id: row.get(0)?,
                                media_type: row.get(2)?,
                                name: row.get(3)?,
                                size: to_u64(row.get(4)?),
                            },
                            session_id: SessionId::new(row.get::<_, String>(1)?),
                            path: row.get(5)?,
                            created_at: to_u64(row.get(6)?),
                        })
                    },
                )
                .optional()
        })
    }

    fn flush(&self) {
        if let Err(error) = self.call(|_| Ok(())) {
            tracing::error!(%error, "failed to flush the session store");
        }
    }
}

const SCHEDULE_COLUMNS: &str = "id, name, prompt, interval_minutes, enabled, created_at, next_run_at, last_run_at, last_session_id, daily_at";

impl ScheduleStore for SqliteStore {
    fn list_schedules(&self) -> Result<Vec<Schedule>, StoreError> {
        self.call(|connection| {
            let mut query = connection.prepare(&format!(
                "SELECT {SCHEDULE_COLUMNS} FROM schedules ORDER BY created_at, rowid"
            ))?;
            query.query_map([], read_schedule)?.collect()
        })
    }

    fn get_schedule(&self, id: &ScheduleId) -> Result<Option<Schedule>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    &format!("SELECT {SCHEDULE_COLUMNS} FROM schedules WHERE id = ?1"),
                    [id],
                    read_schedule,
                )
                .optional()
        })
    }

    fn save_schedule(&self, schedule: &Schedule) -> Result<(), StoreError> {
        let schedule = schedule.clone();
        self.call(move |connection| {
            connection.execute(
                &format!(
                    "INSERT OR REPLACE INTO schedules ({SCHEDULE_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
                ),
                params![
                    schedule.id.as_str(),
                    schedule.name,
                    schedule.prompt,
                    schedule.interval_minutes,
                    schedule.enabled,
                    to_i64(schedule.created_at),
                    to_i64(schedule.next_run_at),
                    schedule.last_run_at.map(to_i64),
                    schedule.last_session_id.as_ref().map(SessionId::as_str),
                    schedule.daily_at,
                ],
            )?;
            Ok(())
        })
    }

    fn delete_schedule(&self, id: &ScheduleId) -> Result<bool, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            Ok(connection.execute("DELETE FROM schedules WHERE id = ?1", [id])? > 0)
        })
    }
}

fn read_schedule(row: &rusqlite::Row<'_>) -> rusqlite::Result<Schedule> {
    Ok(Schedule {
        id: ScheduleId::new(row.get::<_, String>(0)?),
        name: row.get(1)?,
        prompt: row.get(2)?,
        interval_minutes: row.get(3)?,
        daily_at: row.get(9)?,
        enabled: row.get(4)?,
        created_at: to_u64(row.get(5)?),
        next_run_at: to_u64(row.get(6)?),
        last_run_at: row.get::<_, Option<i64>>(7)?.map(to_u64),
        last_session_id: row.get::<_, Option<String>>(8)?.map(SessionId::new),
    })
}

fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

fn read_meta(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionMeta> {
    Ok(SessionMeta {
        id: SessionId::new(row.get::<_, String>(0)?),
        created_at: u64::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
        title: row.get(2)?,
        backend: row.get(3)?,
        model: row.get(4)?,
        work_dir: row.get(5)?,
        repo: row.get(6)?,
        branch: row.get(7)?,
    })
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn store_error(error: rusqlite::Error) -> StoreError {
    StoreError(error.to_string())
}

mod calendar;
mod memory;
mod project;
mod push;
#[cfg(test)]
mod tests;
