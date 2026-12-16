//! 토큰 상담 대화 전용 도구. 토큰 상담에만 주고, 다른 대화와 바깥 MCP에는 보이지 않는다.
//! 읽기만 한다. 숫자는 모두 이 도구가 주는 값을 쓴다.

use std::{fmt::Write as _, sync::Arc};

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset, parse_input},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    service::{Range, TokenStats},
    stats::{Filter, Summary, Totals, role_label, summarize},
};

pub fn toolset(stats: &Arc<TokenStats>) -> Toolset {
    Toolset::new(
        "tokens",
        "토큰",
        "Peter의 모델 호출이 Langfuse에 남긴 토큰·응답 시간·오류 집계를 읽는 도구.",
    )
    .with(ReadTool(Arc::clone(stats)))
}

struct ReadTool(Arc<TokenStats>);

#[derive(Debug, Deserialize)]
struct Input {
    range: Option<String>,
    role: Option<String>,
    model: Option<String>,
    group_by: Option<String>,
}

pub fn commas(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn secs(value: Option<f64>) -> String {
    value.map_or("-".into(), |value| format!("{value:.1}s"))
}

fn pct(part: u64, whole: u64) -> String {
    if whole == 0 { "-".into() } else { format!("{:.0}%", part as f64 * 100.0 / whole as f64) }
}

fn totals_line(totals: &Totals) -> String {
    let mut out = format!(
        "턴 {} · 호출 {} · 입력 {}(새 입력 {}, 캐시 읽기 {} = {}, 캐시 쓰기 {}) · 출력 {} · 응답시간 p50 {} / p95 {} · 재시도 {}회 · 페일오버 {}회 · 오류 {}회",
        commas(totals.turns),
        commas(totals.calls),
        commas(totals.prompt),
        commas(totals.fresh),
        commas(totals.cache_read),
        pct(totals.cache_read, totals.prompt),
        commas(totals.cache_write),
        commas(totals.output),
        secs(totals.latency_p50),
        secs(totals.latency_p95),
        totals.retry_calls,
        totals.failover_calls,
        totals.error_calls,
    );
    if let Some(cost) = totals.cost {
        let _ = write!(out, " · 비용 ${cost:.2}");
    }
    out
}

/// 도구가 돌려줄 글. 모델이 그대로 인용하므로 숫자는 쉼표 있는 정수로 준다.
pub fn render(summary: &Summary, label: &str, filter: &Filter, group_by: &str) -> Result<String, String> {
    let mut out = format!("기간: {label}(서울 시각)");
    if let Some(role) = &filter.role {
        let _ = write!(out, " · 역할 {role}");
    }
    if let Some(model) = &filter.model {
        let _ = write!(out, " · 모델 {model}");
    }
    let _ = writeln!(out, "\n합계: {}", totals_line(&summary.totals));
    if summary.totals.calls == 0 {
        out.push_str("이 조건의 호출이 없습니다.\n");
        return Ok(out);
    }
    if summary.corrected > 0 {
        let _ = writeln!(out, "(Gemini 누적 사용량을 턴 몫으로 고친 기록 {}건 포함)", summary.corrected);
    }
    match group_by {
        "role" => {
            for row in &summary.roles {
                let _ = writeln!(
                    out,
                    "- {}({}): 비중 {:.0}% · {} · 턴당 입력 새로 시작 {}턴 평균 {} / 이어 하는 {}턴 평균 {}",
                    role_label(&row.role),
                    row.role,
                    row.share * 100.0,
                    totals_line(&row.totals),
                    row.fresh_turns.turns,
                    commas(row.fresh_turns.avg_prompt),
                    row.resumed_turns.turns,
                    commas(row.resumed_turns.avg_prompt),
                );
            }
        }
        "model" => {
            for row in &summary.models {
                let _ = writeln!(out, "- {}: {}", row.model, totals_line(&row.totals));
            }
        }
        "day" => {
            for row in &summary.daily {
                let total: u64 = row.by_role.values().sum();
                let parts: Vec<String> = row.by_role.iter().map(|(role, value)| format!("{role} {}", commas(*value))).collect();
                let _ = writeln!(out, "- {}: 입력 {}{}", row.label, commas(total), if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) });
            }
        }
        "section" => {
            out.push_str("프롬프트 덩어리별 추정 토큰(글자 수로 센 추정. history·session_base는 이어 하는 세션이 다시 읽는 맥락 크기):\n");
            for row in &summary.roles {
                let total: u64 = row.sections.values().sum();
                if total == 0 {
                    continue;
                }
                let parts: Vec<String> = row.sections.iter().map(|(name, value)| format!("{name} {} ({})", commas(*value), pct(*value, total))).collect();
                let _ = writeln!(out, "- {}({}): {}", role_label(&row.role), row.role, parts.join(", "));
            }
        }
        "turn_kind" => {
            for row in &summary.roles {
                let _ = writeln!(
                    out,
                    "- {}({}): 새로 시작한 턴 {}개 평균 입력 {} 출력 {} / 이어 하는 턴 {}개 평균 입력 {} 출력 {}",
                    role_label(&row.role),
                    row.role,
                    row.fresh_turns.turns,
                    commas(row.fresh_turns.avg_prompt),
                    commas(row.fresh_turns.avg_output),
                    row.resumed_turns.turns,
                    commas(row.resumed_turns.avg_prompt),
                    commas(row.resumed_turns.avg_output),
                );
            }
        }
        other => return Err(format!("없는 group_by입니다: {other}")),
    }
    if filter.role.is_none() && filter.model.is_none() {
        for insight in &summary.insights {
            let _ = writeln!(out, "눈에 띄는 것: {}{}", insight.text, insight.detail.as_deref().map(|text| format!(" — {text}")).unwrap_or_default());
        }
    }
    Ok(out)
}

impl ReadTool {
    async fn read(&self, input: Input) -> Result<String, String> {
        let range = match input.range.as_deref() {
            None => Range::Week,
            Some(text) => Range::parse(text).ok_or_else(|| format!("없는 range입니다: {text}(today, 7d, 30d)"))?,
        };
        let filter = Filter {
            role: input.role.filter(|role| !role.is_empty()),
            model: input.model.filter(|model| !model.is_empty()),
        };
        let group_by = input.group_by.as_deref().unwrap_or("role");
        let (data, _) = self.0.dataset(range, false).await?;
        let summary = summarize(&data, &filter);
        render(&summary, range.label(), &filter, group_by)
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "tokens_read".into(),
            description: "Peter의 토큰 사용량을 읽는다(Langfuse). 기간·역할·모델로 거르고 group_by로 묶은 합계를 돌려준다. 입력=새 입력+캐시 읽기+캐시 쓰기. 합계는 직접 더하지 말고 이 도구의 값을 쓴다. 모두 구독 CLI라 비용은 없고, 비용이 잡힌 호출이 있으면 따로 나온다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "range": {"type": "string", "enum": ["today", "7d", "30d"], "description": "기본 7d"},
                    "role": {"type": "string", "description": "이 역할만: coordinator, thread, game_zone, ledger, scheduled, chat, self_heal, tokens, jobs"},
                    "model": {"type": "string", "description": "이 모델 id만(예: gemini-4-neon-medium)"},
                    "group_by": {"type": "string", "enum": ["role", "model", "day", "section", "turn_kind"], "description": "기본 role. day=하루(오늘은 시간)별 입력, section=프롬프트 덩어리 비중, turn_kind=새로 시작한 턴과 이어 하는 턴의 평균"}
                }
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _: &ToolContext<'_>) -> ToolOutput {
        match parse_input::<Input>(input) {
            Ok(input) => self.read(input).await.map_or_else(ToolOutput::error, ToolOutput::text),
            Err(output) => output,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        service::Source,
        stats::{Bucket, Dataset},
    };

    fn data() -> Dataset {
        let generation = |trace: &str, kind: &str, at: &str, input: u64, read: u64| {
            json!({"traceId": trace, "sessionId": trace, "startTime": at, "model": "gemini-x", "latency": 12.0,
                "usageDetails": {"input": input, "cache_read_input_tokens": read, "output": 10},
                "metadata": {"role": "ledger", "provider": "claude", "turn_kind": kind, "est_tokens_history": 80, "est_tokens_message": 20}})
        };
        Dataset::build(
            &[generation("a", "fresh", "2026-12-14T01:00:00Z", 1_000, 0), generation("b", "resumed", "2026-12-14T02:00:00Z", 2_000, 118_000)],
            &[],
            1_700_000_000_000,
            1_800_000_000_000,
            0,
            Bucket::Day,
        )
    }

    #[test]
    fn renders_exact_numbers_for_each_grouping() {
        let filter = Filter::default();
        let summary = summarize(&data(), &filter);
        let role = render(&summary, "최근 7일", &filter, "role").unwrap();
        assert!(role.contains("입력 121,000(새 입력 3,000, 캐시 읽기 118,000 = 98%"), "{role}");
        assert!(role.contains("가계부 대화(ledger)") && role.contains("이어 하는 1턴 평균 120,000"), "{role}");
        let section = render(&summary, "최근 7일", &filter, "section").unwrap();
        assert!(section.contains("history 160 (80%)"), "{section}");
        let day = render(&summary, "최근 7일", &filter, "day").unwrap();
        assert!(day.contains("입력 121,000 (ledger 121,000)"), "{day}");
        assert!(render(&summary, "x", &filter, "nope").is_err());
    }

    struct Fake;

    #[async_trait]
    impl Source for Fake {
        async fn observations(&self, _: &str, _: chrono::DateTime<chrono::Utc>, _: chrono::DateTime<chrono::Utc>) -> Result<Vec<Value>, String> {
            Err("Langfuse API 오류 401".into())
        }
    }

    #[tokio::test]
    async fn reports_a_fetch_failure_as_a_tool_error_and_rejects_bad_ranges() {
        let tool = ReadTool(Arc::new(TokenStats::with_source(Arc::new(Fake))));
        let error = tool.read(Input { range: Some("1y".into()), role: None, model: None, group_by: None }).await;
        assert!(error.is_err_and(|text| text.contains("없는 range")));
        let error = tool.read(Input { range: None, role: None, model: None, group_by: None }).await;
        assert_eq!(error, Err("Langfuse API 오류 401".to_owned()));
        assert_eq!(tool.kind(), ToolKind::Observe);
        assert_eq!(tool.spec().name, "tokens_read");
    }
}
