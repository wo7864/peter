//! OCR이 틀리게 읽은 가맹점 이름을 전에 본 이름으로 바로잡는다.
//!
//! 내장 OCR은 작은 한글을 자주 틀린다(서울→서물, 밤→방). 가맹점은 대부분 반복되므로
//! 고친 적이 있거나 두 번 이상 나온 이름, 이름을 바꾼 기록과 견줘 가까우면 그 이름을 쓴다.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use crate::{Result, db, edit::merchant_key, review::distance};

/// 자모 단위로 이만큼(%)까지 다르면 같은 가맹점으로 본다.
const MAX_DIFF_PERCENT: usize = 20;
/// 이보다 짧은 이름(자모 수)은 똑같을 때만 바꾼다.
const MIN_FUZZY_LEN: usize = 6;

/// 한글 음절을 초성·중성·종성으로 풀어, 한 글자 안의 작은 오독이 작은 차이가 되게 한다.
fn jamo(name: &str) -> String {
    let mut out = String::new();
    for c in merchant_key(name).chars() {
        let code = u32::from(c);
        if !(0xAC00..=0xD7A3).contains(&code) {
            out.push(c);
            continue;
        }
        let index = code - 0xAC00;
        let parts = [
            Some(0x1100 + index / 588),
            Some(0x1161 + index % 588 / 28),
            (index % 28 > 0).then(|| 0x11A7 + index % 28),
        ];
        out.extend(parts.into_iter().flatten().filter_map(char::from_u32));
    }
    out
}

/// 읽은 이름을 아는 이름으로 바꾼다. 가까운 이름이 없거나 둘 이상이면 읽은 그대로 둔다.
pub(crate) fn correct(conn: &Connection, read: &str) -> Result<String> {
    let known = known(conn)?;
    let wanted = jamo(read);
    if let Some(name) = known.get(&wanted) {
        return Ok(name.clone());
    }
    let length = wanted.chars().count();
    if length < MIN_FUZZY_LEN {
        return Ok(read.to_string());
    }
    let mut best: Option<(usize, &str)> = None;
    let mut tied = false;
    for (key, name) in &known {
        let longest = length.max(key.chars().count());
        let diff = distance(&wanted, key) * 100 / longest;
        if diff > MAX_DIFF_PERCENT {
            continue;
        }
        match best {
            Some((found, _)) if diff > found => {}
            Some((found, other)) if diff == found => tied |= other != name,
            _ => {
                best = Some((diff, name));
                tied = false;
            }
        }
    }
    Ok(match best {
        Some((_, name)) if !tied => name.to_string(),
        _ => read.to_string(),
    })
}

/// 자모로 푼 이름 → 화면에 쓸 이름.
fn known(conn: &Connection) -> Result<HashMap<String, String>> {
    // 이름을 바꾼 기록(되돌린 것은 뺀다). 나중 것이 이긴다.
    let mut renames: HashMap<String, String> = HashMap::new();
    let mut edited: HashSet<String> = HashSet::new();
    let mut statement = conn
        .prepare(
            "SELECT e.target, json_extract(e.before,'$.merchant'), json_extract(e.after,'$.merchant')
             FROM ledger_edit e JOIN ledger_batch b ON b.id=e.batch
             WHERE e.kind='tx' AND b.undone_at IS NULL ORDER BY b.created_at, b.rowid, e.seq",
        )
        .map_err(db)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<String>>(2)?)))
        .map_err(db)?;
    for row in rows {
        let (target, before, after) = row.map_err(db)?;
        if let (Some(before), Some(after)) = (before, after)
            && before != after
        {
            edited.insert(target);
            renames.insert(before, after);
        }
    }

    let mut statement = conn
        .prepare("SELECT id, merchant FROM ledger_tx WHERE deleted_at IS NULL")
        .map_err(db)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(db)?;
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut trusted = Vec::new();
    for row in rows {
        let (id, name) = row.map_err(db)?;
        let count = seen.entry(name.clone()).or_default();
        *count += 1;
        if edited.contains(&id) || *count == 2 {
            trusted.push(name);
        }
    }

    // 바꾼 이름을 또 바꿨으면 끝까지 따라간다.
    let latest = |name: &str| {
        let mut name = name;
        for _ in 0..5 {
            match renames.get(name) {
                Some(next) => name = next,
                None => break,
            }
        }
        name.to_string()
    };
    let mut known = HashMap::new();
    for name in &trusted {
        known.insert(jamo(name), latest(name));
    }
    for (before, after) in &renames {
        known.insert(jamo(before), latest(after));
        known.entry(jamo(after)).or_insert_with(|| latest(after));
    }
    known.remove("");
    Ok(known)
}

#[cfg(test)]
mod tests {
    use crate::{Config, Ledger};

    fn scan(ledger: &Ledger, time: &str, merchant: &str, total: &str) {
        let text = format!("1,000원 일시불\n{time} {merchant}\n누적{total}원");
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        ledger.ingest(&lines).expect("ingest");
    }

    #[test]
    fn a_misread_name_takes_the_known_one() {
        let ledger = Ledger::in_memory(Config::default()).expect("ledger");
        scan(&ledger, "01/02 10:00", "제로스토어서울대", "1,000");
        scan(&ledger, "01/02 11:00", "제로스토어서울대", "2,000");
        scan(&ledger, "01/02 12:00", "제로스토어서물대", "3,000");
        scan(&ledger, "01/02 13:00", "할리스커피", "4,000");
        let conn = crate::lock(&ledger.conn);
        assert_eq!(super::correct(&conn, "제로스토어서물대").expect("correct"), "제로스토어서울대");
        // 한 번만 나온 이름은 아직 믿지 않고, 먼 이름은 건드리지 않는다.
        assert_eq!(super::correct(&conn, "할리스켜피").expect("correct"), "할리스켜피");
        assert_eq!(super::correct(&conn, "스타벅스").expect("correct"), "스타벅스");
        let names: i64 = conn
            .query_row("SELECT count(*) FROM ledger_tx WHERE merchant='제로스토어서울대'", [], |row| row.get(0))
            .expect("count");
        assert_eq!(names, 3);
    }
}
