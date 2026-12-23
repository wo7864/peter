//! 가계부 대화 전용 도구. 가계부 대화에만 주고, 다른 대화와 바깥 MCP에는 보이지 않는다.

use std::{fmt::Write as _, sync::Arc};

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset, parse_input},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Batch, Change, Filter, Guess, Ledger, Transaction, edit::Edit};

/// 한 번에 보여 주는 내역 수의 기본값과 최댓값.
const DEFAULT_ROWS: usize = 60;
const MAX_ROWS: usize = 200;
/// 고친 결과를 글로 되짚어 줄 줄 수.
const ECHO_ROWS: usize = 12;

pub fn toolset(ledger: &Arc<Ledger>) -> Toolset {
    Toolset::new(
        "ledger",
        "가계부",
        "카드 결제 내역을 읽고, 고치고, 분류하고, 되돌리는 도구.",
    )
    .with(ReadTool(Arc::clone(ledger)))
    .with(QueryTool(Arc::clone(ledger)))
    .with(WriteTool(Arc::clone(ledger)))
    .with(UndoTool(Arc::clone(ledger)))
}

pub fn won(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    format!("{}{out}원", if value < 0 { "-" } else { "" })
}

fn line(item: &Transaction) -> String {
    let mut text = format!(
        "#{} {} {} {} [{}]",
        item.short_id(),
        item.occurred_at,
        if item.merchant.is_empty() {
            "(이름 없음)"
        } else {
            &item.merchant
        },
        won(item.signed()),
        item.category.as_deref().unwrap_or("미분류"),
    );
    if let Some(installment) = item.installment.as_deref().filter(|text| *text != "일시불") {
        let _ = write!(text, " {installment}");
    }
    if item.suspect.is_some() {
        text.push_str(" 확인필요");
    }
    if let Some(memo) = &item.memo {
        let _ = write!(text, " 메모:{memo}");
    }
    text
}

/// 한 달 요약 글(합계·건수·분류별·지난달과 비교·사용자 정보). 요약 카드 블록은 넣지 않는다.
/// 도구 `summary`와, 대화 메시지에 미리 붙이는 요약이 같은 글을 쓴다.
pub fn month_note(ledger: &Ledger, month: &str) -> Result<String, String> {
    let sum = ledger.summary(month)?;
    let mut out = String::new();
    if let Ok(first) = chrono::NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d") {
        let last = first.checked_add_months(chrono::Months::new(1)).and_then(|next| next.pred_opt()).unwrap_or(first);
        let gaps = ledger.unread(first, last);
        if !gaps.is_empty() {
            let _ = writeln!(out, "{}. \"결제가 없었다\"고 단정하지 말고 이 점을 먼저 알린다.", crate::unread_sentence(&gaps));
        }
    }
    let _ = write!(
        out,
            "{} 1~{}일 지출 {} ({}건, 확인 필요 {}건)\n",
            sum.month,
            sum.through,
            won(sum.spent),
            sum.count,
            sum.suspect_count
        );
        let versus = if sum.partial {
            "지난달 같은 기간"
        } else {
            "지난달"
        };
        if sum.has_previous {
            let _ = writeln!(
                out,
                "{versus} {} (차이 {})",
                won(sum.previous),
                won(sum.spent - sum.previous)
            );
        } else {
            let _ = writeln!(out, "{versus} 내역이 없어 견줄 수 없음");
        }
        for item in &sum.categories {
            let _ = writeln!(
                out,
                "- {}: {} {}건, {versus} {}",
                item.category.as_deref().unwrap_or("미분류"),
                won(item.spent),
                item.count,
                won(item.previous)
            );
        }
        let _ = writeln!(
            out,
            "사용자 정보: {}",
            ledger.profile()?.as_deref().unwrap_or("적어 둔 것 없음")
        );
    Ok(out)
}

struct ReadTool(Arc<Ledger>);

#[derive(Debug, Deserialize)]
struct ReadInput {
    what: String,
    month: Option<String>,
    date: Option<String>,
    from: Option<String>,
    to: Option<String>,
    merchant: Option<String>,
    category: Option<String>,
    #[serde(default)]
    uncategorized: bool,
    limit: Option<usize>,
}

impl ReadTool {
    fn read(&self, input: ReadInput) -> Result<String, String> {
        match input.what.as_str() {
            "summary" => self.summary(input.month),
            "transactions" => self.transactions(input),
            "suspects" => self.suspects(input.month.as_deref()),
            "unlabeled" => self.unlabeled(),
            "categories" => self.categories(),
            "history" => self.history(),
            "report" => self.report(input.date),
            other => Err(format!("없는 what입니다: {other}")),
        }
    }

    fn summary(&self, month: Option<String>) -> Result<String, String> {
        let month = month.unwrap_or_else(|| chrono::Local::now().format("%Y-%m").to_string());
        let mut out = month_note(&self.0, &month)?;
        out.push_str("화면에 요약 카드를 보이려면 답에 이 블록을 그대로 넣는다(숫자는 카드가 채운다):\n");
        out.push_str(&block(
            &format!("sum-{month}"),
            &json!({"id": "root", "component": "LedgerSummary", "month": month}),
        ));
        Ok(out)
    }

    fn transactions(&self, input: ReadInput) -> Result<String, String> {
        let (mut from, mut to) = (input.from, input.to);
        if let Some(month) = input.month {
            from.get_or_insert(format!("{month}-01"));
            to.get_or_insert(format!("{month}-31"));
        }
        let items = self.0.search(&Filter {
            from,
            to,
            merchant: input.merchant,
            category: input.category,
            uncategorized: input.uncategorized,
        })?;
        let total: i64 = items.iter().map(Transaction::signed).sum();
        let limit = input.limit.unwrap_or(DEFAULT_ROWS).clamp(1, MAX_ROWS);
        let mut out = format!("{}건, 합계 {}\n", items.len(), won(total));
        for item in items.iter().take(limit) {
            out.push_str(&line(item));
            out.push('\n');
        }
        if items.len() > limit {
            let _ = writeln!(
                out,
                "(나머지 {}건은 보이지 않음. 조건을 좁히거나 limit을 늘린다)",
                items.len() - limit
            );
        }
        let today = chrono::Local::now().date_naive();
        let gaps = self.0.unread(today - chrono::Days::new(31), today);
        if !gaps.is_empty() {
            let _ = writeln!(out, "{}. 내역이 없다고 단정하지 말고 이 점을 함께 알린다.", crate::unread_sentence(&gaps));
        }
        Ok(out)
    }

    fn suspects(&self, month: Option<&str>) -> Result<String, String> {
        let mut items = self.0.suspects()?;
        items.retain(|(item, _)| month.is_none_or(|month| item.occurred_at.starts_with(month)));
        let mut out = format!("확인 필요 {}건\n", items.len());
        for (item, found) in items.iter().take(MAX_ROWS) {
            out.push_str(&line(item));
            let note = match found {
                None => "누적 금액과 맞음 → confirm".to_owned(),
                Some(found) => match (found.guess, found.expected) {
                    (Guess::Misread, Some(expected)) if found.confirmed => format!(
                        "숫자 오독, 누적으로 셈하면 {} (다음 알림도 일치) → accept",
                        won(expected)
                    ),
                    (Guess::Misread, Some(expected)) => format!(
                        "숫자 오독일 수 있음, 누적으로 셈하면 {} (다음 알림으로는 확인 안 됨)",
                        won(expected)
                    ),
                    (Guess::Missing, Some(expected)) if found.confirmed => format!(
                        "금액은 맞아 보이고 이 앞에 빠진 알림이 있음, 빠진 금액 합 {}",
                        won(expected - item.signed().abs())
                    ),
                    _ => found.reason.clone(),
                },
            };
            let _ = writeln!(out, "\n  └ {note}");
        }
        Ok(out)
    }

    fn categories(&self) -> Result<String, String> {
        let mut out = String::from("쓸 수 있는 분류\n");
        for (name, count) in self.0.categories()? {
            let _ = writeln!(out, "- {name}: {count}건");
        }
        Ok(out)
    }

    fn unlabeled(&self) -> Result<String, String> {
        let items = self.0.unlabeled()?;
        let mut out = format!("분류 안 된 가맹점 {}곳\n", items.len());
        for item in items.iter().take(MAX_ROWS) {
            let _ = writeln!(out, "{} | {}건 {}", item.merchant, item.count, won(item.total));
        }
        Ok(out)
    }

    fn report(&self, date: Option<String>) -> Result<String, String> {
        let found = match &date {
            Some(date) => self.0.report(date)?,
            None => self.0.reports(1)?.into_iter().next(),
        };
        let Some(report) = found else {
            return Err("하루 정산이 없습니다. 자정에 만들어지고, 화면의 ⋯ 메뉴 \"어제 정산 지금 만들기\"로도 만듭니다".to_owned());
        };
        Ok(format!(
            "{} 하루 정산\n글: {}\n차트: {}\n숫자: {}\n",
            report.date,
            report.analysis,
            serde_json::to_string(&report.charts).map_err(|error| error.to_string())?,
            serde_json::to_string(&report.facts).map_err(|error| error.to_string())?,
        ))
    }

    fn history(&self) -> Result<String, String> {
        let mut out = String::from("최근 변경(최신부터)\n");
        for id in self.0.recent_batches(10)? {
            let batch = self.0.batch(&id)?;
            let _ = writeln!(
                out,
                "batch {} {} {} {}건{}",
                batch.id,
                batch.created_at,
                match batch.actor.as_str() {
                    "agent" => "대화",
                    "user" => "사용자",
                    _ => "자동 읽기",
                },
                batch.edits.len(),
                if batch.undone { " (되돌림)" } else { "" }
            );
        }
        Ok(out)
    }
}

/// 답에 넣을 A2UI 블록.
fn block(surface: &str, root: &Value) -> String {
    let message =
        json!({"version": "1.0", "createSurface": {"surfaceId": surface, "components": [root]}});
    format!("```a2ui\n{message}\n```\n")
}

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "ledger_read".into(),
            description: "가계부를 읽는다. what: summary(한 달 합계·분류별 합계·지난달 비교·사용자 정보), transactions(내역 찾기와 합계), suspects(확인 필요 내역과 누적 금액으로 셈한 값), unlabeled(분류 안 된 가맹점), categories(쓸 수 있는 분류와 건수), history(최근 변경 묶음), report(하루 정산의 글·차트·숫자). 합계는 직접 더하지 말고 이 도구의 값을 쓴다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "what": {"type": "string", "enum": ["summary", "transactions", "suspects", "unlabeled", "categories", "history", "report"]},
                    "month": {"type": "string", "description": "YYYY-MM. summary는 비우면 이번 달"},
                    "date": {"type": "string", "description": "report: YYYY-MM-DD. 비우면 가장 최근 정산"},
                    "from": {"type": "string", "description": "transactions: YYYY-MM-DD부터"},
                    "to": {"type": "string", "description": "transactions: YYYY-MM-DD까지"},
                    "merchant": {"type": "string", "description": "transactions: 가맹점 이름 일부"},
                    "category": {"type": "string", "description": "transactions: 이 분류만. 쓸 수 있는 분류는 what=categories"},
                    "uncategorized": {"type": "boolean", "description": "transactions: 분류 안 된 것만"},
                    "limit": {"type": "integer", "description": "transactions: 보일 줄 수(기본 60, 최대 200)"}
                },
                "required": ["what"]
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<ReadInput>(input) {
            Ok(input) => self
                .read(input)
                .map_or_else(ToolOutput::error, ToolOutput::text),
            Err(output) => output,
        }
    }
}

struct QueryTool(Arc<Ledger>);

#[async_trait]
impl Tool for QueryTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "ledger_query".into(),
            description: "내역을 묶어 합계·건수를 한 번에 낸다. \"어디에 제일 많이 썼어\"(group_by=merchant), \"분류별 비중\"(category), \"월별·일별 추이\"(month·day), \"지난달보다 얼마 늘었어\"(compare)처럼 숫자를 묻는 질문은 내역을 나열해 읽지 말고 이 도구 한 번으로 답한다. 합계는 이 도구의 값을 쓴다. 근거 내역 목록이 필요할 때만 ledger_read transactions를 쓴다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "group_by": {"type": "string", "enum": ["merchant", "category", "month", "day"], "description": "묶는 기준. 비우면 전체 합계만"},
                    "metric": {"type": "string", "enum": ["total", "count"], "description": "가맹점·분류를 늘어놓는 기준(기본 total=금액, count=건수)"},
                    "month": {"type": "string", "description": "YYYY-MM 한 달"},
                    "from": {"type": "string", "description": "YYYY-MM-DD부터(그날 포함)"},
                    "to": {"type": "string", "description": "YYYY-MM-DD까지(그날 포함)"},
                    "category": {"type": "string", "description": "이 분류만"},
                    "merchant": {"type": "string", "description": "가맹점 이름 일부"},
                    "top": {"type": "integer", "description": "큰 것부터 보일 개수(기본 10, 최대 50). 나머지는 한 줄로 합친다"},
                    "compare": {"type": "boolean", "description": "바로 앞 같은 길이의 기간(month면 지난달)과 견준다. month나 from·to가 필요하다"}
                }
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<crate::query::QueryInput>(input) {
            Ok(input) => crate::query::query(&self.0, &input)
                .map_or_else(ToolOutput::error, ToolOutput::text),
            Err(output) => output,
        }
    }
}

struct WriteTool(Arc<Ledger>);

#[derive(Debug, Deserialize)]
struct WriteInput {
    changes: Vec<Change>,
}

/// 저장한 결과를 모델에 알리는 글.
fn saved(batch: &Batch) -> String {
    let mut out = format!(
        "저장함. batch {} · 내역 {}건 바뀜 · 지출 합계 변화 {}\n",
        batch.id,
        batch.edits.len(),
        won(batch.delta)
    );
    for Edit { before, after, .. } in batch.edits.iter().take(ECHO_ROWS) {
        let _ = match (before, after) {
            (_, Some(after)) => writeln!(out, "{}", line(after)),
            (Some(before), None) => writeln!(out, "지움: {}", line(before)),
            (None, None) => Ok(()),
        };
    }
    for item in &batch.reports {
        let _ = writeln!(out, "{} 하루 정산을 고쳤다", item.date);
    }
    if batch.edits.is_empty() && batch.reports.is_empty() {
        let _ = writeln!(out, "내역은 그대로고 기억할 것만 적었다. 카드는 넣지 않는다. 되돌리려면 ledger_undo batch {}.", batch.id);
        return out;
    }
    out.push_str(
        "답에 이 블록을 그대로 넣는다(바뀐 내역과 되돌리기 버튼이 보인다. 바뀐 값을 글로 다시 늘어놓지 않는다):\n",
    );
    out.push_str(&block(
        &format!("chg-{}", batch.id),
        &json!({"id": "root", "component": "LedgerChanges", "batch": batch.id}),
    ));
    out
}

#[async_trait]
impl Tool for WriteTool {
    fn spec(&self) -> ToolSpec {
        let ids = json!({"type": "array", "items": {"type": "string"}, "description": "내역 id(# 뒤 여덟 글자)"});
        let charts = json!({
            "type": "array",
            "description": "report: 정산에 남을 차트 전부(최대 4개, []이면 모두 뺌). 차트를 안 바꾸면 뺀다. 값은 도구가 준 숫자만",
            "items": {
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "type": {"type": "string", "enum": ["bar", "stacked", "line", "area", "pie", "donut"]},
                    "labels": {"type": "array", "items": {"type": "string"}},
                    "series": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "values": {"type": "array", "items": {"type": "number"}}}, "required": ["values"]}},
                    "unit": {"type": "string", "description": "예: 원"}
                },
                "required": ["type", "labels", "series"]
            }
        });
        ToolSpec {
            name: "ledger_write".into(),
            description: "가계부를 고치고 바로 저장한다. 묶음 하나로 저장되어 ledger_undo로 되돌릴 수 있다. 하나라도 틀리면 전부 저장되지 않는다. op: update(적은 값만 고침), label(가맹점 전체를 분류하고 앞으로도 적용), rename(같은 이름의 가맹점을 모두 바꿈), confirm(금액이 맞다고 보고 확인 표시를 풂), accept(suspects가 셈한 금액으로 고침), add, delete, profile(수입·다른 카드·목표 같은 사용자 정보를 통째로 바꿔 적음), add_category(새 분류), rename_category(분류 이름 바꿈, 내역도 따라감), remove_category(분류 삭제, 내역은 \"기타\"로 옮김, 기타는 못 지움), report(하루 정산의 글 analysis나 차트 목록 charts를 바꿈. 숫자는 지금 내역으로 다시 셈함). 여러 건은 한 번에 보낸다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "changes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": {"type": "string", "enum": ["update", "label", "rename", "confirm", "accept", "add", "delete", "profile", "add_category", "rename_category", "remove_category", "report"]},
                                "ids": ids,
                                "merchant": {"type": "string", "description": "label·rename: 지금 이름. update·add: 저장할 이름"},
                                "to": {"type": "string", "description": "rename·rename_category: 새 이름"},
                                "amount": {"type": "integer", "description": "원. 늘 양수"},
                                "category": {"type": "string", "description": format!("지금 있는 분류 중 하나({}). 빈 글자면 지움. 없는 분류는 add_category로 먼저 만든다", self.0.categories().map_or_else(|_| String::new(), |list| list.into_iter().map(|(name, _)| name).collect::<Vec<_>>().join(", ")))},
                                "name": {"type": "string", "description": "add_category·rename_category·remove_category: 대상 분류 이름"},
                                "memo": {"type": "string"},
                                "occurred_at": {"type": "string", "description": "YYYY-MM-DD HH:MM"},
                                "kind": {"type": "string", "enum": ["approval", "cancel"]},
                                "text": {"type": "string", "description": "profile: 저장할 글 전체"},
                                "date": {"type": "string", "description": "report: 고칠 정산의 날짜 YYYY-MM-DD"},
                                "analysis": {"type": "string", "description": "report: 정산 글 전체. 글을 안 바꾸면 뺀다"},
                                "charts": charts,
                                "reason": {"type": "string", "description": "카드에 보일 짧은 이유(예: 같은 이름 8건 있음)"}
                            },
                            "required": ["op"]
                        }
                    }
                },
                "required": ["changes"]
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        let input = match parse_input::<WriteInput>(input) {
            Ok(input) => input,
            Err(output) => return output,
        };
        match self.0.apply("agent", &input.changes) {
            Ok(Some(batch)) => ToolOutput::text(saved(&batch)),
            Ok(None) => ToolOutput::text("이미 그 값이라 바뀐 것이 없다."),
            Err(error) => ToolOutput::error(format!("저장하지 않았다. {error}")),
        }
    }
}

struct UndoTool(Arc<Ledger>);

#[derive(Debug, Deserialize)]
struct UndoInput {
    batch: String,
}

#[async_trait]
impl Tool for UndoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "ledger_undo".into(),
            description: "변경 묶음 하나를 되돌린다. batch id를 모르면 ledger_read history로 찾는다. 그 뒤에 또 바뀐 값은 그대로 둔다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {"batch": {"type": "string"}},
                "required": ["batch"]
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<UndoInput>(input) {
            Ok(input) => match self.0.undo(input.batch.trim()) {
                Ok(undone) => ToolOutput::text(format!(
                    "되돌림 {}건, 뒤에 또 바뀌어 그대로 둔 것 {}건",
                    undone.restored, undone.kept
                )),
                Err(error) => ToolOutput::error(error),
            },
            Err(output) => output,
        }
    }
}
