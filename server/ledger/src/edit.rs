//! 내역 고치기. 모든 변경은 묶음(batch)으로 남겨 통째로 되돌릴 수 있다.

use std::collections::BTreeMap;

use chrono::{Local, NaiveDateTime};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    COLUMNS, Ledger, Result, Transaction, db, get, key, lock, proved,
    review::{Guess, distance, review},
    row,
    settle::{self, ReportBody, ReportChart},
};

/// 처음 깔아 두는 분류. 이 뒤로는 `ledger_category` 표가 기준이다.
const DEFAULT_CATEGORIES: [&str; 10] = [
    "식비", "카페", "장보기", "교통", "쇼핑", "구독", "의료", "문화", "생활", "기타",
];

/// 지운 분류의 내역이 옮겨 가는 분류. 지우거나 이름을 바꿀 수 없다.
pub const FALLBACK_CATEGORY: &str = "기타";

/// 분류 이름의 최대 글자 수.
const MAX_CATEGORY_CHARS: usize = 12;

/// 한 번에 할 수 있는 변경 수.
const MAX_CHANGES: usize = 400;

/// 변경 하나. `ids`는 내역 id(앞 여섯 글자 이상이면 줄여 써도 된다).
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    /// 적은 값만 고친다. 금액을 적으면 확인 표시가 풀린다. 빈 글자는 분류·메모를 지운다.
    Update {
        ids: Vec<String>,
        amount: Option<i64>,
        merchant: Option<String>,
        category: Option<String>,
        memo: Option<String>,
        occurred_at: Option<String>,
        kind: Option<String>,
        reason: Option<String>,
    },
    /// 가맹점을 분류한다. 지난 내역과 앞으로 들어올 내역에 모두 적용한다.
    Label {
        merchant: String,
        category: String,
        reason: Option<String>,
    },
    /// 같은 가맹점 이름을 모두 바꾼다.
    Rename {
        merchant: String,
        to: String,
        reason: Option<String>,
    },
    /// 금액이 맞다고 보고 확인 표시를 푼다.
    Confirm {
        ids: Vec<String>,
        reason: Option<String>,
    },
    /// 누적 금액으로 셈한 금액으로 고친다.
    Accept {
        ids: Vec<String>,
        reason: Option<String>,
    },
    Add {
        occurred_at: String,
        merchant: String,
        amount: i64,
        kind: Option<String>,
        category: Option<String>,
        memo: Option<String>,
        reason: Option<String>,
    },
    Delete {
        ids: Vec<String>,
        reason: Option<String>,
    },
    /// 상담에 쓸 사용자 정보(수입, 다른 카드, 목표)를 통째로 바꿔 적는다.
    Profile { text: String },
    /// 새 분류를 만든다.
    AddCategory { name: String, reason: Option<String> },
    /// 분류 이름을 바꾼다. 그 분류의 내역과 가맹점 규칙도 새 이름을 따른다.
    RenameCategory {
        name: String,
        to: String,
        reason: Option<String>,
    },
    /// 분류를 지운다. 그 분류의 내역과 가맹점 규칙은 "기타"로 옮긴다.
    RemoveCategory { name: String, reason: Option<String> },
    /// 하루 정산의 글과 차트를 바꾼다. 적지 않은 것은 두고, 숫자는 지금 내역으로 다시 셈한다.
    Report {
        date: String,
        analysis: Option<String>,
        /// 적으면 차트 목록을 통째로 바꾼다. 빈 목록이면 모두 뺀다.
        charts: Option<Vec<ReportChart>>,
        reason: Option<String>,
    },
}

/// 바뀐 내역 하나. 없던 내역이면 `before`가, 지운 내역이면 `after`가 없다.
#[derive(Debug, Clone, Serialize)]
pub struct Edit {
    pub before: Option<Transaction>,
    pub after: Option<Transaction>,
    pub reason: Option<String>,
}

/// 한 번에 저장한 변경 묶음.
#[derive(Debug, Clone, Serialize)]
pub struct Batch {
    pub id: String,
    pub created_at: String,
    /// `agent` · `user` · `scan`
    pub actor: String,
    pub undone: bool,
    /// 이 묶음이 바꾼 지출 합계.
    pub delta: i64,
    pub edits: Vec<Edit>,
    /// 고친 하루 정산.
    pub reports: Vec<ReportEdit>,
}

/// 고친 하루 정산 하나. 무엇이 바뀌었는지만 알린다.
#[derive(Debug, Clone, Serialize)]
pub struct ReportEdit {
    pub date: String,
    pub analysis: bool,
    /// 차트가 바뀌었으면 (전, 후) 개수.
    pub charts: Option<(usize, usize)>,
    pub reason: Option<String>,
}

/// 되돌린 결과.
#[derive(Debug, Serialize)]
pub struct Undone {
    pub restored: usize,
    /// 그 뒤에 또 바뀌어 그대로 둔 값이 있는 내역 수.
    pub kept: usize,
}

/// 아직 분류하지 않은 가맹점.
#[derive(Debug, Clone, Serialize)]
pub struct Unlabeled {
    pub merchant: String,
    pub count: usize,
    pub total: i64,
}

/// 가맹점 이름에서 띄어쓰기·기호·회사 표시를 뺀 비교용 글자.
pub(crate) fn merchant_key(merchant: &str) -> String {
    merchant
        .replace("(주)", "")
        .replace('㈜', "")
        .replace("주식회사", "")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 적어 둔 분류. 똑같은 이름이 없으면 긴 이름(다섯 글자부터)은 한 글자 틀린 것까지 같은 곳으로 본다.
fn rule_for(conn: &Connection, merchant: &str) -> Result<Option<String>> {
    let wanted = merchant_key(merchant);
    if wanted.is_empty() {
        return Ok(None);
    }
    if let Some(found) = kept(conn, "rule", &wanted)? {
        return Ok(Some(found));
    }
    if wanted.chars().count() < 5 {
        return Ok(None);
    }
    let mut statement = conn
        .prepare("SELECT target, value FROM ledger_note WHERE kind='rule' ORDER BY target")
        .map_err(db)?;
    let rules = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    Ok(rules
        .into_iter()
        .find(|(name, _)| name.chars().count() >= 5 && distance(name, &wanted) == 1)
        .map(|(_, category)| category))
}

/// 새 내역의 분류. 취소 알림은 같은 금액으로 승인됐던 원래 결제를 따른다.
pub(crate) fn category_for(conn: &Connection, item: &Transaction) -> Result<Option<String>> {
    if let Some(category) = rule_for(conn, &item.merchant)? {
        return Ok(Some(category));
    }
    if item.kind != "cancel" {
        return Ok(None);
    }
    let wanted = merchant_key(&item.merchant);
    Ok(live_rows(conn)?
        .into_iter()
        .find(|row| {
            row.kind != "cancel"
                && row.amount == item.amount
                && row.occurred_at <= item.occurred_at
                && distance(&merchant_key(&row.merchant), &wanted) <= 1
        })
        .and_then(|row| row.category))
}

fn kept(conn: &Connection, kind: &str, target: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM ledger_note WHERE kind=?1 AND target=?2",
        [kind, target],
        |row| row.get(0),
    )
    .optional()
    .map_err(db)
}

fn keep(conn: &Connection, kind: &str, target: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => conn.execute(
            "INSERT OR REPLACE INTO ledger_note (kind, target, value) VALUES (?1, ?2, ?3)",
            [kind, target, value],
        ),
        None => conn.execute(
            "DELETE FROM ledger_note WHERE kind=?1 AND target=?2",
            [kind, target],
        ),
    }
    .map_err(db)?;
    Ok(())
}

/// 내역을 저장한다(있으면 덮어쓴다). `live`가 거짓이면 지운 것으로 표시만 해서, 다시 읽어도 되살아나지 않게 한다.
pub(crate) fn save(conn: &Connection, item: &Transaction, live: bool) -> Result<()> {
    let now = now();
    conn.execute(
        "INSERT INTO ledger_tx (id, occurred_at, merchant, amount, kind, card, installment, cumulative, suspect, category, memo, created_at, deleted_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET occurred_at=?2, merchant=?3, amount=?4, kind=?5, card=?6, installment=?7,
           cumulative=?8, suspect=?9, category=?10, memo=?11, deleted_at=?13",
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
            item.memo,
            now,
            (!live).then_some(&now)
        ],
    )
    .map_err(db)?;
    Ok(())
}

fn now() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub(crate) fn live_rows(conn: &Connection) -> Result<Vec<Transaction>> {
    conn.prepare(&format!(
        "SELECT {COLUMNS} FROM ledger_tx WHERE deleted_at IS NULL ORDER BY occurred_at DESC, id"
    ))
    .map_err(db)?
    .query_map([], row)
    .map_err(db)?
    .collect::<std::result::Result<Vec<_>, _>>()
    .map_err(db)
}

/// 줄여 쓴 id를 온전한 내역으로. 겹치면 거절한다.
fn find(conn: &Connection, id: &str) -> Result<Transaction> {
    let id = id.trim().trim_start_matches('#');
    if id.len() < 6 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("내역 id가 잘못됐습니다: {id}"));
    }
    let mut found = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM ledger_tx WHERE substr(id, 1, length(?1)) = ?1 AND deleted_at IS NULL LIMIT 2"
        ))
        .map_err(db)?
        .query_map([id], row)
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    if found.len() > 1 {
        return Err(format!("id가 겹칩니다. 더 길게 적으세요: {id}"));
    }
    found
        .pop()
        .ok_or_else(|| format!("내역을 찾을 수 없습니다: {id}"))
}

/// 처음이면 기본 분류를 깐다.
pub(crate) fn seed_categories(conn: &Connection) -> Result<()> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM ledger_category", [], |row| row.get(0))
        .map_err(db)?;
    if count == 0 {
        for (position, name) in DEFAULT_CATEGORIES.iter().enumerate() {
            conn.execute(
                "INSERT INTO ledger_category (name, position) VALUES (?1, ?2)",
                params![name, position as i64],
            )
            .map_err(db)?;
        }
    }
    Ok(())
}

/// 쓸 수 있는 분류(순서대로).
pub(crate) fn category_names(conn: &Connection) -> Result<Vec<String>> {
    conn.prepare("SELECT name FROM ledger_category ORDER BY position, name")
        .map_err(db)?
        .query_map([], |row| row.get(0))
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)
}

fn category_position(conn: &Connection, name: &str) -> Result<Option<i64>> {
    conn.query_row(
        "SELECT position FROM ledger_category WHERE name=?1",
        [name],
        |row| row.get(0),
    )
    .optional()
    .map_err(db)
}

fn category(conn: &Connection, text: &str) -> Result<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if category_position(conn, text)?.is_some() {
        return Ok(Some(text.to_owned()));
    }
    Err(format!(
        "없는 분류입니다: {text} (쓸 수 있는 분류: {}. 새 분류는 add_category로 먼저 만든다)",
        category_names(conn)?.join(", ")
    ))
}

/// 새 분류 이름. 앞뒤 공백을 떼고, 비었거나 너무 길거나 "미분류"이면 거절한다.
fn category_name(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_CATEGORY_CHARS || text.chars().any(char::is_control) {
        return Err(format!("분류 이름은 1~{MAX_CATEGORY_CHARS}자입니다: {text}"));
    }
    if text == "미분류" {
        return Err("\"미분류\"는 분류가 없다는 뜻이라 이름으로 쓸 수 없습니다".into());
    }
    Ok(text.to_owned())
}

fn when(text: &str) -> Result<String> {
    NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M")
        .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
        .map_err(|_| format!("시각은 YYYY-MM-DD HH:MM으로 적으세요: {text}"))
}

fn kind(text: Option<&str>) -> Result<String> {
    match text.unwrap_or("approval") {
        kind @ ("approval" | "cancel") => Ok(kind.to_owned()),
        other => Err(format!("kind는 approval 또는 cancel입니다: {other}")),
    }
}

fn positive(amount: i64) -> Result<i64> {
    if amount > 0 {
        Ok(amount)
    } else {
        Err("금액은 0보다 커야 합니다".into())
    }
}

fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn json(item: Option<&Transaction>) -> Result<Value> {
    serde_json::to_value(item).map_err(|error| error.to_string())
}

/// 쓰는 중인 묶음.
struct Draft<'a> {
    conn: &'a Connection,
    batch: String,
    count: i64,
}

impl Draft<'_> {
    fn record(
        &mut self,
        kind: &str,
        target: &str,
        before: &Value,
        after: &Value,
        reason: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO ledger_edit (batch, seq, kind, target, before, after, reason) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![self.batch, self.count, kind, target, before.to_string(), after.to_string(), reason],
            )
            .map_err(db)?;
        self.count += 1;
        Ok(())
    }

    /// 내역 하나를 바꾼다. `before`가 없으면 새로 넣고, `after`가 없으면 지운다. 같으면 남기지 않는다.
    fn tx(
        &mut self,
        before: Option<&Transaction>,
        after: Option<&Transaction>,
        reason: Option<&str>,
    ) -> Result<()> {
        if before == after {
            return Ok(());
        }
        let Some(item) = after.or(before) else {
            return Ok(());
        };
        save(self.conn, item, after.is_some())?;
        self.record("tx", &item.id, &json(before)?, &json(after)?, reason)
    }

    fn note(
        &mut self,
        kind: &str,
        target: &str,
        value: Option<&str>,
        reason: Option<&str>,
    ) -> Result<()> {
        let before = kept(self.conn, kind, target)?;
        if before.as_deref() == value {
            return Ok(());
        }
        keep(self.conn, kind, target, value)?;
        self.record(kind, target, &before.into(), &value.into(), reason)
    }

    /// 분류 표를 바꾼다. `before`·`after`는 자리 번호이고, 없으면 `None`(없던 분류·지운 분류).
    fn category_row(
        &mut self,
        name: &str,
        before: Option<i64>,
        after: Option<i64>,
        reason: Option<&str>,
    ) -> Result<()> {
        match after {
            Some(position) => self.conn.execute(
                "INSERT OR REPLACE INTO ledger_category (name, position) VALUES (?1, ?2)",
                params![name, position],
            ),
            None => self
                .conn
                .execute("DELETE FROM ledger_category WHERE name=?1", [name]),
        }
        .map_err(db)?;
        self.record("category", name, &before.into(), &after.into(), reason)
    }

    /// 한 분류의 내역과 가맹점 규칙을 다른 분류로 옮긴다.
    fn move_category(&mut self, from: &str, to: &str, reason: Option<&str>) -> Result<()> {
        for before in live_rows(self.conn)? {
            if before.category.as_deref() == Some(from) {
                let after = Transaction {
                    category: Some(to.to_owned()),
                    ..before.clone()
                };
                self.tx(Some(&before), Some(&after), reason)?;
            }
        }
        let targets = self
            .conn
            .prepare("SELECT target FROM ledger_note WHERE kind='rule' AND value=?1")
            .map_err(db)?
            .query_map([from], |row| row.get::<_, String>(0))
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        for target in targets {
            self.note("rule", &target, Some(to), reason)?;
        }
        Ok(())
    }

    /// 이름이 같은 가맹점의 내역.
    fn same_merchant(&self, merchant: &str) -> Result<Vec<Transaction>> {
        let wanted = merchant_key(merchant);
        let mut rows = live_rows(self.conn)?;
        rows.retain(|row| !wanted.is_empty() && merchant_key(&row.merchant) == wanted);
        if rows.is_empty() {
            return Err(format!("가맹점을 찾을 수 없습니다: {merchant}"));
        }
        Ok(rows)
    }

    fn apply(&mut self, change: &Change) -> Result<()> {
        let conn = self.conn;
        match change {
            Change::Update {
                ids,
                amount,
                merchant,
                category: label,
                memo,
                occurred_at,
                kind: new_kind,
                reason,
            } => {
                for id in ids {
                    let before = find(conn, id)?;
                    let mut after = before.clone();
                    if let Some(amount) = amount {
                        after.amount = positive(*amount)?;
                        // 직접 확인한 금액이다.
                        after.suspect = None;
                    }
                    if let Some(merchant) = merchant {
                        after.merchant = merchant.trim().to_owned();
                    }
                    if let Some(label) = label {
                        after.category = category(conn, label)?;
                    }
                    if let Some(memo) = memo {
                        after.memo = filled(memo);
                    }
                    if let Some(occurred_at) = occurred_at {
                        after.occurred_at = when(occurred_at)?;
                    }
                    if new_kind.is_some() {
                        after.kind = kind(new_kind.as_deref())?;
                    }
                    self.tx(Some(&before), Some(&after), reason.as_deref())?;
                }
            }
            Change::Label {
                merchant,
                category: label,
                reason,
            } => {
                let label = category(conn, label)?;
                let wanted = merchant_key(merchant);
                let previous = kept(conn, "rule", &wanted)?;
                for before in self.same_merchant(merchant)? {
                    // 한 건만 따로 분류해 둔 내역은 그대로 둔다.
                    if before.category.is_some()
                        && previous.is_some()
                        && before.category != previous
                    {
                        continue;
                    }
                    let after = Transaction {
                        category: label.clone(),
                        ..before.clone()
                    };
                    self.tx(Some(&before), Some(&after), reason.as_deref())?;
                }
                self.note("rule", &wanted, label.as_deref(), reason.as_deref())?;
            }
            Change::Rename {
                merchant,
                to,
                reason,
            } => {
                let to = filled(to).ok_or("바꿀 이름이 비어 있습니다")?;
                let rule = rule_for(conn, &to)?;
                for before in self.same_merchant(merchant)? {
                    let after = Transaction {
                        merchant: to.clone(),
                        category: before.category.clone().or_else(|| rule.clone()),
                        ..before.clone()
                    };
                    self.tx(Some(&before), Some(&after), reason.as_deref())?;
                }
            }
            Change::Confirm { ids, reason } => {
                for id in ids {
                    let before = find(conn, id)?;
                    let after = Transaction {
                        suspect: None,
                        ..before.clone()
                    };
                    self.tx(Some(&before), Some(&after), reason.as_deref())?;
                }
            }
            Change::Accept { ids, reason } => {
                for id in ids {
                    let before = find(conn, id)?;
                    let found = if before.suspect.is_some() {
                        review(conn, &before)?
                    } else {
                        None
                    };
                    let amount = found
                        .filter(|found| found.guess == Guess::Misread)
                        .and_then(|found| found.expected)
                        .ok_or_else(|| format!("누적 금액으로 셈한 금액이 없습니다: {id}"))?;
                    let after = Transaction {
                        amount,
                        suspect: None,
                        ..before.clone()
                    };
                    let reason = reason.as_deref().unwrap_or("누적 금액으로 계산");
                    self.tx(Some(&before), Some(&after), Some(reason))?;
                }
            }
            Change::Add {
                occurred_at,
                merchant,
                amount,
                kind: new_kind,
                category: label,
                memo,
                reason,
            } => {
                let mut item = Transaction {
                    id: String::new(),
                    occurred_at: when(occurred_at)?,
                    merchant: merchant.trim().to_owned(),
                    amount: positive(*amount)?,
                    kind: kind(new_kind.as_deref())?,
                    card: None,
                    installment: None,
                    cumulative: None,
                    suspect: None,
                    category: label.as_deref().map(|label| category(conn, label)).transpose()?.flatten(),
                    memo: memo.as_deref().and_then(filled),
                };
                if let Some(twin) = live_rows(conn)?.into_iter().find(|row| {
                    row.occurred_at == item.occurred_at
                        && row.amount == item.amount
                        && row.kind == item.kind
                }) {
                    return Err(format!(
                        "같은 시각·금액의 내역이 이미 있습니다: #{}",
                        twin.short_id()
                    ));
                }
                item.id = key(&item.occurred_at, item.amount, &item.kind);
                // 처음 읽은 금액으로 만든 id를 고친 내역이 쓰고 있으면 새 id를 만든다.
                if get(conn, &item.id)?.is_some_and(|(_, live)| live) {
                    item.id = key(&item.occurred_at, item.amount, &self.batch);
                }
                if item.category.is_none() {
                    item.category = category_for(conn, &item)?;
                }
                self.tx(None, Some(&item), reason.as_deref())?;
            }
            Change::Delete { ids, reason } => {
                for id in ids {
                    let before = find(conn, id)?;
                    self.tx(Some(&before), None, reason.as_deref())?;
                }
            }
            Change::Profile { text } => {
                self.note("profile", "", filled(text).as_deref(), None)?;
            }
            Change::AddCategory { name, reason } => {
                let name = category_name(name)?;
                if category_position(conn, &name)?.is_some() {
                    return Err(format!("이미 있는 분류입니다: {name}"));
                }
                let last: Option<i64> = conn
                    .query_row("SELECT MAX(position) FROM ledger_category", [], |row| row.get(0))
                    .map_err(db)?;
                self.category_row(&name, None, Some(last.map_or(0, |last| last + 1)), reason.as_deref())?;
            }
            Change::RenameCategory { name, to, reason } => {
                let name = name.trim();
                let position = category_position(conn, name)?
                    .ok_or_else(|| format!("없는 분류입니다: {name}"))?;
                if name == FALLBACK_CATEGORY {
                    return Err(format!("\"{FALLBACK_CATEGORY}\"는 이름을 바꿀 수 없습니다"));
                }
                let to = category_name(to)?;
                if to == name {
                    return Ok(());
                }
                if category_position(conn, &to)?.is_some() {
                    return Err(format!("이미 있는 분류입니다: {to}"));
                }
                self.category_row(name, Some(position), None, reason.as_deref())?;
                self.category_row(&to, None, Some(position), reason.as_deref())?;
                self.move_category(name, &to, reason.as_deref())?;
            }
            Change::RemoveCategory { name, reason } => {
                let name = name.trim();
                let position = category_position(conn, name)?
                    .ok_or_else(|| format!("없는 분류입니다: {name}"))?;
                if name == FALLBACK_CATEGORY {
                    return Err(format!("\"{FALLBACK_CATEGORY}\"는 지울 수 없습니다. 어디에도 안 맞는 내역이 가는 곳입니다"));
                }
                self.category_row(name, Some(position), None, reason.as_deref())?;
                self.move_category(name, FALLBACK_CATEGORY, reason.as_deref())?;
            }
            Change::Report { date, analysis, charts, reason } => {
                if let Some((before, after)) = settle::revise(conn, date, analysis.as_deref(), charts.as_deref())? {
                    let value = |body: &ReportBody| serde_json::to_value(body).map_err(|error| error.to_string());
                    self.record("report", date, &value(&before)?, &value(&after)?, reason.as_deref())?;
                }
            }
        }
        Ok(())
    }
}

/// 변경들을 한 묶음으로 저장하고 묶음 id를 돌려준다. 하나라도 안 되면 아무것도 저장하지 않고 이유를 모두 돌려준다.
fn apply(conn: &mut Connection, actor: &str, changes: &[Change]) -> Result<Option<String>> {
    if changes.is_empty() || changes.len() > MAX_CHANGES {
        return Err(format!("변경은 한 번에 1~{MAX_CHANGES}개입니다"));
    }
    let transaction = conn.transaction().map_err(db)?;
    let mut draft = Draft {
        conn: &transaction,
        batch: uuid::Uuid::new_v4().simple().to_string()[..8].to_owned(),
        count: 0,
    };
    let mut errors = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        if let Err(error) = draft.apply(change) {
            errors.push(if changes.len() == 1 {
                error
            } else {
                format!("{}번째 변경: {error}", index + 1)
            });
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    if draft.count == 0 {
        return Ok(None);
    }
    // 이 변경으로 누적이 이어져 풀리는 확인 표시도 함께 적어, 되돌리면 돌아오게 한다.
    for before in proved(&transaction)? {
        let after = Transaction {
            suspect: None,
            ..before.clone()
        };
        draft.tx(Some(&before), Some(&after), Some("누적 금액과 일치"))?;
    }
    let batch = draft.batch;
    transaction
        .execute(
            "INSERT INTO ledger_batch (id, created_at, actor) VALUES (?1, ?2, ?3)",
            params![batch, now(), actor],
        )
        .map_err(db)?;
    transaction.commit().map_err(db)?;
    Ok(Some(batch))
}

/// 읽는 중에 바로잡은 내역을 기록하며 저장한다(이미 열린 연결에서 부른다).
pub(crate) fn correct(
    conn: &Connection,
    before: &Transaction,
    after: &Transaction,
    reason: &str,
) -> Result<()> {
    let mut draft = Draft {
        conn,
        batch: uuid::Uuid::new_v4().simple().to_string()[..8].to_owned(),
        count: 0,
    };
    draft.tx(Some(before), Some(after), Some(reason))?;
    conn.execute(
        "INSERT INTO ledger_batch (id, created_at, actor) VALUES (?1, ?2, 'scan')",
        params![draft.batch, now()],
    )
    .map_err(db)?;
    Ok(())
}

impl Ledger {
    /// 변경들을 한 묶음으로 저장한다. 바뀐 것이 없으면 `None`.
    pub fn apply(&self, actor: &str, changes: &[Change]) -> Result<Option<Batch>> {
        let batch = apply(&mut lock(&self.conn), actor, changes)?;
        batch.map(|id| self.batch(&id)).transpose()
    }

    pub fn batch(&self, id: &str) -> Result<Batch> {
        let conn = lock(&self.conn);
        let (created_at, actor, undone) = conn
            .query_row(
                "SELECT created_at, actor, undone_at IS NOT NULL FROM ledger_batch WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(db)?
            .ok_or_else(|| format!("변경 기록을 찾을 수 없습니다: {id}"))?;
        let rows = conn
            .prepare("SELECT before, after, reason FROM ledger_edit WHERE batch=?1 AND kind='tx' ORDER BY seq")
            .map_err(db)?
            .query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let parse = |text: &str| {
            serde_json::from_str::<Option<Transaction>>(text)
                .map_err(|error| format!("변경 기록을 읽지 못했습니다: {error}"))
        };
        let mut edits = Vec::new();
        for (before, after, reason) in rows {
            edits.push(Edit {
                before: parse(&before)?,
                after: parse(&after)?,
                reason,
            });
        }
        let reports = conn
            .prepare("SELECT target, before, after, reason FROM ledger_edit WHERE batch=?1 AND kind='report' ORDER BY seq")
            .map_err(db)?
            .query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?
            .into_iter()
            .map(|(date, before, after, reason)| {
                let (before, after) = (report_body(&before)?, report_body(&after)?);
                Ok(ReportEdit {
                    date,
                    analysis: before.analysis != after.analysis,
                    charts: (before.charts != after.charts).then(|| (before.charts.len(), after.charts.len())),
                    reason,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let signed = |item: &Option<Transaction>| item.as_ref().map_or(0, Transaction::signed);
        Ok(Batch {
            id: id.to_owned(),
            created_at,
            actor,
            undone,
            delta: edits
                .iter()
                .map(|edit| signed(&edit.after) - signed(&edit.before))
                .sum(),
            edits,
            reports,
        })
    }

    /// 최근 변경 묶음의 id(최신부터).
    pub fn recent_batches(&self, limit: u32) -> Result<Vec<String>> {
        lock(&self.conn)
            .prepare("SELECT id FROM ledger_batch ORDER BY rowid DESC LIMIT ?1")
            .map_err(db)?
            .query_map([limit], |row| row.get(0))
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)
    }

    /// 묶음을 되돌린다. 그 뒤에 또 바뀐 값은 건드리지 않는다.
    pub fn undo(&self, id: &str) -> Result<Undone> {
        let mut conn = lock(&self.conn);
        let transaction = conn.transaction().map_err(db)?;
        let marked = transaction
            .execute(
                "UPDATE ledger_batch SET undone_at=?2 WHERE id=?1 AND undone_at IS NULL",
                params![id, now()],
            )
            .map_err(db)?;
        if marked == 0 {
            return Err("이미 되돌렸거나 없는 변경입니다".into());
        }
        let edits = transaction
            .prepare("SELECT kind, target, before, after FROM ledger_edit WHERE batch=?1 ORDER BY seq DESC")
            .map_err(db)?
            .query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let mut undone = Undone {
            restored: 0,
            kept: 0,
        };
        let parse =
            |text: &str| serde_json::from_str::<Value>(text).map_err(|error| error.to_string());
        for (kind, target, before, after) in edits {
            let (before, after) = (parse(&before)?, parse(&after)?);
            let restored = if kind == "tx" {
                undo_tx(&transaction, &target, &before, &after)?
            } else if kind == "report" {
                let body = |value: Value| serde_json::from_value::<ReportBody>(value).map_err(|error| error.to_string());
                if !settle::restore(&transaction, &target, &body(before)?, &body(after)?)? {
                    undone.kept += 1;
                } else {
                    undone.restored += 1;
                }
                continue;
            } else if kind == "category" {
                // 지운 분류는 제자리에 되살리고, 만든 분류는 뺀다.
                if let Some(position) = before.as_i64() {
                    transaction
                        .execute(
                            "INSERT OR IGNORE INTO ledger_category (name, position) VALUES (?1, ?2)",
                            params![target, position],
                        )
                        .map_err(db)?;
                } else {
                    transaction
                        .execute("DELETE FROM ledger_category WHERE name=?1", [&target])
                        .map_err(db)?;
                }
                continue;
            } else {
                if kept(&transaction, &kind, &target)?.as_deref() == after.as_str() {
                    keep(&transaction, &kind, &target, before.as_str())?;
                }
                continue;
            };
            if restored {
                undone.restored += 1;
            } else {
                undone.kept += 1;
            }
        }
        transaction.commit().map_err(db)?;
        Ok(undone)
    }

    /// 쓸 수 있는 분류와 각 분류의 내역 수(순서대로).
    pub fn categories(&self) -> Result<Vec<(String, usize)>> {
        let conn = lock(&self.conn);
        let rows = live_rows(&conn)?;
        Ok(category_names(&conn)?
            .into_iter()
            .map(|name| {
                let count = rows
                    .iter()
                    .filter(|row| row.category.as_deref() == Some(name.as_str()))
                    .count();
                (name, count)
            })
            .collect())
    }

    /// 상담에 쓸 사용자 정보.
    pub fn profile(&self) -> Result<Option<String>> {
        kept(&lock(&self.conn), "profile", "")
    }

    /// 분류가 없는 가맹점을 쓴 돈이 많은 순서로.
    pub fn unlabeled(&self) -> Result<Vec<Unlabeled>> {
        let mut found: BTreeMap<String, Unlabeled> = BTreeMap::new();
        for item in live_rows(&lock(&self.conn))? {
            let key = merchant_key(&item.merchant);
            if item.category.is_some() || key.is_empty() {
                continue;
            }
            let entry = found.entry(key).or_insert_with(|| Unlabeled {
                merchant: item.merchant.clone(),
                count: 0,
                total: 0,
            });
            entry.count += 1;
            entry.total += item.signed();
        }
        let mut found: Vec<_> = found.into_values().collect();
        found.sort_by_key(|item| -item.total);
        Ok(found)
    }
}

fn report_body(text: &str) -> Result<ReportBody> {
    serde_json::from_str(text).map_err(|error| format!("변경 기록을 읽지 못했습니다: {error}"))
}

/// 내역 하나를 되돌린다. 그 뒤에 다른 값으로 바뀐 칸이 있으면 그 칸은 두고 `false`.
fn undo_tx(conn: &Connection, id: &str, before: &Value, after: &Value) -> Result<bool> {
    let Some((current, live)) = get(conn, id)? else {
        return Ok(false);
    };
    let Some(before) = before.as_object() else {
        // 넣었던 내역은 뺀다.
        save(conn, &current, false)?;
        return Ok(true);
    };
    let Some(after) = after.as_object() else {
        // 지웠던 내역은 되살린다.
        save(conn, &current, true)?;
        return Ok(true);
    };
    let mut value = json(Some(&current))?;
    let mut clean = true;
    for (field, old) in before {
        if after.get(field) == Some(old) {
            continue;
        }
        if value.get(field) == after.get(field) {
            value[field] = old.clone();
        } else {
            clean = false;
        }
    }
    let item: Transaction = serde_json::from_value(value).map_err(|error| error.to_string())?;
    save(conn, &item, live)?;
    Ok(clean)
}
