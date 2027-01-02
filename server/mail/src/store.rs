//! `mail.db`. 본문은 두지 않는다. 연결을 끊으면 비운다.

use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};

use chrono::{Local, NaiveDate};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::{
    Result,
    classify::{Fields, Kind},
};

/// 무시한 메일을 지우기까지 둔 날 수.
const IGNORED_DAYS: i64 = 30;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mail_sync (account TEXT PRIMARY KEY, history_id TEXT, synced_at TEXT, scope TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS mail_item (
    id TEXT PRIMARY KEY, thread_id TEXT NOT NULL DEFAULT '', received_at TEXT NOT NULL, from_addr TEXT NOT NULL,
    from_domain TEXT NOT NULL, sender TEXT NOT NULL DEFAULT '', subject TEXT NOT NULL, kind TEXT NOT NULL,
    fields TEXT NOT NULL, judged_by TEXT NOT NULL, state TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mail_suggestion (
    id INTEGER PRIMARY KEY, mail_id TEXT NOT NULL UNIQUE REFERENCES mail_item(id) ON DELETE CASCADE,
    target TEXT NOT NULL, target_id INTEGER, change TEXT NOT NULL, confidence REAL NOT NULL,
    reason TEXT NOT NULL, state TEXT NOT NULL, decided_at TEXT, briefed_at TEXT
);
CREATE TABLE IF NOT EXISTS mail_rule (id INTEGER PRIMARY KEY, match TEXT NOT NULL UNIQUE, action TEXT NOT NULL, created_from TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS mail_stat (day TEXT PRIMARY KEY, fetched INTEGER NOT NULL DEFAULT 0, ruled INTEGER NOT NULL DEFAULT 0,
    model_calls INTEGER NOT NULL DEFAULT 0, tokens INTEGER NOT NULL DEFAULT 0, ignored INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub jobs: bool,
    pub card: bool,
    pub peter: bool,
    pub other: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            jobs: true,
            card: true,
            peter: true,
            other: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub fetched: u64,
    pub ruled: u64,
    pub model_calls: u64,
    pub tokens: u64,
    pub ignored: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rule {
    pub id: i64,
    #[serde(rename = "match")]
    pub pattern: String,
    pub created_from: String,
    pub created_at: String,
}

/// 저장하는 메일 한 통. 본문은 없다.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub thread_id: String,
    pub received_at: String,
    pub from_addr: String,
    pub from_domain: String,
    pub sender: String,
    pub subject: String,
    pub kind: Kind,
    pub fields: Fields,
    pub judged_by: &'static str,
    /// `new` · `suggested` · `applied` · `dismissed` · `ignored`
    pub state: &'static str,
}

/// 제안의 바꿈. 상태 이름은 `jobs::Status`의 id다.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    pub before: Option<String>,
    pub after: Option<String>,
    /// 가계부 비교: 가계부 합계와 그 달.
    pub ledger_total: Option<i64>,
    pub ledger_month: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Suggestion {
    pub id: i64,
    pub mail: StoredMail,
    /// `jobs` · `ledger`
    pub target: String,
    pub target_id: Option<i64>,
    pub change: Change,
    pub reasons: Vec<String>,
    /// `suggested` · `applied` · `dismissed`
    pub state: String,
    pub decided_at: Option<String>,
    pub briefed_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StoredMail {
    pub id: String,
    pub received_at: String,
    pub from_addr: String,
    pub sender: String,
    pub subject: String,
    pub kind: Kind,
    pub fields: Fields,
}

pub struct Store {
    conn: Mutex<Connection>,
}

fn db(error: rusqlite::Error) -> String {
    format!("메일 DB 오류: {error}")
}

pub(crate) fn now() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// "다시 묻지 않기" 규칙의 열쇠. 숫자는 한 글자로 뭉쳐 날짜만 다른 메일도 같게 본다.
pub fn rule_key(from_addr: &str, subject: &str) -> String {
    let mut pattern = String::new();
    for c in subject.trim().to_lowercase().chars() {
        if !c.is_ascii_digit() {
            pattern.push(c);
        } else if !pattern.ends_with('#') {
            pattern.push('#');
        }
    }
    format!("{from_addr} | {pattern}")
}

const SELECT: &str = "SELECT s.id, m.id, m.received_at, m.from_addr, m.sender, m.subject, m.kind, m.fields,
    s.target, s.target_id, s.change, s.reason, s.state, s.decided_at, s.briefed_at
    FROM mail_suggestion s JOIN mail_item m ON m.id = s.mail_id";

fn suggestion(row: &Row<'_>) -> rusqlite::Result<Suggestion> {
    let kind: String = row.get(6)?;
    let fields: String = row.get(7)?;
    let change: String = row.get(10)?;
    let reasons: String = row.get(11)?;
    Ok(Suggestion {
        id: row.get(0)?,
        mail: StoredMail {
            id: row.get(1)?,
            received_at: row.get(2)?,
            from_addr: row.get(3)?,
            sender: row.get(4)?,
            subject: row.get(5)?,
            kind: Kind::parse(&kind),
            fields: serde_json::from_str(&fields).unwrap_or_default(),
        },
        target: row.get(8)?,
        target_id: row.get(9)?,
        change: serde_json::from_str(&change).unwrap_or_default(),
        reasons: serde_json::from_str(&reasons).unwrap_or_default(),
        state: row.get(12)?,
        decided_at: row.get(13)?,
        briefed_at: row.get(14)?,
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::with(Connection::open(path).map_err(db)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::with(Connection::open_in_memory().map_err(db)?)
    }

    fn with(conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;").map_err(db)?;
        conn.execute_batch(SCHEMA).map_err(db)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn meta(&self, key: &str) -> Option<String> {
        self.conn()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        let conn = self.conn();
        match value {
            Some(value) => conn.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
                [key, value],
            ),
            None => conn.execute("DELETE FROM meta WHERE key = ?1", [key]),
        }
        .map(drop)
        .map_err(db)
    }

    pub fn settings(&self) -> Settings {
        self.meta("settings")
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        let text = serde_json::to_string(&settings).map_err(|error| error.to_string())?;
        self.set_meta("settings", Some(&text))
    }

    /// 연결된 계정과 동기화 위치: (주소, historyId, 마지막 동기화).
    pub fn account(&self) -> Option<(String, Option<String>, Option<String>)> {
        self.conn()
            .query_row("SELECT account, history_id, synced_at FROM mail_sync LIMIT 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn connect(&self, account: &str, scope: &str, refresh_token: &str) -> Result<()> {
        // 다른 계정으로 바꾸면 이전 계정의 것은 남기지 않는다.
        if self.account().is_some_and(|(old, _, _)| old != account) {
            self.wipe()?;
        }
        self.conn()
            .execute(
                "INSERT INTO mail_sync (account, scope) VALUES (?1, ?2) ON CONFLICT(account) DO UPDATE SET scope = ?2",
                [account, scope],
            )
            .map_err(db)?;
        self.set_meta("refresh_token", Some(refresh_token))
    }

    pub fn synced(&self, history_id: &str) -> Result<()> {
        self.conn()
            .execute("UPDATE mail_sync SET history_id = ?1, synced_at = ?2", [history_id, &now()])
            .map(drop)
            .map_err(db)
    }

    /// 연결 끊기: 토큰·메일·제안·규칙을 모두 지운다. 켜고 끄는 설정은 남긴다.
    pub fn wipe(&self) -> Result<()> {
        let settings = self.settings();
        self.conn()
            .execute_batch(
                "DELETE FROM mail_suggestion; DELETE FROM mail_item; DELETE FROM mail_sync;
                 DELETE FROM mail_rule; DELETE FROM mail_stat; DELETE FROM meta; VACUUM;",
            )
            .map_err(db)?;
        self.set_settings(settings)
    }

    /// 이미 판정한 메일인지. 모델을 기다리는 `new`는 다시 본다.
    pub fn seen(&self, id: &str) -> bool {
        self.conn()
            .query_row("SELECT 1 FROM mail_item WHERE id = ?1 AND state != 'new'", [id], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn waiting(&self) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut query = conn
            .prepare("SELECT id FROM mail_item WHERE state = 'new' ORDER BY received_at")
            .map_err(db)?;
        let rows = query.query_map([], |row| row.get(0)).map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    pub fn put(&self, item: &Item) -> Result<()> {
        let fields = serde_json::to_string(&item.fields).map_err(|error| error.to_string())?;
        self.conn()
            .execute(
                "INSERT INTO mail_item (id, thread_id, received_at, from_addr, from_domain, sender, subject, kind, fields, judged_by, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET kind = ?8, fields = ?9, judged_by = ?10, state = ?11",
                params![
                    item.id,
                    item.thread_id,
                    item.received_at,
                    item.from_addr,
                    item.from_domain,
                    item.sender,
                    item.subject,
                    item.kind.id(),
                    fields,
                    item.judged_by,
                    item.state
                ],
            )
            .map(drop)
            .map_err(db)
    }

    pub fn suggest(
        &self,
        mail_id: &str,
        target: &str,
        target_id: Option<i64>,
        change: &Change,
        confidence: f64,
        reasons: &[String],
    ) -> Result<()> {
        let change = serde_json::to_string(change).map_err(|error| error.to_string())?;
        let reasons = serde_json::to_string(reasons).map_err(|error| error.to_string())?;
        self.conn()
            .execute(
                "INSERT OR IGNORE INTO mail_suggestion (mail_id, target, target_id, change, confidence, reason, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'suggested')",
                params![mail_id, target, target_id, change, confidence, reasons],
            )
            .map(drop)
            .map_err(db)
    }

    /// 상태별 제안, 최신 메일부터.
    pub fn suggestions(&self, state: &str) -> Result<Vec<Suggestion>> {
        let conn = self.conn();
        let mut query = conn
            .prepare(&format!("{SELECT} WHERE s.state = ?1 ORDER BY m.received_at DESC LIMIT 50"))
            .map_err(db)?;
        let rows = query.query_map([state], suggestion).map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    /// 규칙만으로 확실하게 읽고 지원 하나에 이어 둔, 아직 묻고 있는 구직 제안.
    pub fn sure_job_suggestions(&self) -> Result<Vec<Suggestion>> {
        let conn = self.conn();
        let mut query = conn
            .prepare(&format!(
                "{SELECT} WHERE s.state = 'suggested' AND s.target = 'jobs' AND s.target_id IS NOT NULL
                 AND m.judged_by = 'rule' AND s.confidence >= 0.9 ORDER BY m.received_at"
            ))
            .map_err(db)?;
        let rows = query.query_map([], suggestion).map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    pub fn suggestion(&self, id: i64) -> Result<Suggestion> {
        self.conn()
            .query_row(&format!("{SELECT} WHERE s.id = ?1"), [id], suggestion)
            .optional()
            .map_err(db)?
            .ok_or_else(|| "없는 제안입니다".to_owned())
    }

    pub fn retarget(&self, id: i64, target_id: i64, change: &Change, reasons: &[String]) -> Result<()> {
        let change = serde_json::to_string(change).map_err(|error| error.to_string())?;
        let reasons = serde_json::to_string(reasons).map_err(|error| error.to_string())?;
        self.conn()
            .execute(
                "UPDATE mail_suggestion SET target_id = ?2, change = ?3, reason = ?4, confidence = 1 WHERE id = ?1",
                params![id, target_id, change, reasons],
            )
            .map(drop)
            .map_err(db)
    }

    /// 메일에서 읽은 회사 이름을 채운다.
    pub fn set_company(&self, mail_id: &str, company: &str) -> Result<()> {
        self.conn()
            .execute(
                "UPDATE mail_item SET fields = json_set(fields, '$.company', ?2) WHERE id = ?1",
                params![mail_id, company],
            )
            .map(drop)
            .map_err(db)
    }

    /// 아직 결정하지 않은 제안만 바꾼다. 두 번 누르면 두 번째는 거절한다.
    pub fn decide(&self, id: i64, state: &str) -> Result<()> {
        let conn = self.conn();
        let changed = conn
            .execute(
                "UPDATE mail_suggestion SET state = ?2, decided_at = ?3 WHERE id = ?1 AND state = 'suggested'",
                params![id, state, now()],
            )
            .map_err(db)?;
        if changed == 0 {
            return Err("이미 처리한 제안입니다".into());
        }
        conn.execute(
            "UPDATE mail_item SET state = ?2 WHERE id = (SELECT mail_id FROM mail_suggestion WHERE id = ?1)",
            params![id, state],
        )
        .map(drop)
        .map_err(db)
    }

    /// 반영이 실패했을 때 다시 결정할 수 있게 되돌린다.
    pub fn reopen(&self, id: i64) -> Result<()> {
        self.conn()
            .execute(
                "UPDATE mail_suggestion SET state = 'suggested', decided_at = NULL WHERE id = ?1",
                [id],
            )
            .map(drop)
            .map_err(db)
    }

    pub fn briefed(&self, id: i64) -> Result<()> {
        self.conn()
            .execute("UPDATE mail_suggestion SET briefed_at = ?2 WHERE id = ?1", params![id, now()])
            .map(drop)
            .map_err(db)
    }

    pub fn add_rule(&self, pattern: &str, created_from: &str) -> Result<()> {
        self.conn()
            .execute(
                "INSERT OR IGNORE INTO mail_rule (match, action, created_from, created_at) VALUES (?1, 'ignore', ?2, ?3)",
                params![pattern, created_from, now()],
            )
            .map(drop)
            .map_err(db)
    }

    pub fn rules(&self) -> Result<Vec<Rule>> {
        let conn = self.conn();
        let mut query = conn
            .prepare("SELECT id, match, created_from, created_at FROM mail_rule ORDER BY id DESC")
            .map_err(db)?;
        let rows = query
            .query_map([], |row| {
                Ok(Rule {
                    id: row.get(0)?,
                    pattern: row.get(1)?,
                    created_from: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    pub fn remove_rule(&self, id: i64) -> Result<()> {
        self.conn()
            .execute("DELETE FROM mail_rule WHERE id = ?1", [id])
            .map(drop)
            .map_err(db)
    }

    pub fn ruled_out(&self, pattern: &str) -> bool {
        self.conn()
            .query_row("SELECT 1 FROM mail_rule WHERE match = ?1", [pattern], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn count(&self, add: &Stats) -> Result<()> {
        self.conn()
            .execute(
                "INSERT INTO mail_stat (day, fetched, ruled, model_calls, tokens, ignored) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(day) DO UPDATE SET fetched = fetched + ?2, ruled = ruled + ?3,
                 model_calls = model_calls + ?4, tokens = tokens + ?5, ignored = ignored + ?6",
                params![
                    today().format("%Y-%m-%d").to_string(),
                    add.fetched as i64,
                    add.ruled as i64,
                    add.model_calls as i64,
                    add.tokens as i64,
                    add.ignored as i64
                ],
            )
            .map(drop)
            .map_err(db)
    }

    /// 오늘까지 `days`일의 합.
    pub fn stats(&self, days: i64) -> Result<Stats> {
        let since = (today() - chrono::Duration::days(days - 1)).format("%Y-%m-%d").to_string();
        self.conn()
            .query_row(
                "SELECT COALESCE(SUM(fetched), 0), COALESCE(SUM(ruled), 0), COALESCE(SUM(model_calls), 0),
                        COALESCE(SUM(tokens), 0), COALESCE(SUM(ignored), 0) FROM mail_stat WHERE day >= ?1",
                [since],
                |row| {
                    Ok(Stats {
                        fetched: row.get::<_, i64>(0)?.max(0) as u64,
                        ruled: row.get::<_, i64>(1)?.max(0) as u64,
                        model_calls: row.get::<_, i64>(2)?.max(0) as u64,
                        tokens: row.get::<_, i64>(3)?.max(0) as u64,
                        ignored: row.get::<_, i64>(4)?.max(0) as u64,
                    })
                },
            )
            .map_err(db)
    }

    /// 오래된 무시 메일을 지운다.
    pub fn prune(&self) -> Result<()> {
        let before = (today() - chrono::Duration::days(IGNORED_DAYS)).format("%Y-%m-%d").to_string();
        self.conn()
            .execute("DELETE FROM mail_item WHERE state = 'ignored' AND received_at < ?1", [before])
            .map(drop)
            .map_err(db)
    }
}
