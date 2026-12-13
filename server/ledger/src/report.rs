//! 찾아보기와 달 요약. 합계는 화면과 같은 식(승인 − 취소)으로 센다.

use std::collections::BTreeMap;

use chrono::{Datelike, Local, Months, NaiveDate};
use serde::Serialize;

use crate::{
    Ledger, Result, Transaction,
    edit::{live_rows, merchant_key},
    lock,
    review::{Review, review},
};

/// 찾는 조건. 비운 것은 따지지 않는다.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    /// `YYYY-MM-DD`(그날 포함).
    pub from: Option<String>,
    pub to: Option<String>,
    pub merchant: Option<String>,
    pub category: Option<String>,
    pub uncategorized: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CategorySum {
    /// 분류가 없으면 `None`.
    pub category: Option<String>,
    pub spent: i64,
    pub count: usize,
    /// 지난달 같은 기간의 지출.
    pub previous: i64,
}

/// 한 달 요약. 이번 달이면 지난달도 같은 날짜까지만 센다.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub month: String,
    /// 세는 마지막 날(일).
    pub through: u32,
    /// 이번 달이라 지난달도 같은 날짜까지만 견줬는지.
    pub partial: bool,
    pub spent: i64,
    pub count: usize,
    pub previous: i64,
    /// 지난달 같은 기간에 내역이 있는지. 없으면 견줄 수 없다.
    pub has_previous: bool,
    pub suspect_count: usize,
    pub categories: Vec<CategorySum>,
}

impl Ledger {
    /// 조건에 맞는 내역(최신부터).
    pub fn search(&self, filter: &Filter) -> Result<Vec<Transaction>> {
        let wanted = filter
            .merchant
            .as_deref()
            .map(merchant_key)
            .filter(|key| !key.is_empty());
        let mut items = live_rows(&lock(&self.conn))?;
        items.retain(|item| {
            let day = item.occurred_at.get(..10).unwrap_or_default();
            filter.from.as_deref().is_none_or(|from| day >= from)
                && filter.to.as_deref().is_none_or(|to| day <= to)
                && wanted
                    .as_ref()
                    .is_none_or(|wanted| merchant_key(&item.merchant).contains(wanted))
                && (filter.category.is_none() || item.category == filter.category)
                && (!filter.uncategorized || item.category.is_none())
        });
        Ok(items)
    }

    /// id(앞 여섯 글자 이상이면 줄여 써도 된다)로 찾은 내역.
    pub fn by_ids(&self, ids: &[&str]) -> Result<Vec<Transaction>> {
        let items = live_rows(&lock(&self.conn))?;
        Ok(ids
            .iter()
            .map(|id| id.trim().trim_start_matches('#'))
            .filter(|id| id.len() >= 6)
            .filter_map(|id| items.iter().find(|item| item.id.starts_with(id)).cloned())
            .collect())
    }

    /// 확인이 필요한 내역과, 누적 금액으로 셈해 본 결과.
    pub fn suspects(&self) -> Result<Vec<(Transaction, Option<Review>)>> {
        let conn = lock(&self.conn);
        live_rows(&conn)?
            .into_iter()
            .filter(|item| item.suspect.is_some())
            .map(|item| {
                let found = review(&conn, &item)?;
                Ok((item, found))
            })
            .collect()
    }

    pub fn summary(&self, month: &str) -> Result<Summary> {
        self.summary_at(month, Local::now().date_naive())
    }

    pub(crate) fn summary_at(&self, month: &str, today: NaiveDate) -> Result<Summary> {
        let wrong = || format!("월 형식이 잘못됐습니다: {month}");
        let first =
            NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").map_err(|_| wrong())?;
        let month = first.format("%Y-%m").to_string();
        let last_day = first
            .checked_add_months(Months::new(1))
            .and_then(|next| next.pred_opt())
            .ok_or_else(wrong)?
            .day();
        let previous_month = first
            .pred_opt()
            .ok_or_else(wrong)?
            .format("%Y-%m")
            .to_string();
        let partial = today.format("%Y-%m").to_string() == month;
        let mut summary = Summary {
            through: if partial { today.day() } else { last_day },
            month,
            partial,
            spent: 0,
            count: 0,
            previous: 0,
            has_previous: false,
            suspect_count: 0,
            categories: Vec::new(),
        };
        // 달마다 길이가 달라, 지난 달들은 전체끼리 견준다.
        let previous_through = if partial { summary.through } else { 31 };
        let mut sums: BTreeMap<Option<String>, CategorySum> = BTreeMap::new();
        for item in live_rows(&lock(&self.conn))? {
            let day: u32 = item
                .occurred_at
                .get(8..10)
                .and_then(|day| day.parse().ok())
                .unwrap_or(0);
            let this = item.occurred_at.starts_with(&summary.month);
            let last = item.occurred_at.starts_with(&previous_month) && day <= previous_through;
            if !this && !last {
                continue;
            }
            let entry = sums
                .entry(item.category.clone())
                .or_insert_with(|| CategorySum {
                    category: item.category.clone(),
                    spent: 0,
                    count: 0,
                    previous: 0,
                });
            if this {
                entry.spent += item.signed();
                entry.count += 1;
                summary.spent += item.signed();
                summary.count += 1;
                summary.suspect_count += usize::from(item.suspect.is_some());
            } else {
                entry.previous += item.signed();
                summary.previous += item.signed();
                summary.has_previous = true;
            }
        }
        summary.categories = sums.into_values().collect();
        // 많이 쓴 순서. 분류하지 않은 것은 맨 뒤.
        summary
            .categories
            .sort_by_key(|sum| (sum.category.is_none(), -sum.spent));
        Ok(summary)
    }
}
