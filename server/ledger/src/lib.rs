//! 가계부: 삼성카드 카카오톡 알림을 PC 카카오톡 창 캡처+OCR로 읽어 SQLite에 쌓고 월별로 보여 준다.
//!
//! 알림은 중복 제거 키(날짜·시각·가맹점·금액·종류)로 한 번만 넣는다. OCR이 숫자를 틀렸는지는
//! 알림에 적힌 `누적` 금액으로 검산하고, 안 맞거나 비정상적으로 크면 `suspect`로 표시해 사용자가 고치게 한다.

mod capture;
mod parse;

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
pub use parse::{Kind, Parse, Parsed, parse_lines};

/// 지난 기록을 한 번 훑을 때 올라갈 최대 쪽 수. 맨 위에 닿으면 거기서 멈춘다.
pub const BACKFILL_PAGES: u32 = 300;
/// 한 번에 새 내역이 여럿이면 더 읽는 쪽 수.
const ADAPTIVE_PAGES: u32 = 6;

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
}

/// 한 번 읽은 결과.
#[derive(Debug, Serialize)]
pub struct ScanReport {
    pub result: String,
    pub message: Option<String>,
    pub found: usize,
    pub added: usize,
    pub skipped: usize,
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
            CREATE TABLE IF NOT EXISTS ledger_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .map_err(db)?;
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

    fn backfilled(&self) -> bool {
        lock(&self.conn)
            .query_row("SELECT 1 FROM ledger_meta WHERE key='backfilled'", [], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    fn mark_backfilled(&self) {
        let _ = lock(&self.conn).execute("INSERT OR REPLACE INTO ledger_meta (key, value) VALUES ('backfilled', '1')", []);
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
            .prepare(
                "SELECT id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, category, memo
                 FROM ledger_tx WHERE substr(occurred_at, 1, 7) = ?1 ORDER BY occurred_at DESC, id",
            )
            .map_err(db)?;
        let items = statement
            .query_map([month], row)
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let signed = |item: &Transaction| if item.kind == "cancel" { -item.amount } else { item.amount };
        let spent = items.iter().map(signed).sum();
        let suspect_count = items.iter().filter(|item| item.suspect.is_some()).count();
        let count = items.len();
        let mut days: Vec<Day> = Vec::new();
        for item in items {
            let date = item.occurred_at.chars().take(10).collect::<String>();
            match days.last_mut() {
                Some(day) if day.date == date => {
                    day.spent += signed(&item);
                    day.items.push(item);
                }
                _ => days.push(Day {
                    date,
                    spent: signed(&item),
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
        })
    }

    pub fn update(&self, id: &str, update: Update) -> Result<Transaction> {
        let conn = lock(&self.conn);
        let mut item = get(&conn, id)?.ok_or("내역을 찾을 수 없습니다")?;
        if let Some(amount) = update.amount {
            if amount <= 0 {
                return Err("금액은 0보다 커야 합니다".into());
            }
            item.amount = amount;
            // 사용자가 직접 확인한 금액이다.
            item.suspect = None;
        }
        if let Some(merchant) = update.merchant {
            item.merchant = merchant.trim().to_string();
        }
        if let Some(category) = update.category {
            item.category = Some(category.trim().to_string()).filter(|text| !text.is_empty());
        }
        if let Some(memo) = update.memo {
            item.memo = Some(memo.trim().to_string()).filter(|text| !text.is_empty());
        }
        conn.execute(
            "UPDATE ledger_tx SET amount=?2, merchant=?3, suspect=?4, category=?5, memo=?6 WHERE id=?1",
            params![item.id, item.amount, item.merchant, item.suspect, item.category, item.memo],
        )
        .map_err(db)?;
        Ok(item)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let removed = lock(&self.conn)
            .execute("DELETE FROM ledger_tx WHERE id=?1", [id])
            .map_err(db)?;
        if removed == 0 {
            return Err("내역을 찾을 수 없습니다".into());
        }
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
        let mut added = 0;
        let created_at = now.format("%Y-%m-%d %H:%M:%S").to_string();
        for item in parsed {
            // 화면 가장자리에 잘린 알림은 가맹점이 비어 있다. 다음 쪽·다음 읽기에서 온전히 읽히면 그때 넣는다.
            if item.merchant.is_empty() {
                skipped += 1;
                continue;
            }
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
        let mut status = lock(&self.status);
        status.last_scan_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
        status.last_result = Some(report.result.clone());
        status.last_message = report.message.clone();
        status.last_added = report.added;
        report
    }

    async fn scan_pages(&self, pages: u32) -> ScanReport {
        match capture::read_chat(&self.config.chat_title, pages).await {
            Ok(Capture::Pages(pages)) => self.ingest_pages(&pages).unwrap_or_else(failed),
            Ok(Capture::NotFound) => ScanReport {
                result: "not_found".into(),
                message: Some(format!("'{}' 채팅방 창이 열려 있지 않습니다", self.config.chat_title)),
                found: 0,
                added: 0,
                skipped: 0,
            },
            Ok(Capture::Minimized) => ScanReport {
                result: "minimized".into(),
                message: Some("채팅방 창이 최소화돼 있습니다".into()),
                found: 0,
                added: 0,
                skipped: 0,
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
        if !self.backfilled() {
            let report = self.scan(BACKFILL_PAGES).await;
            tracing::info!(result = %report.result, added = report.added, "ledger backfill");
            if report.result == "ok" {
                self.mark_backfilled();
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

fn get(conn: &Connection, id: &str) -> Result<Option<Transaction>> {
    conn.query_row(
        "SELECT id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, category, memo
         FROM ledger_tx WHERE id=?1",
        [id],
        row,
    )
    .optional()
    .map_err(db)
}

/// 알림에 연도가 없어서, 오늘보다 미래의 월이면 작년으로 본다.
fn year_for(month: u32, today: NaiveDate) -> i32 {
    if month > today.month() { today.year() - 1 } else { today.year() }
}

fn key(occurred_at: &str, item: &Parsed) -> String {
    // 가맹점 글자는 OCR이 읽을 때마다 달라질 수 있어 키에 넣지 않는다.
    let text = format!("{occurred_at}|{}|{}", item.amount, item.kind.as_str());
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().take(10).map(|byte| format!("{byte:02x}")).collect()
}

/// 새 알림이면 넣고 `true`. 이미 있으면 `false`.
fn insert(conn: &Connection, item: &Parsed, today: NaiveDate, created_at: &str) -> Result<bool> {
    let occurred_at = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        year_for(item.month, today),
        item.month,
        item.day,
        item.hour,
        item.minute
    );
    let id = key(&occurred_at, item);
    let suspect = check(conn, item, &occurred_at, &id)?;
    if let Some(existing) = get(conn, &id)? {
        // 가장자리에 잘려 누적 금액 없이 저장됐던 내역이 온전히 읽히면 채워 넣는다.
        if existing.cumulative.is_none() && item.cumulative.is_some() {
            conn.execute(
                "UPDATE ledger_tx SET merchant=?2, card=?3, installment=?4, cumulative=?5, suspect=?6 WHERE id=?1",
                params![id, item.merchant, item.card, item.installment, item.cumulative, suspect],
            )
            .map_err(db)?;
        }
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO ledger_tx (id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            occurred_at,
            item.merchant,
            item.amount,
            item.kind.as_str(),
            item.card,
            item.installment,
            item.cumulative,
            suspect,
            created_at
        ],
    )
    .map_err(db)?;
    Ok(true)
}

/// 나중에 빠졌던 앞 내역이 채워지면 누적 검산 때문에 붙었던 확인 표시를 다시 따져 푼다.
/// 사용자가 금액을 고친 내역(표시 없음)은 건드리지 않는다.
fn recheck(conn: &Connection) -> Result<()> {
    let mut statement = conn
        .prepare("SELECT id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, category, memo FROM ledger_tx WHERE suspect LIKE '앞 내역과 누적%' OR suspect LIKE '누적 금액과%' ORDER BY occurred_at")
        .map_err(db)?;
    let rows = statement.query_map([], row).map_err(db)?.collect::<std::result::Result<Vec<_>, _>>().map_err(db)?;
    for item in rows {
        let parsed = Parsed {
            month: 0,
            day: 0,
            hour: 0,
            minute: 0,
            merchant: item.merchant.clone(),
            amount: item.amount,
            kind: if item.kind == "cancel" { Kind::Cancel } else { Kind::Approval },
            card: item.card.clone(),
            installment: None,
            cumulative: item.cumulative,
        };
        let suspect = check(conn, &parsed, &item.occurred_at, &item.id)?;
        if suspect.is_none() {
            conn.execute("UPDATE ledger_tx SET suspect=NULL WHERE id=?1", [&item.id]).map_err(db)?;
        }
    }
    Ok(())
}

/// OCR 오독 검산. 이상하면 이유를 돌려준다.
fn check(conn: &Connection, item: &Parsed, occurred_at: &str, id: &str) -> Result<Option<String>> {
    if item.amount <= 0 {
        return Ok(Some("금액이 0 이하로 읽혔습니다".into()));
    }
    if item.amount >= SUSPECT_AMOUNT {
        return Ok(Some("금액이 너무 큽니다. 숫자를 확인해 주세요".into()));
    }
    if item.merchant.is_empty() {
        return Ok(Some("가맹점을 읽지 못했습니다".into()));
    }
    let Some(cumulative) = item.cumulative else {
        return Ok(None);
    };
    let signed = if item.kind == Kind::Cancel { -item.amount } else { item.amount };
    // 바로 앞 내역의 누적 금액에 이번 금액을 더한 값과 맞는지 본다.
    let previous: Option<i64> = conn
        .query_row(
            "SELECT cumulative FROM ledger_tx
             WHERE cumulative IS NOT NULL AND occurred_at <= ?1 AND id != ?3
               AND (?2 IS NULL OR card IS ?2)
             ORDER BY occurred_at DESC LIMIT 1",
            params![occurred_at, item.card, id],
            |row| row.get(0),
        )
        .optional()
        .map_err(db)?;
    Ok(match previous {
        Some(previous) if previous + signed == cumulative => None,
        // 누적이 줄었다면 새 집계 기간이 시작된 것이다. 이번 금액보다 작지만 않으면 받아들인다.
        Some(previous) if cumulative < previous => (cumulative < item.amount && item.kind == Kind::Approval)
            .then(|| "누적 금액이 결제 금액보다 작습니다. 숫자를 확인해 주세요".to_string()),
        Some(previous) => Some(format!(
            "앞 내역과 누적 금액이 이어지지 않습니다(앞 누적 {previous} {signed:+} ≠ {cumulative}). 빠진 알림이거나 숫자 오독입니다"
        )),
        None if cumulative < item.amount && item.kind == Kind::Approval => {
            Some("누적 금액이 결제 금액보다 작습니다. 숫자를 확인해 주세요".to_string())
        }
        None => None,
    })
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
}
