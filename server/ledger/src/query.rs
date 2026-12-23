//! `ledger_query`: 내역을 묶어 합계·건수를 한 번에 돌려주는 집계. 목록을 읽어 머릿속으로 더하는 일을 없앤다.

use std::{collections::BTreeMap, fmt::Write as _};

use chrono::{Datelike, Duration, NaiveDate};
use serde::Deserialize;

use crate::{Filter, Ledger, Transaction, tools::won};

/// 보여 주는 묶음 수의 기본값과 최댓값.
const DEFAULT_TOP: usize = 10;
const MAX_TOP: usize = 50;

#[derive(Debug, Default, Deserialize)]
pub struct QueryInput {
    /// `merchant` · `category` · `month` · `day`. 없으면 전체 합계만.
    pub group_by: Option<String>,
    /// 묶음을 늘어놓는 기준: `total`(기본) · `count`.
    pub metric: Option<String>,
    pub month: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub category: Option<String>,
    pub merchant: Option<String>,
    /// 큰 것부터 이만큼만(기본 10). 나머지는 합쳐 한 줄로 보인다.
    pub top: Option<usize>,
    /// 바로 앞 같은 길이의 기간과 견준다(`month`면 지난달).
    #[serde(default)]
    pub compare: bool,
}

#[derive(Clone, Copy, Default)]
struct Sum {
    total: i64,
    count: usize,
}

fn date(text: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| format!("날짜 형식이 아닙니다(YYYY-MM-DD): {text}"))
}

/// `YYYY-MM`의 첫날과 마지막 날.
fn month_span(month: &str) -> Result<(NaiveDate, NaiveDate), String> {
    let first = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")
        .map_err(|_| format!("달 형식이 아닙니다(YYYY-MM): {month}"))?;
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
    }
    .ok_or("날짜를 셈할 수 없습니다")?;
    Ok((first, next - Duration::days(1)))
}

/// 조건의 기간(없으면 전체)과, 견줄 앞 기간.
fn spans(input: &QueryInput) -> Result<(Option<(NaiveDate, NaiveDate)>, Option<(NaiveDate, NaiveDate)>), String> {
    let range = match (&input.month, &input.from, &input.to) {
        (Some(month), None, None) => Some(month_span(month)?),
        (_, Some(from), Some(to)) => Some((date(from)?, date(to)?)),
        (_, Some(from), None) => Some((date(from)?, NaiveDate::MAX)),
        (_, None, Some(to)) => Some((NaiveDate::MIN, date(to)?)),
        _ => None,
    };
    if !input.compare {
        return Ok((range, None));
    }
    let Some((from, to)) = range.filter(|(from, to)| *from != NaiveDate::MIN && *to != NaiveDate::MAX) else {
        return Err("compare는 month나 from·to로 기간을 정해야 합니다".into());
    };
    let previous = if input.month.is_some() && input.from.is_none() {
        let before = from - Duration::days(1);
        month_span(&before.format("%Y-%m").to_string())?
    } else {
        let days = (to - from).num_days() + 1;
        (from - Duration::days(days), from - Duration::days(1))
    };
    Ok((range, Some(previous)))
}

fn fetch(ledger: &Ledger, input: &QueryInput, span: Option<(NaiveDate, NaiveDate)>) -> Result<Vec<Transaction>, String> {
    let bound = |day: NaiveDate| (day != NaiveDate::MIN && day != NaiveDate::MAX).then(|| day.to_string());
    ledger.search(&Filter {
        from: span.and_then(|(from, _)| bound(from)),
        to: span.and_then(|(_, to)| bound(to)),
        merchant: input.merchant.clone(),
        category: input.category.clone(),
        uncategorized: false,
    })
}

fn key(item: &Transaction, group_by: &str) -> String {
    match group_by {
        "merchant" if item.merchant.is_empty() => "(이름 없음)".into(),
        "merchant" => item.merchant.clone(),
        "category" => item.category.clone().unwrap_or_else(|| "미분류".into()),
        "month" => item.occurred_at.get(..7).unwrap_or_default().to_owned(),
        _ => item.occurred_at.get(..10).unwrap_or_default().to_owned(),
    }
}

fn group(items: &[Transaction], group_by: &str) -> BTreeMap<String, Sum> {
    let mut sums: BTreeMap<String, Sum> = BTreeMap::new();
    for item in items {
        let sum = sums.entry(key(item, group_by)).or_default();
        sum.total += item.signed();
        sum.count += 1;
    }
    sums
}

fn total(items: &[Transaction]) -> Sum {
    Sum {
        total: items.iter().map(Transaction::signed).sum(),
        count: items.len(),
    }
}

fn describe(span: Option<(NaiveDate, NaiveDate)>) -> String {
    match span {
        Some((from, to)) if from == NaiveDate::MIN => format!("~{to}"),
        Some((from, to)) if to == NaiveDate::MAX => format!("{from}~"),
        Some((from, to)) => format!("{from}~{to}"),
        None => "전체 기간".into(),
    }
}

pub fn query(ledger: &Ledger, input: &QueryInput) -> Result<String, String> {
    let mut out = query_rows(ledger, input)?;
    // 최근 한 달 안에 채팅방을 읽지 못한 시간이 있으면, 없다·적다는 답을 단정하지 못하게 알린다.
    let today = chrono::Local::now().date_naive();
    let gaps = ledger.unread(today - chrono::Days::new(31), today);
    if !gaps.is_empty() {
        out.push_str(&format!("{}. 내역이 없거나 적다고 단정하지 말고 이 점을 함께 알린다.\n", crate::unread_sentence(&gaps)));
    }
    Ok(out)
}

fn query_rows(ledger: &Ledger, input: &QueryInput) -> Result<String, String> {
    let group_by = input.group_by.as_deref();
    if let Some(name) = group_by
        && !["merchant", "category", "month", "day"].contains(&name)
    {
        return Err(format!("없는 group_by입니다: {name} (merchant·category·month·day)"));
    }
    let by_count = match input.metric.as_deref() {
        None | Some("total") => false,
        Some("count") => true,
        Some(other) => return Err(format!("없는 metric입니다: {other} (total·count)")),
    };
    if input.compare && matches!(group_by, Some("month" | "day")) {
        return Err("compare는 merchant·category로 묶거나 합계에만 쓸 수 있습니다".into());
    }
    let (span, previous_span) = spans(input)?;
    let items = fetch(ledger, input, span)?;
    let mut out = format!("{} 지출 {}건, 합계 {}\n", describe(span), items.len(), won(total(&items).total));
    let previous = previous_span.map(|span| fetch(ledger, input, Some(span))).transpose()?;
    if let (Some(span), Some(previous)) = (previous_span, &previous) {
        let (now, before) = (total(&items), total(previous));
        let _ = writeln!(
            out,
            "앞 기간 {} 지출 {}건, 합계 {} (차이 {})",
            describe(Some(span)),
            before.count,
            won(before.total),
            won(now.total - before.total)
        );
    }
    let Some(group_by) = group_by else {
        return Ok(out);
    };
    let sums = group(&items, group_by);
    let before = previous.as_ref().map(|previous| group(previous, group_by));
    let mut rows: Vec<(String, Sum)> = sums.into_iter().collect();
    if matches!(group_by, "merchant" | "category") {
        // 앞 기간에만 있던 묶음도 보이게 한다(0으로 올린다).
        if let Some(before) = &before {
            for name in before.keys() {
                if !rows.iter().any(|(key, _)| key == name) {
                    rows.push((name.clone(), Sum::default()));
                }
            }
        }
        rows.sort_by_key(|(_, sum)| std::cmp::Reverse(if by_count { sum.count as i64 } else { sum.total }));
    }
    let top = input.top.unwrap_or(DEFAULT_TOP).clamp(1, MAX_TOP);
    let rest: Vec<(String, Sum)> = if rows.len() > top && matches!(group_by, "merchant" | "category") {
        rows.split_off(top)
    } else {
        Vec::new()
    };
    // 달·날짜는 시간 순으로 두되, 많으면 뒤(최근) 쪽을 보인다.
    if matches!(group_by, "month" | "day") && rows.len() > top.max(MAX_TOP) {
        rows.drain(..rows.len() - top.max(MAX_TOP));
    }
    for (name, sum) in &rows {
        let _ = write!(out, "- {name}: {} {}건", won(sum.total), sum.count);
        if let Some(prev) = before.as_ref().and_then(|before| before.get(name)) {
            let _ = write!(out, ", 앞 기간 {} {}건", won(prev.total), prev.count);
        } else if before.is_some() {
            out.push_str(", 앞 기간 없음");
        }
        out.push('\n');
    }
    if !rest.is_empty() {
        let sum = rest.iter().fold(Sum::default(), |acc, (_, sum)| Sum {
            total: acc.total + sum.total,
            count: acc.count + sum.count,
        });
        let _ = writeln!(out, "- 나머지 {}곳: {} {}건", rest.len(), won(sum.total), sum.count);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn at(date: &str, merchant: &str, amount: &str, total: &str) -> String {
        format!("승인\n{amount}원 일시불\n{date}\n{merchant}\n누적 {total}원\n")
    }

    fn seeded() -> Ledger {
        let ledger = Ledger::with_connection(rusqlite::Connection::open_in_memory().unwrap(), Config::default()).unwrap();
        let text = [
            at("11/05 10:00", "배달의민족", "20,000", "20,000"),
            at("11/20 12:00", "스타벅스", "5,000", "25,000"),
            at("12/02 19:00", "배달의민족", "30,000", "30,000"),
            at("12/03 19:00", "배달의민족", "10,000", "40,000"),
            at("12/04 09:00", "스타벅스", "4,000", "44,000"),
        ]
        .concat();
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        ledger.ingest(&lines).unwrap();
        ledger
    }

    fn month_of(ledger: &Ledger, day: &str) -> String {
        let items = ledger.search(&Filter::default()).unwrap();
        items.iter().find(|item| item.occurred_at[5..10] == *day).unwrap().occurred_at[..7].to_owned()
    }

    #[test]
    fn groups_by_merchant_with_totals_and_counts() {
        let ledger = seeded();
        let out = query(&ledger, &QueryInput { group_by: Some("merchant".into()), ..QueryInput::default() }).unwrap();
        assert!(out.contains("합계 69,000원"), "{out}");
        assert!(out.contains("- 배달의민족: 60,000원 3건"), "{out}");
        assert!(out.contains("- 스타벅스: 9,000원 2건"), "{out}");
        assert!(out.find("배달의민족").unwrap() < out.find("스타벅스").unwrap());
    }

    #[test]
    fn shows_a_monthly_trend_in_time_order_and_the_rest_row() {
        let ledger = seeded();
        let trend = query(&ledger, &QueryInput { group_by: Some("month".into()), merchant: Some("배달".into()), ..QueryInput::default() }).unwrap();
        let (nov, dec) = (trend.find("-11:").unwrap(), trend.find("-12:").unwrap());
        assert!(nov < dec, "{trend}");
        assert!(trend.contains("40,000원 2건"), "{trend}");
        let top = query(&ledger, &QueryInput { group_by: Some("merchant".into()), top: Some(1), ..QueryInput::default() }).unwrap();
        assert!(top.contains("- 나머지 1곳: 9,000원 2건"), "{top}");
    }

    #[test]
    fn compares_with_the_previous_month() {
        let ledger = seeded();
        let month = month_of(&ledger, "12-02");
        let out = query(
            &ledger,
            &QueryInput { group_by: Some("merchant".into()), month: Some(month), compare: true, ..QueryInput::default() },
        )
        .unwrap();
        assert!(out.contains("합계 44,000원"), "{out}");
        assert!(out.contains("(차이 19,000원)"), "{out}");
        assert!(out.contains("- 배달의민족: 40,000원 2건, 앞 기간 20,000원 1건"), "{out}");
    }

    #[test]
    fn rejects_bad_input() {
        let ledger = seeded();
        assert!(query(&ledger, &QueryInput { group_by: Some("card".into()), ..QueryInput::default() }).is_err());
        assert!(query(&ledger, &QueryInput { compare: true, ..QueryInput::default() }).is_err());
        assert!(query(&ledger, &QueryInput { group_by: Some("day".into()), month: Some("2026-12".into()), compare: true, ..QueryInput::default() }).is_err());
    }
}
