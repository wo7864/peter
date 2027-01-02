//! 지원 기록 저장소. 회사·공고·지원·기록·이력서 버전·제안을 한 파일에 둔다.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, MutexGuard},
};

use chrono::{Local, NaiveDate};
use rusqlite::{Connection, OptionalExtension, Row as SqlRow, params};
use serde::{Deserialize, Serialize};

use crate::{
    Result,
    resume::ResumeFile,
    sites::{Detail, Site},
};

/// 응답이 없는 지원을 무응답으로 보는 날 수.
pub const SILENT_DAYS: i64 = 14;
/// 이만큼 남은 후보를 마감이 가깝다고 본다.
const DEADLINE_DAYS: i64 = 14;
/// 결과(통과·탈락·무응답)가 이만큼 모이기 전에는 비교하지 않는다.
const ENOUGH_RESULTS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Candidate,
    Applied,
    Passed,
    Interview,
    Rejected,
    Hold,
}

impl Status {
    pub const ALL: [Self; 6] = [
        Self::Candidate,
        Self::Applied,
        Self::Passed,
        Self::Interview,
        Self::Rejected,
        Self::Hold,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Applied => "applied",
            Self::Passed => "passed",
            Self::Interview => "interview",
            Self::Rejected => "rejected",
            Self::Hold => "hold",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Candidate => "후보",
            Self::Applied => "지원함",
            Self::Passed => "서류통과",
            Self::Interview => "면접",
            Self::Rejected => "탈락",
            Self::Hold => "보류",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|status| status.id() == text || status.label() == text)
    }

    /// 실제로 지원서를 낸 상태인지.
    pub fn submitted(self) -> bool {
        !matches!(self, Self::Candidate | Self::Hold)
    }
}

/// 지원(후보 포함) 한 건.
#[derive(Debug, Clone, Serialize)]
pub struct Application {
    pub id: i64,
    pub company: String,
    pub size: Option<String>,
    pub site: Site,
    pub external_id: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    /// `YYYY-MM-DD`. 상시 채용이거나 모르면 `None`.
    pub deadline: Option<String>,
    pub status: Status,
    /// 사이트에 임시저장만 한 상태.
    pub draft: bool,
    pub applied_at: Option<String>,
    pub resume: Option<i64>,
    pub memo: Option<String>,
    pub summary: Option<String>,
    pub summary_at: Option<String>,
    pub fit: Option<i64>,
    pub fit_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub at: String,
    /// `user` · `talk` · `sync` · `import` · `gmail`
    pub actor: String,
    pub text: String,
}

/// 새 지원 기록.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewApplication {
    pub company: String,
    pub site: Site,
    pub external_id: Option<String>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub size: Option<String>,
    pub deadline: Option<String>,
    pub status: Option<Status>,
    #[serde(default)]
    pub draft: bool,
    pub applied_at: Option<String>,
    pub resume: Option<i64>,
    pub memo: Option<String>,
    pub summary: Option<String>,
    pub fit: Option<i64>,
    pub fit_reason: Option<String>,
}

/// 파일로 한 번에 가져오는 기록. 이력서는 파일 이름(확장자 없이)으로 적는다.
#[derive(Debug, Clone, Deserialize)]
pub struct ImportItem {
    #[serde(flatten)]
    pub application: NewApplication,
    pub resume_name: Option<String>,
}

/// 지원 기록을 고치는 값. 없는 칸은 그대로 두고, 빈 글자는 비운다.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ApplicationChange {
    pub status: Option<Status>,
    pub applied_at: Option<String>,
    pub resume: Option<i64>,
    pub memo: Option<String>,
    pub title: Option<String>,
    pub size: Option<String>,
    pub deadline: Option<String>,
    pub summary: Option<String>,
    pub fit: Option<i64>,
    pub fit_reason: Option<String>,
    /// 사이트에 작성만 해 둔 상태. 동기화만 바꾼다.
    #[serde(skip)]
    pub draft: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Resume {
    pub id: i64,
    /// 확장자를 뺀 파일 이름.
    pub name: String,
    /// 화면에 보일 짧은 이름(`Fullstack`).
    pub label: String,
    pub path: String,
    /// `YYYY-MM-DD HH:MM`
    pub modified_at: String,
    pub note: Option<String>,
    /// 지금 기준으로 삼는 이력서.
    pub current: bool,
    pub applications: u32,
    pub replies: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SiteResume {
    pub site: Site,
    /// 사이트에 올라가 있다고 확인한 버전.
    pub resume: Option<i64>,
    pub modified_at: Option<String>,
    pub checked_at: Option<String>,
    /// `ok` · `stale` · `unknown`
    pub state: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Insight {
    pub id: i64,
    pub created_at: String,
    pub body: String,
    pub suggestion: String,
    /// `open` · `done` · `skipped`
    pub state: String,
}

/// 직무·규모·이력서 버전 하나의 반응.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub applied: usize,
    pub passed: usize,
    pub rejected: usize,
    /// 2주 넘게 답이 없는 지원.
    pub silent: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    pub results: usize,
    pub replies: usize,
    pub enough: bool,
    pub needed: usize,
    pub by_role: Vec<Group>,
    pub by_size: Vec<Group>,
    pub by_resume: Vec<Group>,
}

/// 사이트 함수 하나의 쓰임.
#[derive(Debug, Clone, Serialize)]
pub struct SiteUse {
    pub site: String,
    pub action: String,
    pub calls: u64,
    /// 저장된 공고로 답한 호출.
    pub cached: u64,
    pub errors: u64,
    /// 모델에 돌려준 글의 추정 토큰.
    pub tokens: u64,
    /// 사이트에서 받은 원문의 추정 토큰. 함수가 줄여 준 몫을 보여 준다.
    pub raw_tokens: u64,
}

/// 한 화면에 필요한 값 전부.
#[derive(Debug, Serialize)]
pub struct Overview {
    pub today: String,
    pub counts: BTreeMap<&'static str, usize>,
    pub applications: Vec<Application>,
    /// 마감이 가깝거나 임시저장해 둔 후보의 id.
    pub closing: Vec<i64>,
    /// 2주 넘게 답이 없는 지원의 id.
    pub silent: Vec<i64>,
    /// 사흘 안에 2주가 되는 지원의 id.
    pub soon_silent: Vec<i64>,
    pub resumes: Vec<Resume>,
    /// 이력서 PDF를 찾는 폴더.
    pub resume_dir: Option<String>,
    pub sites: Vec<SiteResume>,
    pub insights: Vec<Insight>,
    pub stats: Stats,
    pub synced_at: Option<String>,
    pub last_sync: Option<serde_json::Value>,
    /// Peter가 지금 묻는 것.
    pub asks: Vec<crate::asks::Ask>,
    /// Peter가 다음에 물을 것.
    pub upcoming: Vec<crate::asks::Ask>,
    /// Peter가 최근에 알아서 한 일.
    pub done: Vec<crate::asks::Done>,
}

/// 이력서 폴더를 적어 두는 열쇠.
pub(crate) const RESUME_DIR: &str = "resume_dir";

pub struct Store {
    conn: Mutex<Connection>,
}

pub(crate) fn db(error: rusqlite::Error) -> String {
    format!("구직 DB 오류: {error}")
}

pub(crate) fn now() -> String {
    Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub(crate) fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// 회사 이름이 같은지. `망고부스트`와 `(주)망고부스트코리아`처럼 한쪽이 다른 쪽으로 시작해도 같다고 본다.
pub(crate) fn same_company(a: &str, b: &str) -> bool {
    let (a, b) = (company_key(a), company_key(b));
    let (short, long) = if a.len() < b.len() { (&a, &b) } else { (&b, &a) };
    short == long || (short.chars().count() >= 3 && long.starts_with(short.as_str()))
}

/// 중복 검사용 회사 이름. 법인 표시·괄호 안 설명·빈칸·기호를 빼고 소문자로 만든다.
pub fn company_key(name: &str) -> String {
    let mut text = name.replace('㈜', "");
    for word in ["(주)", "（주）", "주식회사", "(유)", "유한책임회사", "유한회사"] {
        text = text.replace(word, "");
    }
    // `회사(서비스명)`은 같은 회사다.
    let mut depth = 0u32;
    let outside: String = text
        .chars()
        .filter(|ch| match ch {
            '(' | '（' | '[' => {
                depth += 1;
                false
            }
            ')' | '）' | ']' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect();
    let source = if outside.trim().is_empty() { text } else { outside };
    source
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// `YYYY-MM-DD`로 읽히는 앞부분만 남긴다. 못 읽으면 에러.
fn date(text: &str) -> Result<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let head: String = text.replace(['.', '/'], "-").chars().take(10).collect();
    NaiveDate::parse_from_str(&head, "%Y-%m-%d")
        .map(|day| Some(day.format("%Y-%m-%d").to_string()))
        .map_err(|_| format!("날짜는 YYYY-MM-DD로 적어 주세요: {text}"))
}

pub(crate) fn days_since(text: &str, today: NaiveDate) -> Option<i64> {
    let day = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    Some((today - day).num_days())
}

/// 공고 제목으로 나눈 직무 갈래.
fn role_kind(title: Option<&str>) -> &'static str {
    let Some(title) = title else { return "직무 모름" };
    let text = title.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
    // `email`·`html` 속의 ai·ml에 걸리지 않게 짧은 영어는 낱말로 본다.
    let word = |words: &[&str]| {
        text.split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|part| words.contains(&part))
    };
    if has(&["풀스택", "full stack", "full-stack", "fullstack"]) {
        "풀스택"
    } else if word(&["ai", "llm", "ml", "agent", "ax"]) || has(&["에이전트", "머신러닝"]) {
        "AI"
    } else if has(&["백엔드", "backend", "back-end", "서버", "server"]) {
        "백엔드"
    } else if has(&["프론트", "front"]) {
        "프론트엔드"
    } else {
        "그 밖"
    }
}

/// 직원 수 글에서 나눈 규모 갈래. `51~300명`은 앞 숫자로 본다.
fn size_kind(size: Option<&str>) -> &'static str {
    let Some(size) = size else { return "규모 모름" };
    if size.contains("대기업") {
        return "대기업";
    }
    let digits: String = size
        .replace(',', "")
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    match digits.parse::<u32>() {
        Ok(0..=29) => "30명 미만",
        Ok(30..=200) => "30~200명",
        Ok(201..=999) => "201~999명",
        Ok(_) => "1000명 이상",
        Err(_) => "규모 모름",
    }
}

const SELECT: &str = "SELECT a.id, c.name, c.size, p.site, p.external_id, p.url, p.title, p.deadline,
    a.status, a.draft, a.applied_at, a.resume_id, a.memo, p.summary, p.summary_at, p.fit, p.fit_reason
    FROM application a JOIN posting p ON p.id = a.posting_id JOIN company c ON c.id = p.company_id";

fn application(row: &SqlRow<'_>) -> rusqlite::Result<Application> {
    Ok(Application {
        id: row.get(0)?,
        company: row.get(1)?,
        size: row.get(2)?,
        site: Site::parse(&row.get::<_, String>(3)?).unwrap_or_default(),
        external_id: row.get(4)?,
        url: row.get(5)?,
        title: row.get(6)?,
        deadline: row.get(7)?,
        status: Status::parse(&row.get::<_, String>(8)?).unwrap_or(Status::Candidate),
        draft: row.get(9)?,
        applied_at: row.get(10)?,
        resume: row.get(11)?,
        memo: row.get(12)?,
        summary: row.get(13)?,
        summary_at: row.get(14)?,
        fit: row.get(15)?,
        fit_reason: row.get(16)?,
    })
}

/// 빈 글자는 `None`으로.
fn filled(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

const SCHEMA: &str = "PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS company (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE,
    size TEXT
);
-- `body`는 사이트에서 읽어 줄인 원문, `summary`는 모델이 쓴 요약. 같은 공고는 다시 읽지 않는다.
CREATE TABLE IF NOT EXISTS posting (
    id INTEGER PRIMARY KEY,
    company_id INTEGER NOT NULL REFERENCES company(id),
    site TEXT NOT NULL,
    external_id TEXT,
    url TEXT,
    title TEXT,
    deadline TEXT,
    career TEXT,
    closed INTEGER NOT NULL DEFAULT 0,
    body TEXT,
    body_at TEXT,
    summary TEXT,
    summary_at TEXT,
    fit INTEGER,
    fit_reason TEXT,
    UNIQUE (site, external_id)
);
CREATE TABLE IF NOT EXISTS resume (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    label TEXT NOT NULL,
    path TEXT NOT NULL,
    sha TEXT NOT NULL,
    modified_at TEXT NOT NULL,
    text TEXT,
    note TEXT,
    UNIQUE (name, sha)
);
CREATE TABLE IF NOT EXISTS application (
    id INTEGER PRIMARY KEY,
    posting_id INTEGER NOT NULL UNIQUE REFERENCES posting(id),
    status TEXT NOT NULL,
    draft INTEGER NOT NULL DEFAULT 0,
    applied_at TEXT,
    resume_id INTEGER REFERENCES resume(id),
    memo TEXT
);
-- 상태가 언제 무엇으로 바뀌었는지. `before`가 있으면 되돌릴 수 있다.
CREATE TABLE IF NOT EXISTS event (
    id INTEGER PRIMARY KEY,
    application_id INTEGER NOT NULL REFERENCES application(id) ON DELETE CASCADE,
    at TEXT NOT NULL,
    actor TEXT NOT NULL,
    text TEXT NOT NULL,
    before TEXT
);
CREATE TABLE IF NOT EXISTS site_resume (
    site TEXT PRIMARY KEY,
    resume_id INTEGER REFERENCES resume(id),
    modified_at TEXT,
    checked_at TEXT
);
CREATE TABLE IF NOT EXISTS insight (
    id INTEGER PRIMARY KEY,
    created_at TEXT NOT NULL,
    body TEXT NOT NULL,
    suggestion TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'open'
);
CREATE TABLE IF NOT EXISTS site_use (
    day TEXT NOT NULL,
    site TEXT NOT NULL,
    action TEXT NOT NULL,
    calls INTEGER NOT NULL DEFAULT 0,
    cached INTEGER NOT NULL DEFAULT 0,
    errors INTEGER NOT NULL DEFAULT 0,
    tokens INTEGER NOT NULL DEFAULT 0,
    raw_tokens INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, site, action)
);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
-- Peter가 물은 것에 사용자가 답했거나 미룬 것. `until`이 지나면 다시 묻는다.
CREATE TABLE IF NOT EXISTS ask_state (key TEXT PRIMARY KEY, state TEXT NOT NULL, until TEXT, at TEXT NOT NULL);
-- 지원 기록 밖에서 Peter가 알아서 한 일(이력서 버전 맞추기 등).
CREATE TABLE IF NOT EXISTS activity (id INTEGER PRIMARY KEY, at TEXT NOT NULL, text TEXT NOT NULL);";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::with(Connection::open(path).map_err(db)?)
    }

    /// 테스트용: 파일 없이 메모리에만 둔다.
    pub fn in_memory() -> Result<Self> {
        Self::with(Connection::open_in_memory().map_err(db)?)
    }

    fn with(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).map_err(db)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // ---- 메타 ----

    pub fn meta(&self, key: &str) -> Option<String> {
        self.conn()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn()
            .execute(
                "INSERT INTO meta VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
                [key, value],
            )
            .map(drop)
            .map_err(db)
    }

    // ---- 지원 ----

    pub fn applications(&self) -> Result<Vec<Application>> {
        let conn = self.conn();
        let mut query = conn
            .prepare(&format!(
                "{SELECT} ORDER BY a.status = 'candidate' DESC,
                 CASE WHEN a.status = 'candidate' THEN COALESCE(p.deadline, '9999') END,
                 COALESCE(a.applied_at, '') DESC, a.id"
            ))
            .map_err(db)?;
        let rows = query.query_map([], application).map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    pub fn application(&self, id: i64) -> Result<Application> {
        self.conn()
            .query_row(&format!("{SELECT} WHERE a.id = ?1"), [id], application)
            .optional()
            .map_err(db)?
            .ok_or_else(|| format!("없는 지원 기록입니다: {id}"))
    }

    pub fn events(&self, id: i64) -> Result<Vec<Event>> {
        let conn = self.conn();
        let mut query = conn
            .prepare(
                "SELECT at, actor, text FROM event WHERE application_id = ?1 ORDER BY id DESC",
            )
            .map_err(db)?;
        let rows = query
            .query_map([id], |row| {
                Ok(Event {
                    at: row.get(0)?,
                    actor: row.get(1)?,
                    text: row.get(2)?,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    /// 같은 공고이거나, 이미 기록이 있는 같은 회사. 같은 공고, 지원한 기록 순으로 먼저 찾는다.
    pub fn duplicate(
        &self,
        company: &str,
        site: Site,
        external_id: Option<&str>,
    ) -> Result<Option<Application>> {
        let key = company_key(company);
        if key.is_empty() {
            return Err("회사 이름이 비어 있습니다".into());
        }
        self.conn()
            .query_row(
                &format!(
                    "{SELECT} WHERE (p.site = ?1 AND p.external_id = ?2) OR c.name_key = ?3
                     ORDER BY (p.site = ?1 AND p.external_id IS ?2) DESC, a.status = 'candidate', a.id LIMIT 1"
                ),
                params![site.id(), external_id, key],
                application,
            )
            .optional()
            .map_err(db)
    }

    /// 지원 기록을 더한다. 같은 회사가 이미 있으면 `force`가 아닌 한 거절한다. 같은 공고는 언제나 거절한다.
    pub fn add(&self, new: NewApplication, actor: &str, force: bool) -> Result<Application> {
        let external = filled(new.external_id);
        if let Some(found) = self.duplicate(&new.company, new.site, external.as_deref())? {
            let same =
                external.is_some() && found.site == new.site && found.external_id == external;
            if same || !force {
                return Err(format!(
                    "이미 있는 {}입니다: {} · {} · {}",
                    if same { "공고" } else { "회사" },
                    found.company,
                    found.site.label(),
                    found.status.label(),
                ));
            }
        }
        let status = new.status.unwrap_or(Status::Candidate);
        let applied_at = new.applied_at.as_deref().map(date).transpose()?.flatten();
        let deadline = new.deadline.as_deref().map(date).transpose()?.flatten();
        let url = filled(new.url).or_else(|| {
            external
                .as_deref()
                .and_then(|id| new.site.posting_url(id))
        });
        let id = {
            let mut conn = self.conn();
            let tx = conn.transaction().map_err(db)?;
            let company = company_row(&tx, &new.company, filled(new.size).as_deref())?;
            let existing: Option<i64> = match &external {
                Some(id) => tx
                    .query_row(
                        "SELECT id FROM posting WHERE site = ?1 AND external_id = ?2",
                        params![new.site.id(), id],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(db)?,
                None => None,
            };
            let posting = match existing {
                Some(id) => id,
                None => {
                    tx.execute(
                        "INSERT INTO posting (company_id, site, external_id) VALUES (?1, ?2, ?3)",
                        params![company, new.site.id(), external],
                    )
                    .map_err(db)?;
                    tx.last_insert_rowid()
                }
            };
            tx.execute(
                "UPDATE posting SET url = COALESCE(?2, url), title = COALESCE(?3, title),
                 deadline = COALESCE(?4, deadline), summary = COALESCE(?5, summary),
                 summary_at = CASE WHEN ?5 IS NULL THEN summary_at ELSE ?8 END,
                 fit = COALESCE(?6, fit), fit_reason = COALESCE(?7, fit_reason) WHERE id = ?1",
                params![
                    posting,
                    url,
                    filled(new.title),
                    deadline,
                    filled(new.summary),
                    new.fit.map(|fit| fit.clamp(0, 100)),
                    filled(new.fit_reason),
                    now()
                ],
            )
            .map_err(db)?;
            tx.execute(
                "INSERT INTO application (posting_id, status, draft, applied_at, resume_id, memo)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    posting,
                    status.id(),
                    new.draft,
                    applied_at,
                    new.resume,
                    filled(new.memo)
                ],
            )
            .map_err(db)?;
            let id = tx.last_insert_rowid();
            note(&tx, id, actor, &format!("{} 기록 추가", status.label()), None)?;
            tx.commit().map_err(db)?;
            id
        };
        self.application(id)
    }

    pub fn change(&self, id: i64, change: ApplicationChange, actor: &str) -> Result<Application> {
        let old = self.application(id)?;
        let mut applied_at = match change.applied_at.as_deref() {
            Some(text) => date(text)?,
            None => old.applied_at.clone(),
        };
        let deadline = match change.deadline.as_deref() {
            Some(text) => date(text)?,
            None => old.deadline.clone(),
        };
        let status = change.status.unwrap_or(old.status);
        // 화면이나 대화에서 지원했다고 바꾸면 그날이 지원일이다. 사이트에서 읽은 것은 날짜를 모르면 비워 둔다.
        if change.applied_at.is_none()
            && applied_at.is_none()
            && status == Status::Applied
            && old.status == Status::Candidate
            && actor != "sync"
        {
            applied_at = Some(today().format("%Y-%m-%d").to_string());
        }
        let keep = |new: Option<String>, old: Option<String>| {
            if new.is_some() { filled(new) } else { old }
        };
        let before = serde_json::json!({
            "status": old.status, "draft": old.draft, "applied_at": old.applied_at,
        })
        .to_string();
        let new_summary = change.summary.is_some();
        {
            let mut conn = self.conn();
            let tx = conn.transaction().map_err(db)?;
            tx.execute(
                "UPDATE application SET status = ?2, draft = ?3, applied_at = ?4, resume_id = ?5, memo = ?6
                 WHERE id = ?1",
                params![
                    id,
                    status.id(),
                    change.draft.unwrap_or(old.draft) && status == Status::Candidate,
                    applied_at,
                    change.resume.or(old.resume),
                    keep(change.memo, old.memo)
                ],
            )
            .map_err(db)?;
            tx.execute(
                "UPDATE posting SET title = ?2, deadline = ?3, summary = ?4, fit = ?5, fit_reason = ?6,
                 summary_at = CASE WHEN ?7 THEN ?8 ELSE summary_at END
                 WHERE id = (SELECT posting_id FROM application WHERE id = ?1)",
                params![
                    id,
                    keep(change.title, old.title),
                    deadline,
                    keep(change.summary, old.summary),
                    change.fit.map(|fit| fit.clamp(0, 100)).or(old.fit),
                    keep(change.fit_reason, old.fit_reason),
                    new_summary,
                    now()
                ],
            )
            .map_err(db)?;
            if let Some(size) = filled(change.size) {
                company_row(&tx, &old.company, Some(&size))?;
            }
            if status != old.status {
                let text = format!("{} → {}", old.status.label(), status.label());
                note(&tx, id, actor, &text, Some(&before))?;
            }
            tx.commit().map_err(db)?;
        }
        self.application(id)
    }

    /// 상태를 바꾸지 않는 기록 한 줄을 남긴다.
    pub fn record(&self, id: i64, actor: &str, text: &str) -> Result<()> {
        note(&self.conn(), id, actor, text, None)
    }

    /// 마지막 상태 변경을 되돌린다.
    pub fn undo(&self, id: i64) -> Result<Application> {
        {
            let mut conn = self.conn();
            let tx = conn.transaction().map_err(db)?;
            let (event, before): (i64, String) = tx
                .query_row(
                    "SELECT id, before FROM event WHERE application_id = ?1 AND before IS NOT NULL
                     ORDER BY id DESC LIMIT 1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(db)?
                .ok_or("되돌릴 상태 변경이 없습니다")?;
            let before: serde_json::Value =
                serde_json::from_str(&before).map_err(|error| error.to_string())?;
            tx.execute(
                "UPDATE application SET status = ?2, draft = ?3, applied_at = ?4 WHERE id = ?1",
                params![
                    id,
                    before["status"].as_str(),
                    before["draft"].as_bool(),
                    before["applied_at"].as_str()
                ],
            )
            .map_err(db)?;
            tx.execute("UPDATE event SET before = NULL WHERE id = ?1", [event])
                .map_err(db)?;
            note(&tx, id, "user", "상태 변경을 되돌림", None)?;
            tx.commit().map_err(db)?;
        }
        self.application(id)
    }

    /// 후보에서 뺀다. 지원서를 낸 기록은 지우지 않는다.
    pub fn remove(&self, id: i64) -> Result<()> {
        if self.application(id)?.status.submitted() {
            return Err("지원한 기록은 지우지 않습니다. 상태를 바꿔 주세요".into());
        }
        self.conn()
            .execute("DELETE FROM application WHERE id = ?1", [id])
            .map(drop)
            .map_err(db)
    }

    /// 공고 번호 없이 가져온 기록에 사이트에서 찾은 번호를 붙인다.
    pub fn link_posting(&self, id: i64, site: Site, external_id: &str) -> Result<()> {
        self.conn()
            .execute(
                "UPDATE OR IGNORE posting SET external_id = ?2, url = COALESCE(url, ?3)
                 WHERE id = (SELECT posting_id FROM application WHERE id = ?1) AND external_id IS NULL",
                params![id, external_id, site.posting_url(external_id)],
            )
            .map(drop)
            .map_err(db)
    }

    // ---- 공고 캐시 ----

    /// 저장해 둔 공고. 요약이 있으면 원문 대신 요약을 준다.
    pub fn cached(&self, site: Site, external_id: &str) -> Result<Option<Detail>> {
        self.conn()
            .query_row(
                "SELECT c.name, c.size, p.title, p.deadline, p.career, p.closed, COALESCE(p.summary, p.body), p.url
                 FROM posting p JOIN company c ON c.id = p.company_id
                 WHERE p.site = ?1 AND p.external_id = ?2 AND COALESCE(p.summary, p.body) IS NOT NULL",
                params![site.id(), external_id],
                |row| {
                    Ok(Detail {
                        company: row.get(0)?,
                        size: row.get(1)?,
                        title: row.get(2)?,
                        deadline: row.get(3)?,
                        career: row.get(4)?,
                        closed: row.get(5)?,
                        body: row.get(6)?,
                        url: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    })
                },
            )
            .optional()
            .map_err(db)
    }

    pub fn save_detail(&self, site: Site, external_id: &str, detail: &Detail) -> Result<()> {
        let deadline = detail.deadline.as_deref().and_then(|day| date(day).ok().flatten());
        let mut conn = self.conn();
        let tx = conn.transaction().map_err(db)?;
        let company = company_row(&tx, &detail.company, detail.size.as_deref())?;
        tx.execute(
            "INSERT INTO posting (company_id, site, external_id, url, title, deadline, career, closed, body, body_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(site, external_id) DO UPDATE SET url = COALESCE(url, ?4), title = COALESCE(title, ?5),
             deadline = COALESCE(?6, deadline), career = ?7, closed = ?8, body = ?9, body_at = ?10",
            params![
                company,
                site.id(),
                external_id,
                detail.url,
                detail.title,
                deadline,
                detail.career,
                detail.closed,
                detail.body,
                now()
            ],
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    // ---- 이력서 ----

    /// 폴더에서 찾은 파일을 버전으로 남긴다. 같은 이름이라도 내용이 바뀌면 새 버전이다.
    pub fn add_resume(&self, file: &ResumeFile) -> Result<bool> {
        let added = self
            .conn()
            .execute(
                "INSERT OR IGNORE INTO resume (name, label, path, sha, modified_at, text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    file.name,
                    file.label,
                    file.path,
                    file.sha,
                    file.modified_at,
                    file.text
                ],
            )
            .map_err(db)?;
        Ok(added > 0)
    }

    pub fn has_resume(&self, name: &str, sha: &str) -> bool {
        self.conn()
            .query_row(
                "SELECT 1 FROM resume WHERE name = ?1 AND sha = ?2",
                [name, sha],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn resumes(&self) -> Result<Vec<Resume>> {
        let chosen: Option<i64> = self.meta("resume").and_then(|text| text.parse().ok());
        let conn = self.conn();
        let mut query = conn
            .prepare(
                "SELECT r.id, r.name, r.label, r.path, r.modified_at, r.note,
                 (SELECT COUNT(*) FROM application a WHERE a.resume_id = r.id AND a.status NOT IN ('candidate', 'hold')),
                 (SELECT COUNT(*) FROM application a WHERE a.resume_id = r.id AND a.status IN ('passed', 'interview'))
                 FROM resume r ORDER BY r.modified_at DESC, r.id DESC",
            )
            .map_err(db)?;
        let rows = query
            .query_map([], |row| {
                Ok(Resume {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    label: row.get(2)?,
                    path: row.get(3)?,
                    modified_at: row.get(4)?,
                    note: row.get(5)?,
                    current: false,
                    applications: row.get(6)?,
                    replies: row.get(7)?,
                })
            })
            .map_err(db)?;
        let mut resumes: Vec<Resume> = rows.collect::<rusqlite::Result<_>>().map_err(db)?;
        // 고른 것이 없으면 가장 최근에 고친 파일이 기준이다.
        let current = chosen
            .filter(|id| resumes.iter().any(|resume| resume.id == *id))
            .or_else(|| resumes.first().map(|resume| resume.id));
        for resume in &mut resumes {
            resume.current = Some(resume.id) == current;
        }
        Ok(resumes)
    }

    pub fn resume_text(&self, id: i64) -> Result<Option<String>> {
        self.conn()
            .query_row("SELECT text FROM resume WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db)?
            .ok_or_else(|| format!("없는 이력서 버전입니다: {id}"))
    }

    pub fn change_resume(&self, id: i64, current: bool, note: Option<String>) -> Result<()> {
        self.resume_text(id)?;
        if note.is_some() {
            self.conn()
                .execute(
                    "UPDATE resume SET note = ?2 WHERE id = ?1",
                    params![id, filled(note)],
                )
                .map_err(db)?;
        }
        if current {
            self.set_meta("resume", &id.to_string())?;
        }
        Ok(())
    }

    /// 사이트에 올라간 이력서를 적는다. `resume`이 없으면 마지막 수정일만 고친다.
    pub fn set_site_resume(
        &self,
        site: Site,
        resume: Option<i64>,
        modified_at: Option<&str>,
    ) -> Result<()> {
        if let Some(id) = resume {
            self.resume_text(id)?;
        }
        self.conn()
            .execute(
                "INSERT INTO site_resume VALUES (?1, ?2, ?3, ?4) ON CONFLICT(site) DO UPDATE SET
                 resume_id = COALESCE(?2, resume_id), modified_at = COALESCE(?3, modified_at), checked_at = ?4",
                params![site.id(), resume, modified_at, now()],
            )
            .map(drop)
            .map_err(db)
    }

    pub(crate) fn site_resumes(&self, resumes: &[Resume]) -> Result<Vec<SiteResume>> {
        type Found = (Option<i64>, Option<String>, Option<String>);
        let conn = self.conn();
        let current = resumes
            .iter()
            .find(|resume| resume.current)
            .map(|resume| resume.id);
        Site::JOB_SITES
            .into_iter()
            .map(|site| {
                let found: Option<Found> = conn
                    .query_row(
                        "SELECT resume_id, modified_at, checked_at FROM site_resume WHERE site = ?1",
                        [site.id()],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()
                    .map_err(db)?;
                let (resume, modified_at, checked_at) = found.unwrap_or_default();
                let state = match (resume, current) {
                    (Some(resume), Some(current)) if resume == current => "ok",
                    (Some(_), _) => "stale",
                    _ => "unknown",
                };
                Ok(SiteResume {
                    site,
                    resume,
                    modified_at,
                    checked_at,
                    state: state.into(),
                })
            })
            .collect()
    }

    // ---- 분석 ----

    pub fn stats(&self) -> Result<Stats> {
        let applications = self.applications()?;
        let labels: BTreeMap<i64, String> = self
            .resumes()?
            .into_iter()
            .map(|resume| {
                let day = resume.modified_at.get(5..10).unwrap_or_default();
                (resume.id, format!("{} {day}", resume.label))
            })
            .collect();
        let today = today();
        let mut groups: [BTreeMap<String, Group>; 3] = Default::default();
        let (mut results, mut replies) = (0, 0);
        for item in applications.iter().filter(|item| item.status.submitted()) {
            let passed = matches!(item.status, Status::Passed | Status::Interview);
            let rejected = item.status == Status::Rejected;
            let silent = is_silent(item, today);
            results += usize::from(passed || rejected || silent);
            replies += usize::from(passed || rejected);
            let names = [
                role_kind(item.title.as_deref()).to_owned(),
                size_kind(item.size.as_deref()).to_owned(),
                item.resume
                    .and_then(|id| labels.get(&id).cloned())
                    .unwrap_or_else(|| "버전 모름".into()),
            ];
            for (map, name) in groups.iter_mut().zip(names) {
                let group = map.entry(name.clone()).or_insert_with(|| Group {
                    name,
                    ..Group::default()
                });
                group.applied += 1;
                group.passed += usize::from(passed);
                group.rejected += usize::from(rejected);
                group.silent += usize::from(silent);
            }
        }
        let [by_role, by_size, by_resume] = groups.map(|map| {
            let mut list: Vec<Group> = map.into_values().collect();
            list.sort_by_key(|group| std::cmp::Reverse(group.applied));
            list
        });
        Ok(Stats {
            results,
            replies,
            // 답이 하나도 없으면 견줄 것이 없다.
            enough: results >= ENOUGH_RESULTS && replies > 0,
            needed: ENOUGH_RESULTS,
            by_role,
            by_size,
            by_resume,
        })
    }

    pub fn add_insight(&self, body: &str, suggestion: &str) -> Result<()> {
        if body.trim().is_empty() || suggestion.trim().is_empty() {
            return Err("분석과 제안을 모두 적어야 합니다".into());
        }
        self.conn()
            .execute(
                "INSERT INTO insight (created_at, body, suggestion) VALUES (?1, ?2, ?3)",
                [now().as_str(), body.trim(), suggestion.trim()],
            )
            .map(drop)
            .map_err(db)
    }

    pub fn set_insight(&self, id: i64, state: &str) -> Result<()> {
        if !["open", "done", "skipped"].contains(&state) {
            return Err(format!("없는 상태입니다: {state}"));
        }
        let changed = self
            .conn()
            .execute(
                "UPDATE insight SET state = ?2 WHERE id = ?1",
                params![id, state],
            )
            .map_err(db)?;
        if changed == 0 {
            return Err(format!("없는 제안입니다: {id}"));
        }
        Ok(())
    }

    fn insights(&self) -> Result<Vec<Insight>> {
        let conn = self.conn();
        let mut query = conn
            .prepare(
                "SELECT id, created_at, body, suggestion, state FROM insight ORDER BY id DESC LIMIT 20",
            )
            .map_err(db)?;
        let rows = query
            .query_map([], |row| {
                Ok(Insight {
                    id: row.get(0)?,
                    created_at: row.get(1)?,
                    body: row.get(2)?,
                    suggestion: row.get(3)?,
                    state: row.get(4)?,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    // ---- 사이트 함수 사용량 ----

    pub fn count_use(&self, site: Site, action: &str, cached: bool, error: bool, tokens: u64, raw_tokens: u64) {
        let day = today().format("%Y-%m-%d").to_string();
        let result = self.conn().execute(
            "INSERT INTO site_use VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7) ON CONFLICT(day, site, action)
             DO UPDATE SET calls = calls + 1, cached = cached + ?4, errors = errors + ?5,
             tokens = tokens + ?6, raw_tokens = raw_tokens + ?7",
            params![
                day,
                site.id(),
                action,
                cached,
                error,
                tokens as i64,
                raw_tokens as i64
            ],
        );
        if let Err(error) = result {
            tracing::warn!(%error, "failed to count a job site call");
        }
    }

    /// 오늘까지 `days`일의 사이트 함수 사용량.
    pub fn site_use(&self, days: i64) -> Result<Vec<SiteUse>> {
        let from = (today() - chrono::Duration::days(days.max(1) - 1))
            .format("%Y-%m-%d")
            .to_string();
        let count = |row: &SqlRow<'_>, index| {
            row.get::<_, i64>(index).map(|value| value.max(0) as u64)
        };
        let conn = self.conn();
        let mut query = conn
            .prepare(
                "SELECT site, action, SUM(calls), SUM(cached), SUM(errors), SUM(tokens), SUM(raw_tokens)
                 FROM site_use WHERE day >= ?1 GROUP BY site, action ORDER BY SUM(tokens) DESC, site, action",
            )
            .map_err(db)?;
        let rows = query
            .query_map([from], |row| {
                let site: String = row.get(0)?;
                Ok(SiteUse {
                    site: Site::parse(&site).map_or(site, |site| site.label().to_owned()),
                    action: row.get(1)?,
                    calls: count(row, 2)?,
                    cached: count(row, 3)?,
                    errors: count(row, 4)?,
                    tokens: count(row, 5)?,
                    raw_tokens: count(row, 6)?,
                })
            })
            .map_err(db)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db)
    }

    // ---- 화면 ----

    pub fn overview(&self) -> Result<Overview> {
        let today = today();
        let applications = self.applications()?;
        let mut counts: BTreeMap<&'static str, usize> =
            Status::ALL.into_iter().map(|status| (status.id(), 0)).collect();
        let (mut closing, mut silent, mut soon_silent) = (Vec::new(), Vec::new(), Vec::new());
        for item in &applications {
            *counts.entry(item.status.id()).or_default() += 1;
            let passed = |day: &Option<String>| day.as_deref().and_then(|day| days_since(day, today));
            if item.status == Status::Candidate {
                let left = passed(&item.deadline).map(|days| -days);
                if item.draft || left.is_some_and(|left| (0..=DEADLINE_DAYS).contains(&left)) {
                    closing.push(item.id);
                }
            }
            if is_silent(item, today) {
                silent.push(item.id);
            } else if item.status == Status::Applied
                && passed(&item.applied_at).is_some_and(|days| days >= SILENT_DAYS - 3)
            {
                soon_silent.push(item.id);
            }
        }
        let resumes = self.resumes()?;
        let mut overview = Overview {
            today: today.format("%Y-%m-%d").to_string(),
            counts,
            closing,
            silent,
            soon_silent,
            sites: self.site_resumes(&resumes)?,
            resumes,
            resume_dir: self.meta(RESUME_DIR),
            insights: self.insights()?,
            stats: self.stats()?,
            synced_at: self.meta("synced_at"),
            last_sync: self
                .meta("last_sync")
                .and_then(|text| serde_json::from_str(&text).ok()),
            applications,
            asks: Vec::new(),
            upcoming: Vec::new(),
            done: self.done_recent()?,
        };
        (overview.asks, overview.upcoming) = self.asks(&overview);
        Ok(overview)
    }
}

pub(crate) fn is_silent(item: &Application, today: NaiveDate) -> bool {
    item.status == Status::Applied
        && item
            .applied_at
            .as_deref()
            .and_then(|day| days_since(day, today))
            .is_some_and(|days| days >= SILENT_DAYS)
}

/// 회사를 찾거나 만든다. 규모를 알면 채운다.
fn company_row(conn: &Connection, name: &str, size: Option<&str>) -> Result<i64> {
    let key = company_key(name);
    if key.is_empty() {
        return Err("회사 이름이 비어 있습니다".into());
    }
    conn.execute(
        "INSERT INTO company (name, name_key, size) VALUES (?1, ?2, ?3)
         ON CONFLICT(name_key) DO UPDATE SET size = COALESCE(?3, size)",
        params![name.trim(), key, size],
    )
    .map_err(db)?;
    conn.query_row("SELECT id FROM company WHERE name_key = ?1", [key], |row| {
        row.get(0)
    })
    .map_err(db)
}

fn note(
    conn: &Connection,
    application: i64,
    actor: &str,
    text: &str,
    before: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO event (application_id, at, actor, text, before) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![application, now(), actor, text, before],
    )
    .map(drop)
    .map_err(db)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn new(company: &str, site: Site, id: &str) -> NewApplication {
        NewApplication {
            company: company.into(),
            site,
            external_id: Some(id.into()),
            ..NewApplication::default()
        }
    }

    fn ago(days: i64) -> String {
        (today() - chrono::Duration::days(days))
            .format("%Y-%m-%d")
            .to_string()
    }

    #[test]
    fn company_names_match_across_sites() {
        for name in ["(주)가나다", "㈜ 가나다", "주식회사 가나다", "가나다(Ganada)", "가나다 "] {
            assert_eq!(company_key(name), "가나다", "{name}");
        }
        assert_eq!(company_key("AB 연구원"), "ab연구원");
        assert_ne!(company_key("가나다랩스"), "가나다");
    }

    #[test]
    fn the_same_company_on_another_site_is_refused_unless_forced() {
        let store = Store::in_memory().unwrap();
        store.add(new("가나다", Site::Wanted, "1"), "user", false).unwrap();
        let error = store
            .add(new("(주)가나다", Site::Saramin, "9"), "talk", false)
            .unwrap_err();
        assert!(error.contains("원티드"), "{error}");
        // 같은 공고는 강제로도 안 된다.
        assert!(store.add(new("다른이름", Site::Wanted, "1"), "talk", true).is_err());
        store.add(new("가나다", Site::Saramin, "9"), "user", true).unwrap();
        assert_eq!(store.applications().unwrap().len(), 2);
    }

    #[test]
    fn status_changes_are_recorded_and_undone() {
        let store = Store::in_memory().unwrap();
        let item = store.add(new("가나다", Site::Wanted, "1"), "user", false).unwrap();
        let change = ApplicationChange {
            status: Some(Status::Applied),
            ..ApplicationChange::default()
        };
        let changed = store.change(item.id, change, "user").unwrap();
        assert_eq!(changed.applied_at, Some(ago(0)));
        assert!(store.remove(item.id).is_err());
        let undone = store.undo(item.id).unwrap();
        assert_eq!((undone.status, undone.applied_at), (Status::Candidate, None));
        assert_eq!(store.events(item.id).unwrap().len(), 3);
        assert!(store.undo(item.id).is_err());
        store.remove(item.id).unwrap();
    }

    #[test]
    fn overview_finds_deadlines_and_silence() {
        let store = Store::in_memory().unwrap();
        let candidate = |company: &str, id: &str, left: i64| NewApplication {
            deadline: Some(ago(-left)),
            ..new(company, Site::Remember, id)
        };
        let near = store.add(candidate("가까움", "1", 2), "user", false).unwrap().id;
        store.add(candidate("지남", "2", -1), "user", false).unwrap();
        store.add(candidate("멀다", "3", 40), "user", false).unwrap();
        let applied = |company: &str, id: &str, days: i64| NewApplication {
            status: Some(Status::Applied),
            applied_at: Some(ago(days)),
            ..new(company, Site::Jobkorea, id)
        };
        let silent = store.add(applied("무응답", "4", 14), "import", false).unwrap().id;
        let soon = store.add(applied("곧", "5", 12), "import", false).unwrap().id;
        store.add(applied("방금", "6", 1), "import", false).unwrap();
        let view = store.overview().unwrap();
        assert_eq!(
            (view.closing, view.silent, view.soon_silent),
            (vec![near], vec![silent], vec![soon])
        );
        assert_eq!((view.counts["candidate"], view.counts["applied"]), (3, 3));
        assert_eq!(view.stats.results, 1);
        assert!(!view.stats.enough);
    }

    #[test]
    fn a_summary_replaces_the_cached_body() {
        let store = Store::in_memory().unwrap();
        let detail = Detail {
            company: "가나다".into(),
            body: "긴 원문".into(),
            title: Some("풀스택".into()),
            ..Detail::default()
        };
        assert!(store.cached(Site::Wanted, "7").unwrap().is_none());
        store.save_detail(Site::Wanted, "7", &detail).unwrap();
        assert_eq!(store.cached(Site::Wanted, "7").unwrap().unwrap().body, "긴 원문");
        let item = NewApplication {
            summary: Some("짧게".into()),
            fit: Some(180),
            ..new("가나다", Site::Wanted, "7")
        };
        let item = store.add(item, "talk", false).unwrap();
        assert_eq!((item.title.as_deref(), item.fit), (Some("풀스택"), Some(100)));
        assert_eq!(store.cached(Site::Wanted, "7").unwrap().unwrap().body, "짧게");
    }

    #[test]
    fn resume_versions_drive_the_site_checklist() {
        let store = Store::in_memory().unwrap();
        let file = |sha: &str, at: &str| ResumeFile {
            name: "이력서_Fullstack_20261215".into(),
            label: "Fullstack".into(),
            path: "x.pdf".into(),
            sha: sha.into(),
            modified_at: at.into(),
            text: Some("본문".into()),
        };
        let state = |store: &Store| {
            let sites = store.overview().unwrap().sites;
            sites.into_iter().find(|row| row.site == Site::Jobkorea).unwrap().state
        };
        assert!(store.add_resume(&file("a", "2026-12-15 10:00")).unwrap());
        assert!(!store.add_resume(&file("a", "2026-12-15 10:00")).unwrap());
        let first = store.resumes().unwrap()[0].id;
        assert_eq!(state(&store), "unknown");
        store.set_site_resume(Site::Jobkorea, Some(first), None).unwrap();
        assert_eq!(state(&store), "ok");
        // 같은 이름으로 덮어써도 새 버전이 되고, 올려 둔 사이트는 갱신 대상이 된다.
        assert!(store.add_resume(&file("b", "2026-12-16 16:02")).unwrap());
        assert_eq!(state(&store), "stale");
        store.change_resume(first, true, Some("첫 판".into())).unwrap();
        assert_eq!(state(&store), "ok");
    }

    #[test]
    fn groups_titles_and_sizes() {
        assert_eq!(role_kind(Some("Full-stack Engineer")), "풀스택");
        assert_eq!(role_kind(Some("AI 백엔드")), "AI");
        assert_eq!(role_kind(Some("HTML 퍼블리셔")), "그 밖");
        assert_eq!(role_kind(None), "직무 모름");
        assert_eq!(size_kind(Some("51~300명")), "30~200명");
        assert_eq!(size_kind(Some("1,200명")), "1000명 이상");
        assert_eq!(size_kind(Some("비공개")), "규모 모름");
    }
}
