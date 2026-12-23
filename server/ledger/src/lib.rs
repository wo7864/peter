//! 가계부: 삼성카드 카카오톡 알림을 PC 카카오톡 창 캡처+OCR로 읽어 SQLite에 쌓고 월별로 보여 준다.
//!
//! 알림은 중복 제거 키(날짜·시각·가맹점·금액·종류)로 한 번만 넣는다. OCR이 숫자를 틀렸는지는
//! 알림에 적힌 `누적` 금액으로 검산하고, 안 맞거나 비정상적으로 크면 `suspect`로 표시해 사용자가 고치게 한다.

mod capture;
mod edit;
mod gaps;
mod merchant;
mod parse;
mod query;
mod report;
mod review;
mod settle;
mod tools;

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use chrono::{Datelike, Local, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use capture::Capture;
pub use gaps::unread_sentence;
pub use edit::{Batch, Change, FALLBACK_CATEGORY, Edit, Undone, Unlabeled};
pub use parse::{Kind, Parse, Parsed, parse_lines};
pub use report::{CategorySum, Filter, Summary};
pub use review::{Guess, Review};
pub use settle::{Analyst, CategoryLine, ChartSeries, Facts, Notable, Report, ReportChart, plain_analysis, seoul_today};
pub use tools::{month_note, toolset, won};

/// 지난 기록을 한 번 훑을 때 올라갈 최대 쪽 수. 맨 위에 닿으면 거기서 멈춘다.
pub const BACKFILL_PAGES: u32 = 300;
/// 한 번에 새 내역이 여럿이면 더 읽는 쪽 수.
const ADAPTIVE_PAGES: u32 = 6;
/// 못 읽던 시간이 끝난 뒤 그 사이 알림을 찾느라 올라갈 최대 쪽 수.
const GAP_PAGES: u32 = 40;

/// 한 건이 이 금액을 넘으면 OCR 오독일 수 있어 확인을 요청한다.
const SUSPECT_AMOUNT: i64 = 3_000_000;

/// 가계부 설정.
#[derive(Debug, Clone)]
pub struct Config {
    /// 읽을 채팅방 창 제목에 들어 있어야 하는 글자.
    pub chat_title: String,
    /// 자동으로 읽는 간격. 0이면 자동으로 읽지 않는다.
    pub interval: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            chat_title: "삼성카드".into(),
            interval: Duration::from_secs(180),
        }
    }
}

/// 결제 내역 한 건.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transaction {
    pub id: String,
    /// `YYYY-MM-DD HH:MM`
    pub occurred_at: String,
    pub merchant: String,
    /// 늘 양수. 취소는 `kind`로 구분한다.
    pub amount: i64,
    /// `approval` · `cancel`
    pub kind: String,
    pub card: Option<String>,
    pub installment: Option<String>,
    pub cumulative: Option<i64>,
    /// 금액을 확인해야 하면 이유, 아니면 `None`.
    pub suspect: Option<String>,
    pub category: Option<String>,
    pub memo: Option<String>,
}

impl Transaction {
    /// 지출에 더할 값. 취소는 뺀다.
    pub fn signed(&self) -> i64 {
        if self.kind == "cancel" { -self.amount } else { self.amount }
    }

    /// 대화에서 쓰는 줄인 id.
    pub fn short_id(&self) -> &str {
        self.id.get(..8).unwrap_or(&self.id)
    }
}

/// [`row`]가 읽는 열.
const COLUMNS: &str =
    "id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, category, memo";

/// 내역을 고치는 요청. 금액을 고치면 확인 표시가 풀린다.
#[derive(Debug, Default, Deserialize)]
pub struct Update {
    pub amount: Option<i64>,
    pub merchant: Option<String>,
    pub category: Option<String>,
    pub memo: Option<String>,
}

/// 하루치 합계.
#[derive(Debug, Serialize)]
pub struct Day {
    pub date: String,
    pub spent: i64,
    pub items: Vec<Transaction>,
}

/// 한 달 화면에 필요한 값.
#[derive(Debug, Serialize)]
pub struct MonthView {
    pub month: String,
    /// 승인 합계에서 취소 합계를 뺀 지출.
    pub spent: i64,
    pub count: usize,
    pub suspect_count: usize,
    pub days: Vec<Day>,
    /// 이 달에 채팅방을 읽지 못한 시간들. 있으면 빠진 결제가 있을 수 있다.
    pub unread: Vec<String>,
}

/// 마지막으로 읽은 결과.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    pub chat_title: String,
    pub auto_interval_secs: u64,
    pub last_scan_at: Option<String>,
    /// `ok` · `not_found` · `minimized` · `error`
    pub last_result: Option<String>,
    pub last_message: Option<String>,
    pub last_added: usize,
    /// 새 가맹점 자동 분류가 실패한 이유. 성공하면 비운다.
    pub label_error: Option<String>,
}

/// 한 번 읽은 결과.
#[derive(Debug, Serialize)]
pub struct ScanReport {
    pub result: String,
    pub message: Option<String>,
    pub found: usize,
    pub added: usize,
    pub skipped: usize,
    /// 읽은 화면에서 가장 오래된 알림 시각(`YYYY-MM-DD HH:MM`).
    #[serde(skip)]
    pub oldest: Option<String>,
}

pub struct Ledger {
    conn: Mutex<Connection>,
    status: Mutex<Status>,
    config: Config,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

type Result<T> = std::result::Result<T, String>;

fn db(error: rusqlite::Error) -> String {
    format!("가계부 DB 오류: {error}")
}

impl Ledger {
    pub fn open(path: &Path, config: Config) -> Result<Self> {
        let conn = Connection::open(path).map_err(db)?;
        Self::with_connection(conn, config)
    }

    /// 테스트용: 파일 없이 메모리에만 둔다.
    pub fn in_memory(config: Config) -> Result<Self> {
        Self::with_connection(Connection::open_in_memory().map_err(db)?, config)
    }

    fn with_connection(conn: Connection, config: Config) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ledger_tx (
                id TEXT PRIMARY KEY,
                occurred_at TEXT NOT NULL,
                merchant TEXT NOT NULL,
                amount INTEGER NOT NULL,
                kind TEXT NOT NULL,
                card TEXT,
                installment TEXT,
                cumulative INTEGER,
                suspect TEXT,
                category TEXT,
                memo TEXT,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS ledger_tx_time ON ledger_tx(occurred_at);
            CREATE TABLE IF NOT EXISTS ledger_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            -- 가맹점 분류 규칙(`rule`)과 상담에 쓸 사용자 정보(`profile`).
            CREATE TABLE IF NOT EXISTS ledger_note (
                kind TEXT NOT NULL,
                target TEXT NOT NULL,
                value TEXT NOT NULL,
                PRIMARY KEY (kind, target)
            );
            -- 쓸 수 있는 분류. 대화로 더하고 고치고 지운다.
            CREATE TABLE IF NOT EXISTS ledger_category (
                name TEXT PRIMARY KEY,
                position INTEGER NOT NULL
            );
            -- 되돌리기용 변경 기록. `before`·`after`는 JSON이다.
            CREATE TABLE IF NOT EXISTS ledger_batch (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                actor TEXT NOT NULL,
                undone_at TEXT
            );
            CREATE TABLE IF NOT EXISTS ledger_edit (
                batch TEXT NOT NULL,
                seq INTEGER NOT NULL,
                kind TEXT NOT NULL,
                target TEXT NOT NULL,
                before TEXT NOT NULL,
                after TEXT NOT NULL,
                reason TEXT,
                PRIMARY KEY (batch, seq)
            );",
        )
        .map_err(db)?;
        let has_deleted = conn
            .prepare("SELECT 1 FROM pragma_table_info('ledger_tx') WHERE name='deleted_at'")
            .map_err(db)?
            .exists([])
            .map_err(db)?;
        if !has_deleted {
            conn.execute("ALTER TABLE ledger_tx ADD COLUMN deleted_at TEXT", []).map_err(db)?;
        }
        settle::init(&conn)?;
        gaps::init(&conn)?;
        edit::seed_categories(&conn)?;
        recheck(&conn)?;
        let status = Status {
            chat_title: config.chat_title.clone(),
            auto_interval_secs: config.interval.as_secs(),
            ..Status::default()
        };
        Ok(Self {
            conn: Mutex::new(conn),
            status: Mutex::new(status),
            config,
        })
    }

    /// 서버를 껐다 켜도 남길 작은 값.
    pub fn meta(&self, key: &str) -> Option<String> {
        lock(&self.conn)
            .query_row("SELECT value FROM ledger_meta WHERE key=?1", [key], |row| row.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str) {
        if let Err(error) = lock(&self.conn).execute("INSERT OR REPLACE INTO ledger_meta (key, value) VALUES (?1, ?2)", [key, value]) {
            tracing::warn!(%error, key, "failed to save a ledger value");
        }
    }

    pub fn set_label_error(&self, error: Option<String>) {
        lock(&self.status).label_error = error;
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// `YYYY-MM` 달의 내역과 합계.
    pub fn month(&self, month: &str) -> Result<MonthView> {
        if NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").is_err() {
            return Err(format!("월 형식이 잘못됐습니다: {month}"));
        }
        let conn = lock(&self.conn);
        let mut statement = conn
            .prepare(&format!(
                "SELECT {COLUMNS} FROM ledger_tx
                 WHERE substr(occurred_at, 1, 7) = ?1 AND deleted_at IS NULL ORDER BY occurred_at DESC, id"
            ))
            .map_err(db)?;
        let items = statement
            .query_map([month], row)
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let spent = items.iter().map(Transaction::signed).sum();
        let suspect_count = items.iter().filter(|item| item.suspect.is_some()).count();
        let count = items.len();
        let mut days: Vec<Day> = Vec::new();
        for item in items {
            let date = item.occurred_at.chars().take(10).collect::<String>();
            match days.last_mut() {
                Some(day) if day.date == date => {
                    day.spent += item.signed();
                    day.items.push(item);
                }
                _ => days.push(Day {
                    date,
                    spent: item.signed(),
                    items: vec![item],
                }),
            }
        }
        Ok(MonthView {
            month: month.to_string(),
            spent,
            count,
            suspect_count,
            days,
            unread: month_unread(&conn, month),
        })
    }

    pub fn update(&self, id: &str, update: Update) -> Result<Transaction> {
        self.apply(
            "user",
            &[Change::Update {
                ids: vec![id.to_owned()],
                amount: update.amount,
                merchant: update.merchant,
                category: update.category,
                memo: update.memo,
                occurred_at: None,
                kind: None,
                reason: None,
            }],
        )?;
        get(&lock(&self.conn), id)?.map(|(item, _)| item).ok_or_else(|| "내역을 찾을 수 없습니다".into())
    }

    /// 지운 것으로 표시한다. 되돌릴 수 있고, 채팅방을 다시 읽어도 되살아나지 않는다.
    pub fn delete(&self, id: &str) -> Result<()> {
        self.apply("user", &[Change::Delete { ids: vec![id.to_owned()], reason: None }])?;
        Ok(())
    }

    /// OCR 줄에서 알림을 읽어 새 것만 넣는다(한 쪽).
    pub fn ingest(&self, lines: &[String]) -> Result<ScanReport> {
        self.ingest_pages(std::slice::from_ref(&lines.to_vec()))
    }

    /// 화면 여러 쪽(첫 쪽이 최신)에서 알림을 읽어 새 것만 넣는다. 오래된 것부터 넣어야 누적 검산이 앞 내역을 본다.
    pub fn ingest_pages(&self, pages: &[Vec<String>]) -> Result<ScanReport> {
        let now = Local::now();
        let conn = lock(&self.conn);
        let mut parsed = Vec::new();
        let mut skipped = 0;
        for page in pages {
            let parse = parse_lines(page);
            skipped += parse.skipped;
            parsed.extend(parse.items);
        }
        let today = now.date_naive();
        parsed.sort_by_key(|item| (year_for(item.month, today), item.month, item.day, item.hour, item.minute));
        let found = parsed.len();
        let oldest = parsed.first().map(|item| {
            format!("{:04}-{:02}-{:02} {:02}:{:02}", year_for(item.month, today), item.month, item.day, item.hour, item.minute)
        });
        let mut added = 0;
        let created_at = now.format("%Y-%m-%d %H:%M:%S").to_string();
        for mut item in parsed {
            // 화면 가장자리에 잘린 알림은 가맹점이 비어 있다. 다음 쪽·다음 읽기에서 온전히 읽히면 그때 넣는다.
            if item.merchant.is_empty() {
                skipped += 1;
                continue;
            }
            item.merchant = merchant::correct(&conn, &item.merchant)?;
            if insert(&conn, &item, today, &created_at)? {
                added += 1;
            }
        }
        recheck(&conn)?;
        Ok(ScanReport {
            result: "ok".into(),
            message: None,
            found,
            added,
            skipped,
            oldest,
        })
    }

    /// 채팅방 창을 지금 읽는다. `pages`쪽만큼 위로 스크롤하며 읽는다(1이면 맨 아래 화면만).
    /// 한 번에 새 내역이 여럿 들어오면 더 위쪽도 이어서 읽는다.
    pub async fn scan(&self, pages: u32) -> ScanReport {
        let mut report = self.scan_pages(pages.max(1)).await;
        if pages <= 1 && report.result == "ok" && report.found >= 2 && report.added >= 2 {
            let deeper = self.scan_pages(ADAPTIVE_PAGES).await;
            if deeper.result == "ok" {
                report = ScanReport {
                    added: report.added + deeper.added,
                    found: deeper.found,
                    skipped: deeper.skipped,
                    ..deeper
                };
            }
        }
        // 못 읽던 시간이 끝났으면 그 사이 알림을 위쪽까지 훑어 채운다. 구간 시작까지 닿지 못하면 구간을 남겨 "확인 필요"로 둔다.
        if let Some(start) = self.note_read(report.result == "ok") {
            for pages in [ADAPTIVE_PAGES, GAP_PAGES] {
                let deeper = self.scan_pages(pages).await;
                if deeper.result != "ok" {
                    break;
                }
                report.added += deeper.added;
                if deeper.oldest.as_deref().is_some_and(|oldest| oldest <= &start[..16]) {
                    self.resolve_gaps(&start[..16]);
                    break;
                }
            }
        }
        let mut status = lock(&self.status);
        status.last_scan_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
        status.last_result = Some(report.result.clone());
        status.last_message = report.message.clone();
        status.last_added = report.added;
        report
    }

    /// 사용자가 "열기"를 눌렀을 때만 부른다. 수집기·정산은 부르지 않는다.
    pub async fn open_chat(&self) -> std::result::Result<(), String> {
        capture::open_chat(&self.config.chat_title).await
    }

    async fn scan_pages(&self, pages: u32) -> ScanReport {
        match capture::read_chat(&self.config.chat_title, pages).await {
            Ok(Capture::Pages(pages)) => self.ingest_pages(&pages).unwrap_or_else(failed),
            Ok(Capture::NotFound(_)) => ScanReport {
                result: "not_found".into(),
                message: Some(format!("'{}' 채팅방 창이 열려 있지 않습니다", self.config.chat_title)),
                found: 0,
                added: 0,
                skipped: 0,
                oldest: None,
            },
            Ok(Capture::Minimized(_) | Capture::Opened) => ScanReport {
                result: "minimized".into(),
                message: Some("채팅방 창이 최소화돼 있습니다".into()),
                found: 0,
                added: 0,
                skipped: 0,
                oldest: None,
            },
            Err(message) => failed(message),
        }
    }

    /// 간격마다 채팅방을 읽는다. 간격이 0이면 곧바로 끝난다.
    pub async fn run(self: Arc<Self>) {
        if self.config.interval.is_zero() {
            return;
        }
        // 처음 한 번은 지난 기록까지 훑는다.
        if self.meta("backfilled").is_none() {
            let report = self.scan(BACKFILL_PAGES).await;
            tracing::info!(result = %report.result, added = report.added, "ledger backfill");
            if report.result == "ok" {
                self.set_meta("backfilled", "1");
            }
        }
        let mut tick = tokio::time::interval(self.config.interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let report = self.scan(1).await;
            if report.added > 0 || report.result == "error" {
                tracing::info!(result = %report.result, added = report.added, message = ?report.message, "ledger scan");
            }
        }
    }
}

fn failed(message: String) -> ScanReport {
    ScanReport {
        result: "error".into(),
        message: Some(message),
        found: 0,
        added: 0,
        skipped: 0,
        oldest: None,
    }
}

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Transaction> {
    Ok(Transaction {
        id: row.get(0)?,
        occurred_at: row.get(1)?,
        merchant: row.get(2)?,
        amount: row.get(3)?,
        kind: row.get(4)?,
        card: row.get(5)?,
        installment: row.get(6)?,
        cumulative: row.get(7)?,
        suspect: row.get(8)?,
        category: row.get(9)?,
        memo: row.get(10)?,
    })
}

/// 내역과, 지우지 않은 것인지.
fn get(conn: &Connection, id: &str) -> Result<Option<(Transaction, bool)>> {
    conn.query_row(
        &format!("SELECT {COLUMNS}, deleted_at IS NULL FROM ledger_tx WHERE id=?1"),
        [id],
        |found| Ok((row(found)?, found.get(11)?)),
    )
    .optional()
    .map_err(db)
}

/// 알림에 연도가 없어서, 오늘보다 미래의 월이면 작년으로 본다.
fn year_for(month: u32, today: NaiveDate) -> i32 {
    if month > today.month() { today.year() - 1 } else { today.year() }
}

fn key(occurred_at: &str, amount: i64, kind: &str) -> String {
    // 가맹점 글자는 OCR이 읽을 때마다 달라질 수 있어 키에 넣지 않는다.
    let text = format!("{occurred_at}|{amount}|{kind}");
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().take(10).map(|byte| format!("{byte:02x}")).collect()
}

/// 새 알림이면 넣고 `true`. 이미 있으면 `false`.
fn insert(conn: &Connection, parsed: &Parsed, today: NaiveDate, created_at: &str) -> Result<bool> {
    let occurred_at = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        year_for(parsed.month, today),
        parsed.month,
        parsed.day,
        parsed.hour,
        parsed.minute
    );
    let kind = parsed.kind.as_str().to_owned();
    let mut item = Transaction {
        id: key(&occurred_at, parsed.amount, &kind),
        occurred_at,
        merchant: parsed.merchant.clone(),
        amount: parsed.amount,
        kind,
        card: parsed.card.clone(),
        installment: parsed.installment.clone(),
        cumulative: parsed.cumulative,
        suspect: None,
        category: None,
        memo: None,
    };
    item.suspect = check(conn, &item)?;
    if let Some((existing, live)) = get(conn, &item.id)? {
        // 가장자리에 잘려 누적 금액 없이 저장됐던 내역이 온전히 읽히면 채워 넣는다.
        if live && existing.cumulative.is_none() && item.cumulative.is_some() {
            // 사람이나 대화가 고친 내역은 이름과 확인 표시를 그대로 둔다.
            let edited = conn
                .prepare("SELECT 1 FROM ledger_edit WHERE kind='tx' AND target=?1")
                .map_err(db)?
                .exists([&item.id])
                .map_err(db)?;
            let filled = Transaction {
                card: item.card,
                installment: item.installment,
                cumulative: item.cumulative,
                merchant: if edited { existing.merchant.clone() } else { item.merchant },
                suspect: if edited { existing.suspect.clone() } else { item.suspect },
                ..existing
            };
            edit::save(conn, &filled, true)?;
        }
        return Ok(false);
    }
    // 금액을 고친 내역, 또는 같은 알림을 다른 숫자로 잘못 읽었던 내역.
    let same = conn
        .query_row(
            &format!(
                "SELECT {COLUMNS}, deleted_at IS NULL FROM ledger_tx
                 WHERE occurred_at=?1 AND kind=?2 AND (amount=?3 OR cumulative=?4) ORDER BY amount=?3 DESC LIMIT 1"
            ),
            params![item.occurred_at, item.kind, item.amount, item.cumulative],
            |found| Ok((row(found)?, found.get::<_, bool>(11)?)),
        )
        .optional()
        .map_err(db)?;
    if let Some((existing, live)) = same {
        // 이번에는 누적 금액과 맞게 읽혔으면 바로잡는다.
        if live && existing.suspect.is_some() && existing.amount != item.amount && item.suspect.is_none() {
            let fixed = Transaction { amount: item.amount, suspect: None, ..existing.clone() };
            edit::correct(conn, &existing, &fixed, "다시 읽은 금액")?;
        }
        return Ok(false);
    }
    item.category = edit::category_for(conn, &item)?;
    conn.execute(
        "INSERT INTO ledger_tx (id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, category, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            item.id,
            item.occurred_at,
            item.merchant,
            item.amount,
            item.kind,
            item.card,
            item.installment,
            item.cumulative,
            item.suspect,
            item.category,
            created_at
        ],
    )
    .map_err(db)?;
    Ok(true)
}

/// 누적 검산 때문에 확인 표시가 붙었지만, 빠졌던 앞 내역이 채워지는 등 이제는 맞는 내역.
/// 사용자가 금액을 고친 내역(표시 없음)은 보지 않는다.
fn proved(conn: &Connection) -> Result<Vec<Transaction>> {
    let rows = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM ledger_tx WHERE deleted_at IS NULL
               AND (suspect LIKE '앞 내역과 누적%' OR suspect LIKE '누적 금액%') ORDER BY occurred_at"
        ))
        .map_err(db)?
        .query_map([], row)
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    let mut proved = Vec::new();
    for item in rows {
        if check(conn, &item)?.is_none() {
            proved.push(item);
        }
    }
    Ok(proved)
}

fn recheck(conn: &Connection) -> Result<()> {
    for item in proved(conn)? {
        conn.execute("UPDATE ledger_tx SET suspect=NULL WHERE id=?1", [&item.id]).map_err(db)?;
    }
    Ok(())
}

/// OCR 오독 검산. 이상하면 이유를 돌려준다.
fn check(conn: &Connection, item: &Transaction) -> Result<Option<String>> {
    Ok(review::review(conn, item)?.map(|found| found.reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ledger() -> Ledger {
        let conn = Connection::open_in_memory().unwrap();
        Ledger::with_connection(conn, Config::default()).unwrap()
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    const SAMPLE: &str = "승인\n12,000원 일시불\n12/13 20:30\n스타벅스\n누적 150,000원\n승인\n30,000원 일시불\n12/13 21:00\nCU\n누적 180,000원";

    #[test]
    fn dedupes_repeated_scans() {
        let ledger = ledger();
        let first = ledger.ingest(&lines(SAMPLE)).unwrap();
        assert_eq!((first.found, first.added), (2, 2));
        let again = ledger.ingest(&lines(SAMPLE)).unwrap();
        assert_eq!((again.found, again.added), (2, 0));
    }

    #[test]
    fn flags_amount_that_breaks_cumulative() {
        let ledger = ledger();
        // 두 번째 금액을 3,000원으로 잘못 읽었다: 150,000 + 3,000 ≠ 180,000.
        let wrong = SAMPLE.replace("30,000원", "3,000원");
        ledger.ingest(&lines(&wrong)).unwrap();
        let conn = lock(&ledger.conn);
        let suspects: i64 = conn.query_row("SELECT COUNT(*) FROM ledger_tx WHERE suspect IS NOT NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(suspects, 1);
    }

    #[test]
    fn editing_amount_clears_flag_and_month_sums() {
        let ledger = ledger();
        let wrong = SAMPLE.replace("30,000원", "3,000원");
        ledger.ingest(&lines(&wrong)).unwrap();
        let id: String = {
            let conn = lock(&ledger.conn);
            conn.query_row("SELECT id FROM ledger_tx WHERE suspect IS NOT NULL", [], |r| r.get(0)).unwrap()
        };
        let fixed = ledger.update(&id, Update { amount: Some(30_000), ..Update::default() }).unwrap();
        assert!(fixed.suspect.is_none());
        let month = fixed.occurred_at[..7].to_string();
        let view = ledger.month(&month).unwrap();
        assert_eq!(view.spent, 42_000);
        assert_eq!(view.suspect_count, 0);
    }

    fn at(date: &str, merchant: &str, amount: &str, total: &str) -> String {
        format!("승인\n{amount}원 일시불\n{date}\n{merchant}\n누적 {total}원\n")
    }

    fn all(ledger: &Ledger) -> Vec<Transaction> {
        ledger.search(&Filter::default()).unwrap()
    }

    fn one(ledger: &Ledger, merchant: &str) -> Transaction {
        all(ledger).into_iter().find(|item| item.merchant == merchant).unwrap()
    }

    fn change(value: serde_json::Value) -> Change {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn deleted_rows_stay_deleted_after_a_rescan_and_can_come_back() {
        let ledger = ledger();
        ledger.ingest(&lines(SAMPLE)).unwrap();
        let before = all(&ledger);
        ledger.delete(&one(&ledger, "CU").id).unwrap();
        ledger.ingest(&lines(SAMPLE)).unwrap();
        assert_eq!(all(&ledger).len(), 1);
        let batch = ledger.recent_batches(1).unwrap().remove(0);
        ledger.undo(&batch).unwrap();
        assert_eq!(all(&ledger), before);
        assert!(ledger.undo(&batch).is_err());
    }

    #[test]
    fn rescans_do_not_duplicate_or_overwrite_edited_rows() {
        let ledger = ledger();
        let wrong = SAMPLE.replace("30,000원", "3,000원");
        ledger.ingest(&lines(&wrong)).unwrap();
        ledger.update(&one(&ledger, "CU").id, Update { amount: Some(30_000), merchant: Some("편의점".into()), ..Update::default() }).unwrap();
        // 같은 알림을 잘못된 숫자로도, 맞는 숫자로도 다시 읽는다.
        ledger.ingest(&lines(&wrong)).unwrap();
        ledger.ingest(&lines(SAMPLE)).unwrap();
        let items = all(&ledger);
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].merchant.as_str(), items[0].amount), ("편의점", 30_000));
    }

    #[test]
    fn a_better_rescan_corrects_a_flagged_amount() {
        let ledger = ledger();
        ledger.ingest(&lines(&SAMPLE.replace("30,000원", "3,000원"))).unwrap();
        ledger.ingest(&lines(SAMPLE)).unwrap();
        let item = one(&ledger, "CU");
        assert_eq!((all(&ledger).len(), item.amount, item.suspect), (2, 30_000, None));
    }

    #[test]
    fn suggests_the_amount_from_the_totals_and_accepts_it() {
        let ledger = ledger();
        let text = [at("12/01 10:00", "가게", "10,000", "10,000"), at("12/02 10:00", "마트", "1,860", "28,600"), at("12/03 10:00", "서점", "5,000", "33,600")].concat();
        ledger.ingest(&lines(&text)).unwrap();
        let (item, found) = ledger.suspects().unwrap().remove(0);
        let found = found.unwrap();
        assert_eq!((found.guess, found.expected, found.confirmed), (Guess::Misread, Some(18_600), true));
        let batch = ledger.apply("agent", &[change(serde_json::json!({"op": "accept", "ids": [item.short_id()]}))]).unwrap().unwrap();
        assert_eq!(batch.delta, 16_740);
        assert_eq!(one(&ledger, "마트").amount, 18_600);
        ledger.undo(&batch.id).unwrap();
        assert_eq!(one(&ledger, "마트"), item);
    }

    #[test]
    fn a_misread_total_or_unknown_card_is_not_flagged() {
        let ledger = ledger();
        // 가운데 알림은 누적만 틀렸다. 앞뒤를 이으면 금액은 맞다.
        let text = [at("12/01 10:00", "가게", "10,000", "10,000"), at("12/02 10:00", "마트", "5,000", "75,000"), at("12/03 10:00", "서점", "5,000", "20,000")].concat();
        ledger.ingest(&lines(&text)).unwrap();
        assert_eq!(ledger.suspects().unwrap().len(), 0);
        let card = "승인 삼성1234\n1,000원 일시불\n12/04 10:00\n약국\n누적 21,000원";
        ledger.ingest(&lines(card)).unwrap();
        assert_eq!(one(&ledger, "약국").card.as_deref(), Some("1234"));
        assert_eq!(ledger.suspects().unwrap().len(), 0);
    }

    #[test]
    fn adding_the_missing_payment_clears_the_next_flag() {
        let ledger = ledger();
        let text = [at("12/01 10:00", "가게", "10,000", "10,000"), at("12/02 10:00", "마트", "5,000", "95,000")].concat();
        ledger.ingest(&lines(&text)).unwrap();
        assert_eq!(ledger.suspects().unwrap()[0].1.as_ref().unwrap().guess, Guess::Missing);
        let when = format!("{}-12-01 12:00", &one(&ledger, "가게").occurred_at[..4]);
        let add = change(serde_json::json!({"op": "add", "occurred_at": when, "merchant": "알 수 없음", "amount": 80000}));
        ledger.apply("agent", std::slice::from_ref(&add)).unwrap();
        assert_eq!(ledger.suspects().unwrap().len(), 0);
        assert!(ledger.apply("agent", &[add]).is_err());
        assert_eq!(all(&ledger).len(), 3);
        // 되돌리면 풀렸던 확인 표시도 돌아온다.
        ledger.undo(&ledger.recent_batches(1).unwrap()[0]).unwrap();
        assert_eq!((all(&ledger).len(), ledger.suspects().unwrap().len()), (2, 1));
    }

    #[test]
    fn labels_cover_old_and_new_rows_and_undo_restores_the_rule() {
        let ledger = ledger();
        ledger.ingest(&lines(&at("12/01 10:00", "한솔 마트", "10,000", "10,000"))).unwrap();
        let label = |category: &str| [change(serde_json::json!({"op": "label", "merchant": "한솔마트", "category": category}))];
        assert!(ledger.apply("agent", &label("없는분류")).is_err());
        let batch = ledger.apply("agent", &label("장보기")).unwrap().unwrap();
        ledger.ingest(&lines(&at("12/02 10:00", "한솔마트", "2,000", "12,000"))).unwrap();
        assert!(all(&ledger).iter().all(|item| item.category.as_deref() == Some("장보기")));
        assert_eq!(ledger.unlabeled().unwrap().len(), 0);
        ledger.undo(&batch.id).unwrap();
        ledger.ingest(&lines(&at("12/03 10:00", "한솔마트", "3,000", "15,000"))).unwrap();
        assert_eq!(all(&ledger)[0].category, None);
    }

    #[test]
    fn categories_can_be_added_renamed_removed_and_undone() {
        let ledger = ledger();
        ledger.ingest(&lines(&at("12/01 10:00", "한솔 마트", "10,000", "10,000"))).unwrap();
        let names = |ledger: &Ledger| ledger.categories().unwrap().into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names(&ledger).len(), 10);
        let run = |value: serde_json::Value| ledger.apply("agent", &[change(value)]);
        run(serde_json::json!({"op": "add_category", "name": "놀이"})).unwrap();
        assert!(run(serde_json::json!({"op": "add_category", "name": "놀이"})).is_err());
        assert!(run(serde_json::json!({"op": "add_category", "name": "미분류"})).is_err());
        assert_eq!(names(&ledger).last().unwrap(), "놀이");
        run(serde_json::json!({"op": "label", "merchant": "한솔마트", "category": "놀이"})).unwrap();
        let renamed = run(serde_json::json!({"op": "rename_category", "name": "놀이", "to": "오락"})).unwrap().unwrap();
        assert_eq!(all(&ledger)[0].category.as_deref(), Some("오락"));
        ledger.ingest(&lines(&at("12/02 10:00", "한솔마트", "2,000", "12,000"))).unwrap();
        assert!(all(&ledger).iter().all(|item| item.category.as_deref() == Some("오락")));
        let removed = run(serde_json::json!({"op": "remove_category", "name": "오락"})).unwrap().unwrap();
        assert!(all(&ledger).iter().all(|item| item.category.as_deref() == Some("기타")));
        assert!(!names(&ledger).contains(&"오락".to_owned()));
        assert!(run(serde_json::json!({"op": "remove_category", "name": "기타"})).is_err());
        assert!(run(serde_json::json!({"op": "rename_category", "name": "기타", "to": "나머지"})).is_err());
        ledger.undo(&removed.id).unwrap();
        assert!(names(&ledger).contains(&"오락".to_owned()));
        assert!(all(&ledger).iter().filter(|item| item.category.as_deref() == Some("오락")).count() >= 1);
        ledger.undo(&renamed.id).unwrap();
        assert!(names(&ledger).contains(&"놀이".to_owned()) && !names(&ledger).contains(&"오락".to_owned()));
    }

    #[test]
    fn a_failed_change_saves_nothing() {
        let ledger = ledger();
        ledger.ingest(&lines(SAMPLE)).unwrap();
        let before = all(&ledger);
        let changes = [
            change(serde_json::json!({"op": "delete", "ids": [before[0].id]})),
            change(serde_json::json!({"op": "delete", "ids": ["abcdef"]})),
        ];
        assert!(ledger.apply("agent", &changes).unwrap_err().contains("2번째"));
        assert_eq!(all(&ledger), before);
        assert!(ledger.recent_batches(5).unwrap().is_empty());
    }

    #[test]
    fn undo_keeps_values_changed_later() {
        let ledger = ledger();
        ledger.ingest(&lines(SAMPLE)).unwrap();
        let id = one(&ledger, "CU").id;
        let first = ledger.apply("agent", &[change(serde_json::json!({"op": "update", "ids": [id], "amount": 1000, "memo": "간식"}))]).unwrap().unwrap();
        ledger.update(&id, Update { amount: Some(2_000), ..Update::default() }).unwrap();
        let undone = ledger.undo(&first.id).unwrap();
        assert_eq!((undone.restored, undone.kept), (0, 1));
        let item = one(&ledger, "CU");
        assert_eq!((item.amount, item.memo), (2_000, None));
    }

    #[test]
    fn summary_matches_the_month_total() {
        let ledger = ledger();
        let add = |when: &str, merchant: &str, amount: i64, kind: &str| {
            change(serde_json::json!({"op": "add", "occurred_at": when, "merchant": merchant, "amount": amount, "kind": kind}))
        };
        let changes = [
            add("2026-11-10 10:00", "가게", 7_000, "approval"),
            add("2026-11-20 10:00", "가게", 9_000, "approval"),
            add("2026-12-05 10:00", "가게", 10_000, "approval"),
            add("2026-12-06 10:00", "마트", 4_000, "cancel"),
            change(serde_json::json!({"op": "label", "merchant": "가게", "category": "쇼핑"})),
        ];
        ledger.apply("agent", &changes).unwrap();
        let month = "2026-12";
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let summary = ledger.summary_at(month, today).unwrap();
        assert_eq!(summary.spent, ledger.month(month).unwrap().spent);
        assert_eq!((summary.spent, summary.previous, summary.through), (6_000, 7_000, 14));
        assert_eq!(summary.categories.iter().map(|sum| sum.spent).sum::<i64>(), summary.spent);
        assert_eq!(summary.categories.last().unwrap().category, None);
    }
}

fn month_unread(conn: &Connection, month: &str) -> Vec<String> {
    let Ok(first) = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d") else { return Vec::new() };
    let last = first.checked_add_months(chrono::Months::new(1)).and_then(|next| next.pred_opt()).unwrap_or(first);
    gaps::unread_in(conn, first, last, Local::now().naive_local())
}
