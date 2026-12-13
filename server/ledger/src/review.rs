//! 누적 금액 검산. 앞뒤 알림의 누적 금액을 이어 보고, 안 맞으면 무엇이 틀렸을지 셈해 본다.

use rusqlite::{Connection, params};

use crate::{Result, SUSPECT_AMOUNT, Transaction, db};

/// 안 맞는 이유의 짐작.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guess {
    /// 금액 글자를 잘못 읽었다.
    Misread,
    /// 앞에 빠진 알림이 있다.
    Missing,
    Unknown,
}

/// 확인이 필요한 내역을 셈해 본 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub reason: String,
    pub guess: Guess,
    /// 누적 금액으로 셈한 이 결제의 금액.
    pub expected: Option<i64>,
    /// 다음 알림의 누적 금액도 이 알림의 누적 금액이 맞다고 하는지.
    pub confirmed: bool,
}

impl Review {
    fn only(reason: &str) -> Self {
        Self {
            reason: reason.to_owned(),
            guess: Guess::Unknown,
            expected: None,
            confirmed: false,
        }
    }
}

struct Near {
    occurred_at: String,
    signed: i64,
    cumulative: Option<i64>,
    live: bool,
}

/// 같은 카드(한쪽이 모르면 같다고 본다)의 앞(`before`) 또는 뒤 내역을 가까운 것부터.
fn near(conn: &Connection, item: &Transaction, before: bool) -> Result<Vec<Near>> {
    let (compare, order) = if before { ("<=", "DESC") } else { (">=", "ASC") };
    let sql = format!(
        "SELECT occurred_at, amount, kind, cumulative, deleted_at IS NULL FROM ledger_tx
         WHERE occurred_at {compare} ?1 AND id != ?2 AND (?3 IS NULL OR card IS NULL OR card = ?3)
         ORDER BY occurred_at {order}, rowid {order} LIMIT 8"
    );
    let mut statement = conn.prepare(&sql).map_err(db)?;
    statement
        .query_map(params![item.occurred_at, item.id, item.card], |row| {
            let amount: i64 = row.get(1)?;
            let kind: String = row.get(2)?;
            Ok(Near {
                occurred_at: row.get(0)?,
                signed: if kind == "cancel" { -amount } else { amount },
                cumulative: row.get(3)?,
                live: row.get(4)?,
            })
        })
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)
}

/// 앞 내역들을 거슬러 더해서 누적이 `need`가 되는지. 바로 앞 누적 하나를 잘못 읽었어도 그 앞으로 이어진다.
fn reaches<'a>(rows: impl Iterator<Item = &'a Near>, mut need: i64) -> bool {
    for row in rows {
        if row.cumulative == Some(need) {
            return true;
        }
        if row.live {
            need -= row.signed;
        }
    }
    false
}

/// 이상하면 무엇이 이상한지 돌려준다.
pub fn review(conn: &Connection, item: &Transaction) -> Result<Option<Review>> {
    if item.amount <= 0 {
        return Ok(Some(Review::only("금액이 0 이하로 읽혔습니다")));
    }
    if item.amount >= SUSPECT_AMOUNT {
        return Ok(Some(Review::only("금액이 너무 큽니다. 숫자를 확인해 주세요")));
    }
    if item.merchant.is_empty() {
        return Ok(Some(Review::only("가맹점을 읽지 못했습니다")));
    }
    let Some(cumulative) = item.cumulative else {
        return Ok(None);
    };
    let signed = item.signed();
    let before = near(conn, item, true)?;
    // 같은 분에 찍힌 내역은 앞뒤를 알 수 없어, 넣고도 빼고도 이어 본다.
    let fits = |total: i64| {
        reaches(before.iter(), total - signed)
            || reaches(
                before.iter().filter(|row| row.occurred_at != item.occurred_at),
                total - signed,
            )
    };
    if fits(cumulative) {
        return Ok(None);
    }
    // 다음 알림에서 거꾸로 셈한, 이 결제까지의 누적.
    let mut passed = 0;
    let mut from_next = None;
    for row in near(conn, item, false)? {
        if row.live {
            passed += row.signed;
        }
        if let Some(next) = row.cumulative {
            from_next = Some(next - passed);
            break;
        }
    }
    // 금액은 맞고 이 알림의 누적만 잘못 읽었다.
    if from_next.is_some_and(fits) {
        return Ok(None);
    }
    let small = "누적 금액이 결제 금액보다 작습니다. 숫자를 확인해 주세요";
    let too_small = cumulative < item.amount && item.kind != "cancel";
    let mut base = None;
    let mut between = 0;
    for row in before.iter().filter(|row| row.live) {
        if let Some(previous) = row.cumulative {
            base = Some((previous, previous + between));
            break;
        }
        between += row.signed;
    }
    let Some((previous, base)) = base else {
        return Ok(too_small.then(|| Review::only(small)));
    };
    // 누적이 줄었다면 새 집계 기간이 시작된 것이다. 이번 금액보다 작지만 않으면 받아들인다.
    if cumulative < previous {
        return Ok(too_small.then(|| Review::only(small)));
    }
    let expected = if item.kind == "cancel" {
        base - cumulative
    } else {
        cumulative - base
    };
    let guess = if expected > 0 && looks_alike(item.amount, expected) {
        Guess::Misread
    } else if expected > item.amount {
        Guess::Missing
    } else {
        Guess::Unknown
    };
    Ok(Some(Review {
        reason: format!(
            "앞 내역과 누적 금액이 이어지지 않습니다(앞 누적 {base} {signed:+} ≠ {cumulative}). 빠진 알림이거나 숫자 오독입니다"
        ),
        guess,
        expected: (expected > 0).then_some(expected),
        confirmed: from_next == Some(cumulative),
    }))
}

/// 숫자 한 글자(다섯 자리부터는 두 글자)를 틀리거나 빠뜨려 생길 만한 차이인지.
fn looks_alike(left: i64, right: i64) -> bool {
    let (left, right) = (left.to_string(), right.to_string());
    // 앞자리가 통째로 빠진 것(5,000 → 85,000)은 빠진 알림과 구별할 수 없어 오독으로 보지 않는다.
    if left.len() != right.len() && left.as_bytes()[0] != right.as_bytes()[0] {
        return false;
    }
    let allowed = if left.len().min(right.len()) >= 5 { 2 } else { 1 };
    distance(&left, &right) <= allowed
}

/// 글자 편집 거리.
pub fn distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, b) in right.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (corner + usize::from(a != *b))
                .min(above + 1)
                .min(row[j] + 1);
            corner = above;
        }
    }
    row[right.len()]
}
