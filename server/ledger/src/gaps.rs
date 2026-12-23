//! 채팅방을 읽지 못한 시간(창이 닫혀 있거나 최소화됐거나 PC·서버가 꺼져 있던 때)을 기록한다.
//! 그 시간 안의 결제는 놓쳤을 수 있어서, "결제 없음"이라고 말하는 곳은 이 기록을 보고 "확인 필요"로 바꾼다.

use chrono::{Duration, Local, NaiveDate, NaiveDateTime};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{Ledger, Result, db, lock};

const TIME: &str = "%Y-%m-%d %H:%M:%S";
/// 성공한 읽기 사이가 이보다 벌어지면(수집 간격의 몇 배) 그 사이를 못 읽은 것으로 본다.
const MIN_STALE: i64 = 10 * 60;

pub(crate) fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ledger_gap (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            start TEXT NOT NULL,
            end TEXT
        );",
    )
    .map_err(db)
}

impl Ledger {
    /// 읽기 한 번의 결과를 기록한다. 못 읽은 구간이 막 끝났으면 그 시작 시각을 돌려준다(위쪽 내역을 다시 훑어야 한다).
    pub(crate) fn note_read(&self, ok: bool) -> Option<String> {
        self.note_read_at(ok, Local::now().naive_local())
    }

    pub(crate) fn note_read_at(&self, ok: bool, now: NaiveDateTime) -> Option<String> {
        let stamp = now.format(TIME).to_string();
        let conn = lock(&self.conn);
        let previous: Option<String> = conn
            .query_row("SELECT value FROM ledger_meta WHERE key='last_ok_at'", [], |row| row.get(0))
            .optional()
            .ok()
            .flatten();
        let open: Option<(i64, String)> = conn
            .query_row("SELECT id, start FROM ledger_gap WHERE end IS NULL ORDER BY id LIMIT 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .ok()
            .flatten();
        if !ok {
            if open.is_none() {
                // 마지막으로 잘 읽은 때부터가 안 읽힌 시간이다. 처음이면 지금부터.
                let start = previous.unwrap_or(stamp);
                if let Err(error) = conn.execute("INSERT INTO ledger_gap (start) VALUES (?1)", [&start]) {
                    tracing::warn!(%error, "cannot record the unread time");
                }
            }
            return None;
        }
        let stale = (self.config.interval.as_secs() as i64 * 3).max(MIN_STALE);
        let mut recheck = None;
        if let Some((id, start)) = open {
            let _ = conn.execute("UPDATE ledger_gap SET end=?1 WHERE id=?2", params![stamp, id]);
            recheck = Some(start);
        } else if let Some(previous) = previous
            && let Ok(then) = NaiveDateTime::parse_from_str(&previous, TIME)
            && now - then > Duration::seconds(stale)
        {
            // 서버가 꺼져 있었거나 PC가 잠들었던 때.
            let _ = conn.execute("INSERT INTO ledger_gap (start, end) VALUES (?1, ?2)", params![previous, stamp]);
            recheck = Some(previous);
        }
        let _ = conn.execute("INSERT OR REPLACE INTO ledger_meta (key, value) VALUES ('last_ok_at', ?1)", [&stamp]);
        recheck
    }

    /// 화면 맨 위 알림 시각(`oldest`)이 구간 시작보다 앞서면, 구간 안 알림을 다 읽은 것이므로 구간을 지운다.
    pub(crate) fn resolve_gaps(&self, oldest: &str) {
        // `oldest`는 분 단위(`YYYY-MM-DD HH:MM`)라 초를 붙여 견준다.
        let oldest = format!("{oldest}:00");
        let _ = lock(&self.conn).execute("DELETE FROM ledger_gap WHERE end IS NOT NULL AND start >= ?1", [&oldest]);
    }

    /// 날짜 `from`~`to`(둘 다 포함)와 겹치는, 읽지 못한 시간들의 글.
    pub fn unread(&self, from: NaiveDate, to: NaiveDate) -> Vec<String> {
        unread_in(&lock(&self.conn), from, to, Local::now().naive_local())
    }

    /// 그날 하루 안에 읽지 못한 시간이 있으면 그 글.
    pub fn unread_on(&self, date: NaiveDate) -> Vec<String> {
        self.unread(date, date)
    }
}

pub(crate) fn unread_in(conn: &Connection, from: NaiveDate, to: NaiveDate, now: NaiveDateTime) -> Vec<String> {
    let low = from.and_hms_opt(0, 0, 0).unwrap_or_default().format(TIME).to_string();
    let high = to.succ_opt().unwrap_or(to).and_hms_opt(0, 0, 0).unwrap_or_default().format(TIME).to_string();
    let now_text = now.format(TIME).to_string();
    let Ok(mut statement) = conn.prepare(
        "SELECT start, end FROM ledger_gap WHERE start < ?2 AND COALESCE(end, ?3) > ?1 ORDER BY start",
    ) else {
        return Vec::new();
    };
    let rows = statement
        .query_map(params![low, high, now_text], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    rows.into_iter().map(|(start, end)| describe(&start, end.as_deref())).collect()
}

fn describe(start: &str, end: Option<&str>) -> String {
    let short = |text: &str| -> String {
        match (text.get(5..7), text.get(8..10), text.get(11..16)) {
            (Some(month), Some(day), Some(time)) => {
                format!("{}/{} {time}", month.trim_start_matches('0'), day.trim_start_matches('0'))
            }
            _ => text.to_owned(),
        }
    };
    match end {
        Some(end) => format!("{}~{}", short(start), short(end)),
        None => format!("{}부터 지금까지", short(start)),
    }
}

/// 읽지 못한 시간들을 사용자에게 보일 한 문장으로.
pub fn unread_sentence(gaps: &[String]) -> String {
    let list: Vec<&str> = gaps.iter().take(3).map(String::as_str).collect();
    let more = if gaps.len() > 3 { format!(" 외 {}곳", gaps.len() - 3) } else { String::new() };
    format!("확인 필요: 삼성카드 채팅방을 읽지 못한 시간({}{more})이 있어 그 사이 결제가 빠졌을 수 있어요", list.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }
    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }
    fn ledger() -> Ledger {
        Ledger::in_memory(Config::default()).unwrap()
    }

    #[test]
    fn a_failed_read_opens_a_gap_until_the_next_good_read() {
        let ledger = ledger();
        assert_eq!(ledger.note_read_at(true, at("2026-12-20 09:00")), None);
        assert_eq!(ledger.note_read_at(false, at("2026-12-20 09:03")), None);
        assert_eq!(ledger.note_read_at(false, at("2026-12-20 09:06")), None);
        let open = unread_in(&lock(&ledger.conn), day("2026-12-20"), day("2026-12-20"), at("2026-12-20 09:10"));
        assert_eq!(open, vec!["12/20 09:00부터 지금까지".to_owned()]);
        // 다시 읽히면 구간이 닫히고, 그 앞부분을 훑어야 한다고 알린다.
        assert_eq!(ledger.note_read_at(true, at("2026-12-20 09:12")).as_deref(), Some("2026-12-20 09:00:00"));
        assert_eq!(ledger.unread_on_at(day("2026-12-20")), vec!["12/20 09:00~12/20 09:12".to_owned()]);
        assert!(ledger.unread_on_at(day("2026-12-21")).is_empty());
    }

    #[test]
    fn a_long_silence_between_good_reads_is_a_gap_and_a_deeper_read_clears_it() {
        let ledger = ledger();
        ledger.note_read_at(true, at("2026-12-20 23:00"));
        let start = ledger.note_read_at(true, at("2026-12-21 08:00")).unwrap();
        assert_eq!(ledger.unread_on_at(day("2026-12-20")).len(), 1);
        assert_eq!(ledger.unread_on_at(day("2026-12-21")).len(), 1);
        ledger.resolve_gaps(&start[..16]);
        assert!(ledger.unread_on_at(day("2026-12-20")).is_empty());
        // 3분 간격의 정상 읽기는 구간이 아니다.
        ledger.note_read_at(true, at("2026-12-21 08:03"));
        assert!(ledger.unread_on_at(day("2026-12-21")).is_empty());
    }

    #[test]
    fn the_settlement_does_not_claim_no_payment_when_unread() {
        let ledger = ledger();
        ledger.note_read_at(true, at("2026-12-20 09:00"));
        ledger.note_read_at(false, at("2026-12-20 09:03"));
        let mut facts = ledger.settlement_facts(day("2026-12-20")).unwrap();
        facts.unread = vec!["12/20 09:00부터 지금까지".into()];
        let text = crate::plain_analysis(&facts);
        assert!(text.contains("확인 필요") && !text.contains("결제 내역이 없어요"), "{text}");
    }

    impl Ledger {
        fn unread_on_at(&self, date: NaiveDate) -> Vec<String> {
            unread_in(&lock(&self.conn), date, date, at("2026-12-22 00:00"))
        }
    }
}
