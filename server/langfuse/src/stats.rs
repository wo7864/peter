//! Langfuse가 돌려준 관찰(GENERATION·AGENT)을 토큰 대시보드용으로 모은다.
//! `eval/langfuse_cost/report.py`의 집계를 옮겨 오고, 하루별 합계와 눈에 띄는 것(규칙)을 더했다.
//! 본문은 읽지 않는다. 속성·토큰·비용·시각만 쓴다.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, FixedOffset, Offset, Utc};
use serde::Serialize;
use serde_json::{Map, Value};

/// 서울은 일광절약시간이 없어 고정 +9시간이다.
const SEOUL: i32 = 9 * 3600;
/// 하루·시간별 칸의 최대 수.
const MAX_BUCKETS: usize = 400;

pub fn seoul() -> FixedOffset {
    FixedOffset::east_opt(SEOUL).unwrap_or_else(|| Utc.fix())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// 캐시를 거치지 않은 입력.
    pub fresh: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

impl Usage {
    /// 모델이 읽은 입력 전체.
    pub fn prompt(&self) -> u64 {
        self.fresh + self.cache_read + self.cache_write
    }
}

/// 호출과 턴이 함께 가진 값.
#[derive(Debug, Clone)]
pub struct Base {
    pub trace: String,
    /// Langfuse 세션 id. 같은 대화의 턴이 같은 값을 가진다.
    pub session: Option<String>,
    pub start_ms: i64,
    pub role: String,
    pub provider: String,
    pub turn_kind: String,
    /// 이미 턴 몫으로 기록된 사용량(`usage_mode: delta`).
    pub delta: bool,
    pub retry: bool,
    pub failover: bool,
    pub latency: Option<f64>,
    pub usage: Usage,
}

/// 모델 호출 하나(GENERATION).
#[derive(Debug, Clone)]
pub struct Call {
    pub base: Base,
    pub model: String,
    pub error: bool,
    pub cost: Option<f64>,
    /// `est_tokens_*` 메타데이터: 프롬프트 덩어리별 추정 토큰.
    pub sections: BTreeMap<String, u64>,
}

/// 턴 하나(AGENT). 호출이 몇 번이든 한 줄이다.
#[derive(Debug, Clone)]
pub struct Turn {
    pub base: Base,
    pub calls: u64,
}

// ---------------------------------------------------------------- 정규화

fn meta_of(observation: &Value) -> Map<String, Value> {
    match observation.get("metadata") {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::String(text)) => match serde_json::from_str(text) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn tokens(value: Option<&Value>) -> u64 {
    // 값은 정수로 오지만 문자열이거나 소수일 수 있다. 음수는 0으로 본다.
    number(value).map_or(0, |value| value.max(0.0).round() as u64)
}

fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        _ => None,
    }
}

fn is_true(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => text.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// `false`·빈 값·`none`이 아니면 켜진 것으로 본다(report.py의 `flag`).
fn is_set(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => !matches!(text.to_lowercase().as_str(), "false" | "" | "none"),
        Some(Value::Number(number)) => number.as_f64().is_some_and(|value| value != 0.0),
        Some(_) => true,
    }
}

fn parse_time(value: Option<&Value>) -> Option<DateTime<Utc>> {
    let at = value?.as_str()?;
    DateTime::parse_from_rfc3339(at).ok().map(|at| at.with_timezone(&Utc))
}

fn latency_s(observation: &Value) -> Option<f64> {
    if let Some(seconds) = number(observation.get("latency")) {
        return Some(seconds);
    }
    let start = parse_time(observation.get("startTime"))?;
    let end = parse_time(observation.get("endTime"))?;
    Some((end - start).num_milliseconds() as f64 / 1000.0)
}

fn usage_of(observation: &Value) -> Usage {
    let details = observation
        .get("usageDetails")
        .or_else(|| observation.get("usage_details"))
        .filter(|details| details.is_object())
        .or_else(|| observation.get("usage").filter(|usage| usage.is_object()));
    let get = |key: &str| tokens(details.and_then(|details| details.get(key)));
    Usage {
        fresh: get("input"),
        cache_read: get("cache_read_input_tokens"),
        cache_write: get("cache_creation_input_tokens"),
        output: get("output"),
    }
}

fn cost_of(observation: &Value) -> Option<f64> {
    let details = observation.get("costDetails").or_else(|| observation.get("cost_details"));
    if let Some(total) = number(details.and_then(|details| details.get("total"))) {
        return Some(total);
    }
    number(observation.get("calculatedTotalCost")).or_else(|| number(observation.get("totalCost")))
}

fn base_of(observation: &Value, meta: &Map<String, Value>, usage: Usage) -> Base {
    let session = text(observation.get("sessionId"))
        .or_else(|| text(meta.get("attributes.langfuse.session.id")));
    Base {
        trace: text(observation.get("traceId")).unwrap_or_default(),
        session,
        start_ms: parse_time(observation.get("startTime")).map_or(0, |at| at.timestamp_millis()),
        role: text(meta.get("role")).unwrap_or_else(|| "unknown".into()),
        provider: text(meta.get("provider")).unwrap_or_else(|| "unknown".into()),
        turn_kind: text(meta.get("turn_kind")).unwrap_or_else(|| "unknown".into()),
        delta: meta.get("usage_mode").and_then(Value::as_str) == Some("delta"),
        retry: is_true(meta.get("retry")),
        failover: is_set(meta.get("failover")),
        latency: latency_s(observation),
        usage,
    }
}

pub fn normalize_call(observation: &Value) -> Call {
    let meta = meta_of(observation);
    let sections = meta
        .iter()
        .filter_map(|(key, value)| {
            let name = key.strip_prefix("est_tokens_")?;
            Some((name.to_owned(), tokens(Some(value))))
        })
        .collect();
    Call {
        base: base_of(observation, &meta, usage_of(observation)),
        model: text(observation.get("model"))
            .or_else(|| text(meta.get("model")))
            .unwrap_or_else(|| "unknown".into()),
        error: observation.get("level").and_then(Value::as_str) == Some("ERROR"),
        cost: cost_of(observation),
        sections,
    }
}

pub fn normalize_turn(observation: &Value) -> Turn {
    let meta = meta_of(observation);
    let usage = if meta.contains_key("input_tokens") || meta.contains_key("cache_read_tokens") {
        Usage {
            fresh: tokens(meta.get("input_tokens")),
            cache_read: tokens(meta.get("cache_read_tokens")),
            cache_write: tokens(meta.get("cache_write_tokens")),
            output: tokens(meta.get("output_tokens")),
        }
    } else {
        // 옛 기록: 입력 합계만 있다.
        Usage {
            fresh: tokens(meta.get("prompt_tokens")),
            output: tokens(meta.get("output_tokens")),
            ..Usage::default()
        }
    };
    Turn {
        base: base_of(observation, &meta, usage),
        calls: number(meta.get("model_calls")).map_or(1, |calls| calls.max(1.0) as u64),
    }
}

// ---------------------------------------------------------------- 누적값 보정

/// agy(Gemini)가 대화 누적으로 기록한 옛 사용량을 턴 몫으로 바꾼다. 바꾼 개수를 돌려준다.
///
/// `usage_mode: delta`가 달린 기록(고친 뒤)과 다른 제공자는 그대로 둔다. 나머지 Gemini 기록은 Langfuse 세션별로
/// 시작 시각 순으로 늘어놓고 직전 누적을 뺀다. 새 대화로 시작한 턴(`fresh`)이나 값이 줄어든 턴은 누적이
/// 초기화된 것이라 그대로 쓴다.
pub fn decumulate(items: &mut [&mut Base]) -> usize {
    let mut sessions: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        if item.provider == "gemini"
            && !item.delta
            && let Some(session) = &item.session
        {
            sessions.entry(session.clone()).or_default().push(index);
        }
    }
    let mut changed = 0;
    for mut indices in sessions.into_values() {
        indices.sort_by_key(|&index| items[index].start_ms);
        let mut previous: Option<Usage> = None;
        for index in indices {
            let item = &mut *items[index];
            let now = item.usage;
            let fresh = item.turn_kind == "fresh";
            if let Some(before) = previous {
                let monotonic =
                    now.fresh >= before.fresh && now.cache_read >= before.cache_read && now.output >= before.output;
                if !fresh && monotonic {
                    item.usage = Usage {
                        fresh: now.fresh - before.fresh,
                        cache_read: now.cache_read - before.cache_read,
                        cache_write: now.cache_write,
                        output: now.output - before.output,
                    };
                    changed += 1;
                }
            }
            previous = Some(now);
        }
    }
    changed
}

// ---------------------------------------------------------------- 자료 묶음

/// 기간 하나의 정규화한 자료. 호출·턴 둘 다 시작 시각 순이다.
#[derive(Debug, Clone, Default)]
pub struct Dataset {
    pub from_ms: i64,
    pub to_ms: i64,
    /// `hour`(오늘) 또는 `day`.
    pub bucket: Bucket,
    pub calls: Vec<Call>,
    pub turns: Vec<Turn>,
    /// 같은 길이의 바로 앞 기간. 눈에 띄는 것을 가릴 때만 쓴다.
    pub previous_calls: Vec<Call>,
    /// 누적값을 턴 몫으로 고친 기록 수.
    pub corrected: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Bucket {
    Hour,
    #[default]
    Day,
}

impl Dataset {
    /// 받은 관찰 전체(앞 기간 포함)를 정규화하고 누적값을 고쳐 `[from, to)`와 앞 기간으로 가른다.
    pub fn build(generations: &[Value], turns: &[Value], from_ms: i64, to_ms: i64, previous_from_ms: i64, bucket: Bucket) -> Self {
        let mut calls: Vec<Call> = generations.iter().map(normalize_call).collect();
        let mut turns: Vec<Turn> = turns.iter().map(normalize_turn).collect();
        // 보정은 앞 기간까지 함께 놓고 해야 경계의 첫 턴이 바르게 계산된다.
        let corrected = {
            let mut refs: Vec<&mut Base> = calls.iter_mut().map(|call| &mut call.base).collect();
            decumulate(&mut refs)
        };
        {
            let mut refs: Vec<&mut Base> = turns.iter_mut().map(|turn| &mut turn.base).collect();
            decumulate(&mut refs);
        }
        let within = |start: i64, low: i64, high: i64| start >= low && start < high;
        let previous_calls = calls
            .iter()
            .filter(|call| within(call.base.start_ms, previous_from_ms, from_ms))
            .cloned()
            .collect();
        calls.retain(|call| within(call.base.start_ms, from_ms, to_ms));
        turns.retain(|turn| within(turn.base.start_ms, from_ms, to_ms));
        calls.sort_by_key(|call| call.base.start_ms);
        turns.sort_by_key(|turn| turn.base.start_ms);
        Self {
            from_ms,
            to_ms,
            bucket,
            calls,
            turns,
            previous_calls,
            corrected,
        }
    }
}

/// 호출·턴을 거르는 조건.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub role: Option<String>,
    pub model: Option<String>,
}

// ---------------------------------------------------------------- 집계 결과

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Totals {
    pub turns: u64,
    pub calls: u64,
    pub prompt: u64,
    pub fresh: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    /// 비용이 잡힌 호출이 하나라도 있을 때만.
    pub cost: Option<f64>,
    pub retry_calls: u64,
    pub failover_calls: u64,
    pub error_calls: u64,
    pub latency_p50: Option<f64>,
    pub latency_p95: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct PerTurn {
    pub turns: u64,
    pub avg_prompt: u64,
    pub avg_output: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoleRow {
    pub role: String,
    #[serde(flatten)]
    pub totals: Totals,
    /// 이 역할이 전체 입력에서 차지하는 비중(0~1).
    pub share: f64,
    /// 새로 시작한 턴과 이어 하는 턴의 턴당 평균.
    pub fresh_turns: PerTurn,
    pub resumed_turns: PerTurn,
    /// 프롬프트 덩어리별 추정 토큰.
    pub sections: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelRow {
    pub model: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Clone, Serialize)]
pub struct DailyRow {
    /// `2026-12-14` 또는 `2026-12-14T09`(서울 시각).
    pub key: String,
    pub label: String,
    /// 역할별 입력 토큰.
    pub by_role: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Insight {
    /// `wait`(눈여겨볼 것) · `ok` · `err`.
    pub tone: &'static str,
    pub text: String,
    pub detail: Option<String>,
    /// "물어보기"가 상담에 붙일 말. 없으면 단추를 보이지 않는다.
    pub ask: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub from_ms: i64,
    pub to_ms: i64,
    pub bucket: Bucket,
    pub totals: Totals,
    pub roles: Vec<RoleRow>,
    pub models: Vec<ModelRow>,
    pub daily: Vec<DailyRow>,
    pub insights: Vec<Insight>,
    pub corrected: usize,
}

// ---------------------------------------------------------------- 계산

pub fn percentile(values: &[f64], fraction: f64) -> Option<f64> {
    let mut ordered: Vec<f64> = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    match ordered.len() {
        0 => None,
        1 => Some(ordered[0]),
        len => {
            let rank = (len - 1) as f64 * fraction;
            let (low, high) = (rank.floor() as usize, rank.ceil() as usize);
            Some(ordered[low] + (ordered[high] - ordered[low]) * (rank - low as f64))
        }
    }
}

fn totals_of<'a>(calls: impl IntoIterator<Item = &'a Call>, turns: u64) -> Totals {
    let mut out = Totals { turns, ..Totals::default() };
    let mut latencies = Vec::new();
    let mut cost = 0.0;
    let mut has_cost = false;
    for call in calls {
        out.calls += 1;
        out.fresh += call.base.usage.fresh;
        out.cache_read += call.base.usage.cache_read;
        out.cache_write += call.base.usage.cache_write;
        out.output += call.base.usage.output;
        out.retry_calls += u64::from(call.base.retry);
        out.failover_calls += u64::from(call.base.failover);
        out.error_calls += u64::from(call.error);
        if let Some(seconds) = call.base.latency {
            latencies.push(seconds);
        }
        if let Some(value) = call.cost.filter(|value| *value > 0.0) {
            cost += value;
            has_cost = true;
        }
    }
    out.prompt = out.fresh + out.cache_read + out.cache_write;
    out.cost = has_cost.then_some(cost);
    out.latency_p50 = percentile(&latencies, 0.5);
    out.latency_p95 = percentile(&latencies, 0.95);
    out
}

fn distinct_traces<'a>(calls: impl IntoIterator<Item = &'a Call>) -> u64 {
    calls.into_iter().map(|call| call.base.trace.as_str()).collect::<HashSet<_>>().len() as u64
}

/// 턴 단위 자료. AGENT 관찰이 있으면 그것을, 없으면 호출을 추적 id로 묶어 만든다.
fn turn_units(ds: &Dataset, filter: &Filter) -> Vec<(String, String, u64, u64)> {
    let by_model = filter.model.is_some();
    if !ds.turns.is_empty() && !by_model {
        return ds
            .turns
            .iter()
            .filter(|turn| filter.role.as_deref().is_none_or(|role| turn.base.role == role))
            .map(|turn| (turn.base.role.clone(), turn.base.turn_kind.clone(), turn.base.usage.prompt(), turn.base.usage.output))
            .collect();
    }
    let mut groups: BTreeMap<&str, Vec<&Call>> = BTreeMap::new();
    for call in filtered_calls(&ds.calls, filter) {
        groups.entry(call.base.trace.as_str()).or_default().push(call);
    }
    groups
        .into_values()
        .map(|calls| {
            let first = &calls[0].base;
            (
                first.role.clone(),
                first.turn_kind.clone(),
                calls.iter().map(|call| call.base.usage.prompt()).sum(),
                calls.iter().map(|call| call.base.usage.output).sum(),
            )
        })
        .collect()
}

fn filtered_calls<'a>(calls: &'a [Call], filter: &'a Filter) -> impl Iterator<Item = &'a Call> {
    calls.iter().filter(move |call| {
        filter.role.as_deref().is_none_or(|role| call.base.role == role)
            && filter.model.as_deref().is_none_or(|model| call.model == model)
    })
}

fn per_turn(units: &[(String, String, u64, u64)], role: Option<&str>, resumed: bool) -> PerTurn {
    let picked: Vec<_> = units
        .iter()
        .filter(|(unit_role, kind, _, _)| role.is_none_or(|role| unit_role == role) && (kind == "resumed") == resumed)
        .collect();
    if picked.is_empty() {
        return PerTurn::default();
    }
    let count = picked.len() as u64;
    PerTurn {
        turns: count,
        avg_prompt: picked.iter().map(|unit| unit.2).sum::<u64>() / count,
        avg_output: picked.iter().map(|unit| unit.3).sum::<u64>() / count,
    }
}

fn sections_of<'a>(calls: impl IntoIterator<Item = &'a Call>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for call in calls {
        for (key, value) in &call.sections {
            *out.entry(key.clone()).or_insert(0) += value;
        }
    }
    out
}

pub fn summarize(ds: &Dataset, filter: &Filter) -> Summary {
    let calls: Vec<&Call> = filtered_calls(&ds.calls, filter).collect();
    let units = turn_units(ds, filter);
    let mut totals = totals_of(calls.iter().copied(), units.len() as u64);
    // 오류·재시도 비율은 호출 기준이라 호출 수가 0이면 의미가 없다.
    if calls.is_empty() {
        totals.turns = 0;
    }

    let mut by_role: BTreeMap<&str, Vec<&Call>> = BTreeMap::new();
    let mut by_model: BTreeMap<&str, Vec<&Call>> = BTreeMap::new();
    for call in &calls {
        by_role.entry(call.base.role.as_str()).or_default().push(call);
        by_model.entry(call.model.as_str()).or_default().push(call);
    }
    let mut roles: Vec<RoleRow> = by_role
        .into_iter()
        .map(|(role, items)| {
            let turns = units.iter().filter(|unit| unit.0 == role).count() as u64;
            let row = totals_of(items.iter().copied(), turns);
            RoleRow {
                role: role.to_owned(),
                share: if totals.prompt > 0 { row.prompt as f64 / totals.prompt as f64 } else { 0.0 },
                fresh_turns: per_turn(&units, Some(role), false),
                resumed_turns: per_turn(&units, Some(role), true),
                sections: sections_of(items.iter().copied()),
                totals: row,
            }
        })
        .collect();
    roles.sort_by_key(|row| std::cmp::Reverse(row.totals.prompt + row.totals.output));
    let mut models: Vec<ModelRow> = by_model
        .into_iter()
        .map(|(model, items)| ModelRow {
            model: model.to_owned(),
            totals: totals_of(items.iter().copied(), distinct_traces(items.iter().copied())),
        })
        .collect();
    models.sort_by_key(|row| std::cmp::Reverse(row.totals.prompt));

    let insights = if filter.role.is_none() && filter.model.is_none() { insights(ds, &roles, &totals) } else { Vec::new() };
    Summary {
        from_ms: ds.from_ms,
        to_ms: ds.to_ms,
        bucket: ds.bucket,
        totals,
        daily: daily(ds, filter),
        roles,
        models,
        insights,
        corrected: ds.corrected,
    }
}

/// 서울 시각 기준 하루(또는 한 시간)별 입력 토큰. 비어 있는 칸도 채운다.
pub fn daily(ds: &Dataset, filter: &Filter) -> Vec<DailyRow> {
    let tz = seoul();
    let (format_key, format_label, step_ms) = match ds.bucket {
        Bucket::Hour => ("%Y-%m-%dT%H", "%H시", 3_600_000),
        Bucket::Day => ("%Y-%m-%d", "%m/%d", 86_400_000),
    };
    let key_of = |ms: i64| DateTime::from_timestamp_millis(ms).map(|at| (at.with_timezone(&tz).format(format_key).to_string(), at.with_timezone(&tz).format(format_label).to_string()));
    let mut rows: BTreeMap<String, DailyRow> = BTreeMap::new();
    // 기간 시작이 칸 경계에 있으므로 시작에서 한 칸씩 건너며 칸을 만든다.
    // 칸 수에 상한을 둔다(기간이 비정상이어도 끝나게).
    let mut at = ds.from_ms;
    for _ in 0..MAX_BUCKETS {
        if at >= ds.to_ms {
            break;
        }
        if let Some((key, label)) = key_of(at) {
            rows.entry(key.clone()).or_insert(DailyRow { key, label, by_role: BTreeMap::new() });
        }
        at += step_ms;
    }
    for call in filtered_calls(&ds.calls, filter) {
        if let Some((key, label)) = key_of(call.base.start_ms) {
            let row = rows.entry(key.clone()).or_insert(DailyRow { key, label, by_role: BTreeMap::new() });
            *row.by_role.entry(call.base.role.clone()).or_insert(0) += call.base.usage.prompt();
        }
    }
    rows.into_values().collect()
}

// ---------------------------------------------------------------- 눈에 띄는 것

pub fn role_label(role: &str) -> &str {
    match role {
        "coordinator" => "코디네이터",
        "thread" => "스레드",
        "game_zone" => "게임존",
        "ledger" => "가계부 대화",
        "scheduled" => "예약 실행",
        "chat" => "대화",
        "self_heal" => "자가 수정",
        "tokens" => "토큰 상담",
        "jobs" => "구직 대화",
        "mail" => "메일 분류",
        other => other,
    }
}

/// 토큰 수를 짧은 한국어 단위로.
pub fn short(value: u64) -> String {
    let trim = |text: String| text.strip_suffix(".0").map_or(text.clone(), str::to_owned);
    if value >= 100_000_000 {
        format!("{}억", trim(format!("{:.1}", value as f64 / 1e8)))
    } else if value >= 10_000 {
        format!("{}만", trim(format!("{:.1}", value as f64 / 1e4)))
    } else {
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
}

fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 { 0 } else { (part as f64 * 100.0 / whole as f64).round() as u64 }
}

/// 도구 결과가 프롬프트(추정)에서 차지하는 비중.
fn tool_share(sections: &BTreeMap<String, u64>) -> Option<f64> {
    let total: u64 = sections.values().sum();
    (total > 0).then(|| sections.get("tool_results").copied().unwrap_or(0) as f64 / total as f64)
}

fn insights(ds: &Dataset, roles: &[RoleRow], totals: &Totals) -> Vec<Insight> {
    let mut out = Vec::new();

    // 1. 이어 하는 턴이 새로 시작한 턴의 3배 이상으로 늘어난 역할(입력이 가장 큰 것 하나).
    let blowup = roles
        .iter()
        .filter(|row| row.resumed_turns.turns >= 3 && row.resumed_turns.avg_prompt >= 20_000)
        .filter(|row| row.fresh_turns.turns == 0 || row.resumed_turns.avg_prompt >= row.fresh_turns.avg_prompt * 3)
        .max_by_key(|row| row.totals.prompt);
    if let Some(row) = blowup {
        let label = role_label(&row.role);
        let cached = percent(row.totals.cache_read, row.totals.prompt);
        let versus = if row.fresh_turns.turns > 0 && row.fresh_turns.avg_prompt > 0 {
            format!(
                "새로 시작한 턴({})의 {:.1}배, ",
                short(row.fresh_turns.avg_prompt),
                row.resumed_turns.avg_prompt as f64 / row.fresh_turns.avg_prompt as f64
            )
        } else {
            String::new()
        };
        out.push(Insight {
            tone: "wait",
            text: format!("{label}의 이어 하는 턴이 평균 {} 토큰을 읽습니다", short(row.resumed_turns.avg_prompt)),
            detail: Some(format!("{versus}그중 {cached}%는 캐시. 전체 입력의 {}%가 {label}입니다", percent(row.totals.prompt, totals.prompt))),
            ask: Some(format!("{label}의 이어 하는 턴이 왜 이렇게 커졌는지, 어떻게 줄일지 알려줘")),
        });
    }

    // 2. 도구 결과 비중이 앞 기간보다 크게 오른 역할.
    let mut previous: BTreeMap<&str, BTreeMap<String, u64>> = BTreeMap::new();
    for call in &ds.previous_calls {
        for (key, value) in &call.sections {
            *previous.entry(call.base.role.as_str()).or_default().entry(key.clone()).or_insert(0) += value;
        }
    }
    let jump = roles
        .iter()
        .filter_map(|row| {
            let now = tool_share(&row.sections)?;
            let before = previous.get(row.role.as_str()).and_then(tool_share);
            let rises = match before {
                Some(before) => now >= 0.5 && now - before >= 0.2,
                None => now >= 0.8,
            };
            rises.then_some((row, now, before))
        })
        .max_by(|a, b| (a.1 - a.2.unwrap_or(0.0)).total_cmp(&(b.1 - b.2.unwrap_or(0.0))));
    if let Some((row, now, before)) = jump {
        let label = role_label(&row.role);
        out.push(Insight {
            tone: "wait",
            text: format!("{label} 프롬프트의 {}%가 도구 결과입니다", (now * 100.0).round()),
            detail: Some(match before {
                Some(before) => format!("이 기간 평균. 그 앞 기간은 {}%", (before * 100.0).round()),
                None => "이 기간 평균(앞 기간 기록 없음)".to_owned(),
            }),
            ask: Some(format!("{label} 프롬프트에서 도구 결과가 왜 이렇게 큰지, 줄일 방법을 알려줘")),
        });
    }

    // 3. 재시도·페일오버·오류.
    if totals.retry_calls + totals.failover_calls + totals.error_calls == 0 {
        if totals.calls > 0 {
            out.push(Insight { tone: "ok", text: "재시도·페일오버·오류 없음".into(), detail: None, ask: None });
        }
    } else {
        let mut parts = Vec::new();
        for (name, count) in [("재시도", totals.retry_calls), ("페일오버", totals.failover_calls), ("오류", totals.error_calls)] {
            if count > 0 {
                parts.push(format!("{name} {count}회"));
            }
        }
        out.push(Insight {
            tone: if totals.error_calls > 0 { "err" } else { "wait" },
            text: format!("{} (모델 호출 {}회 중)", parts.join(" · "), totals.calls),
            detail: None,
            ask: Some("재시도·페일오버·오류가 왜 났는지 역할과 모델별로 알려줘".into()),
        });
    }
    out
}

/// 역할 id 목록(정렬). 상담 도구가 어떤 값을 쓸 수 있는지 알릴 때 쓴다.
pub fn role_ids(ds: &Dataset) -> BTreeSet<String> {
    ds.calls.iter().map(|call| call.base.role.clone()).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn generation(trace: &str, session: &str, at: &str, role: &str, provider: &str, kind: &str, usage: (u64, u64, u64)) -> Value {
        json!({
            "id": format!("g-{trace}"), "traceId": trace, "sessionId": session, "startTime": at,
            "type": "GENERATION", "model": if provider == "gemini" { "gemini-x" } else { "claude-y" }, "level": "DEFAULT",
            "latency": 10.0,
            "usageDetails": {"input": usage.0, "cache_read_input_tokens": usage.1, "cache_creation_input_tokens": 0, "output": usage.2},
            "costDetails": {},
            "metadata": {"role": role, "provider": provider, "turn_kind": kind, "retry": false, "failover": false,
                "est_tokens_tool_results": 90, "est_tokens_message": 10},
        })
    }

    fn turn(trace: &str, session: &str, at: &str, role: &str, provider: &str, kind: &str, usage: (u64, u64, u64)) -> Value {
        json!({
            "traceId": trace, "sessionId": session, "startTime": at, "type": "AGENT",
            "metadata": {"role": role, "provider": provider, "turn_kind": kind, "model_calls": 1,
                "input_tokens": usage.0, "cache_read_tokens": usage.1, "cache_write_tokens": 0, "output_tokens": usage.2},
        })
    }

    fn at(day: &str) -> i64 {
        DateTime::parse_from_rfc3339(day).map_or(0, |at| at.timestamp_millis())
    }

    #[test]
    fn old_gemini_cumulative_usage_is_diffed_per_session() {
        // 누적: 100/200/10 → 280/700/30 → 580/1600/60. 섞어 넣어도 시각 순으로 뺀다.
        let generations = vec![
            generation("t3", "s1", "2026-12-14T03:00:00Z", "ledger", "gemini", "resumed", (580, 1600, 60)),
            generation("t1", "s1", "2026-12-14T01:00:00Z", "ledger", "gemini", "fresh", (100, 200, 10)),
            generation("t2", "s1", "2026-12-14T02:00:00Z", "ledger", "gemini", "resumed", (280, 700, 30)),
            generation("t4", "s2", "2026-12-14T04:00:00Z", "ledger", "gemini", "resumed", (50, 0, 5)),
            generation("t5", "s3", "2026-12-14T05:00:00Z", "thread", "claude", "resumed", (40, 60, 4)),
            generation("t6", "s3", "2026-12-14T06:00:00Z", "thread", "claude", "resumed", (45, 70, 5)),
        ];
        let ds = Dataset::build(&generations, &[], at("2026-12-14T00:00:00Z"), at("2026-12-15T00:00:00Z"), 0, Bucket::Day);
        let by = |trace: &str| ds.calls.iter().find(|call| call.base.trace == trace).map(|call| call.base.usage).unwrap_or_default();
        assert_eq!((by("t1").fresh, by("t1").cache_read, by("t1").output), (100, 200, 10));
        assert_eq!((by("t2").fresh, by("t2").cache_read, by("t2").output), (180, 500, 20));
        assert_eq!((by("t3").fresh, by("t3").cache_read, by("t3").output), (300, 900, 30));
        assert_eq!(by("t4").fresh, 50, "다른 세션의 첫 기록");
        assert_eq!(by("t6").fresh, 45, "Claude는 고치지 않는다");
        assert_eq!(ds.corrected, 2);
    }

    #[test]
    fn already_delta_records_and_dropped_values_are_kept() {
        let mut delta = generation("a", "s", "2026-12-14T01:00:00Z", "ledger", "gemini", "resumed", (40, 60, 4));
        delta["metadata"]["usage_mode"] = json!("delta");
        let mut next = generation("b", "s", "2026-12-14T02:00:00Z", "ledger", "gemini", "resumed", (30, 50, 9));
        next["metadata"]["usage_mode"] = json!("delta");
        let ds = Dataset::build(&[delta, next], &[], at("2026-12-14T00:00:00Z"), at("2026-12-15T00:00:00Z"), 0, Bucket::Day);
        assert_eq!(ds.corrected, 0);
        // 값이 줄면 누적이 초기화된 것이라 그대로 쓴다.
        let reset = vec![
            generation("c", "q", "2026-12-14T01:00:00Z", "ledger", "gemini", "resumed", (500, 500, 50)),
            generation("d", "q", "2026-12-14T02:00:00Z", "ledger", "gemini", "resumed", (80, 90, 5)),
        ];
        let ds = Dataset::build(&reset, &[], at("2026-12-14T00:00:00Z"), at("2026-12-15T00:00:00Z"), 0, Bucket::Day);
        assert_eq!(ds.calls[1].base.usage.fresh, 80);
        assert_eq!(ds.corrected, 0);
    }

    #[test]
    fn turns_are_diffed_too() {
        let turns = vec![
            turn("a", "s1", "2026-12-14T01:00:00Z", "ledger", "gemini", "fresh", (100, 200, 10)),
            turn("b", "s1", "2026-12-14T02:00:00Z", "ledger", "gemini", "resumed", (180 + 100, 500 + 200, 25)),
        ];
        let ds = Dataset::build(&[], &turns, at("2026-12-14T00:00:00Z"), at("2026-12-15T00:00:00Z"), 0, Bucket::Day);
        assert_eq!(ds.turns[0].base.usage.prompt(), 300);
        assert_eq!((ds.turns[1].base.usage.prompt(), ds.turns[1].base.usage.output), (680, 15));
    }

    #[test]
    fn summarizes_totals_roles_and_per_turn_averages() {
        let generations = vec![
            generation("t1", "s1", "2026-12-14T01:00:00Z", "ledger", "claude", "fresh", (1_000, 9_000, 100)),
            generation("t2", "s1", "2026-12-14T02:00:00Z", "ledger", "claude", "resumed", (2_000, 38_000, 200)),
            generation("t3", "s1", "2026-12-14T03:00:00Z", "ledger", "claude", "resumed", (2_000, 58_000, 200)),
            generation("t4", "s1", "2026-12-14T04:00:00Z", "ledger", "claude", "resumed", (2_000, 78_000, 200)),
            generation("t5", "s2", "2026-12-15T01:00:00Z", "thread", "claude", "fresh", (500, 0, 50)),
        ];
        let turns = vec![
            turn("t1", "s1", "2026-12-14T01:00:00Z", "ledger", "claude", "fresh", (1_000, 9_000, 100)),
            turn("t2", "s1", "2026-12-14T02:00:00Z", "ledger", "claude", "resumed", (2_000, 38_000, 200)),
            turn("t3", "s1", "2026-12-14T03:00:00Z", "ledger", "claude", "resumed", (2_000, 58_000, 200)),
            turn("t4", "s1", "2026-12-14T04:00:00Z", "ledger", "claude", "resumed", (2_000, 78_000, 200)),
            turn("t5", "s2", "2026-12-15T01:00:00Z", "thread", "claude", "fresh", (500, 0, 50)),
        ];
        let ds = Dataset::build(&generations, &turns, at("2026-12-14T00:00:00Z"), at("2026-12-16T00:00:00Z"), 0, Bucket::Day);
        let sum = summarize(&ds, &Filter::default());
        assert_eq!((sum.totals.turns, sum.totals.calls), (5, 5));
        assert_eq!(sum.totals.prompt, 10_000 + 40_000 + 60_000 + 80_000 + 500);
        assert_eq!(sum.totals.cost, None);
        assert_eq!(sum.roles[0].role, "ledger");
        assert_eq!(sum.roles[0].fresh_turns.avg_prompt, 10_000);
        assert_eq!(sum.roles[0].resumed_turns, PerTurn { turns: 3, avg_prompt: 60_000, avg_output: 200 });
        assert!((sum.roles[0].share - 190_000.0 / 190_500.0).abs() < 1e-9);
        assert_eq!(sum.models.len(), 1);
        // 서울 날짜 기준: 12-14T20:00Z는 이미 12-15다. 여기서는 01:00Z→10시라 같은 날.
        assert_eq!(sum.daily.len(), 2);
        assert_eq!(sum.daily[0].label, "12/14");
        assert_eq!(sum.daily[0].by_role["ledger"], 190_000 - 0);
        assert_eq!(sum.daily[1].by_role["thread"], 500);
        // 이어 하는 턴이 새 턴의 6배라 눈에 띈다.
        assert_eq!(sum.insights[0].tone, "wait");
        assert!(sum.insights[0].text.contains("가계부 대화") && sum.insights[0].text.contains("6만"));
        assert_eq!(sum.insights.last().map(|item| item.text.as_str()), Some("재시도·페일오버·오류 없음"));
    }

    #[test]
    fn days_are_cut_at_seoul_midnight() {
        // 15:30Z(서울 00:30)는 다음 날이다.
        let generations = vec![
            generation("a", "s", "2026-12-14T14:59:00Z", "chat", "claude", "fresh", (10, 0, 1)),
            generation("b", "s", "2026-12-14T15:01:00Z", "chat", "claude", "fresh", (20, 0, 1)),
        ];
        let from = at("2026-12-13T15:00:00Z"); // 서울 12-14 00:00
        let ds = Dataset::build(&generations, &[], from, from + 2 * 86_400_000, 0, Bucket::Day);
        let rows = daily(&ds, &Filter::default());
        assert_eq!(rows.iter().map(|row| (row.label.as_str(), row.by_role.get("chat").copied().unwrap_or(0))).collect::<Vec<_>>(), [("12/14", 10), ("12/15", 20)]);
    }

    #[test]
    fn filters_by_role_and_model_and_reports_cost_only_when_present() {
        let mut paid = generation("p", "s", "2026-12-14T01:00:00Z", "thread", "claude", "fresh", (100, 0, 10));
        paid["costDetails"] = json!({"total": 0.25});
        let free = generation("q", "s2", "2026-12-14T02:00:00Z", "ledger", "gemini", "fresh", (300, 0, 30));
        let ds = Dataset::build(&[paid, free], &[], at("2026-12-14T00:00:00Z"), at("2026-12-15T00:00:00Z"), 0, Bucket::Day);
        let all = summarize(&ds, &Filter::default());
        assert_eq!(all.totals.cost, Some(0.25));
        let only = summarize(&ds, &Filter { role: Some("ledger".into()), model: None });
        assert_eq!((only.totals.calls, only.totals.prompt, only.totals.cost), (1, 300, None));
        assert!(only.insights.is_empty());
        let by_model = summarize(&ds, &Filter { role: None, model: Some("claude-y".into()) });
        assert_eq!(by_model.totals.prompt, 100);
    }

    #[test]
    fn tool_result_share_jump_and_failures_are_called_out() {
        // 앞 기간 도구 결과 비중 10%, 이 기간 90%.
        let mut before = generation("o", "s", "2026-12-07T01:00:00Z", "thread", "claude", "fresh", (100, 0, 10));
        before["metadata"]["est_tokens_tool_results"] = json!(10);
        before["metadata"]["est_tokens_message"] = json!(90);
        let mut failed = generation("n", "s", "2026-12-14T01:00:00Z", "thread", "claude", "fresh", (100, 0, 10));
        failed["metadata"]["retry"] = json!("true");
        failed["level"] = json!("ERROR");
        let ds = Dataset::build(&[before, failed], &[], at("2026-12-14T00:00:00Z"), at("2026-12-15T00:00:00Z"), at("2026-12-07T00:00:00Z"), Bucket::Day);
        let sum = summarize(&ds, &Filter::default());
        let texts: Vec<_> = sum.insights.iter().map(|item| item.text.clone()).collect();
        assert!(texts.iter().any(|text| text.contains("스레드 프롬프트의 90%가 도구 결과")), "{texts:?}");
        let last = sum.insights.last().map(|item| (item.tone, item.text.clone()));
        assert_eq!(last, Some(("err", "재시도 1회 · 오류 1회 (모델 호출 1회 중)".to_owned())));
    }

    #[test]
    fn percentiles_interpolate() {
        assert_eq!(percentile(&[], 0.5), None);
        assert_eq!(percentile(&[4.0], 0.95), Some(4.0));
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 0.5), Some(2.5));
        assert!(matches!(percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 0.95), Some(value) if (value - 4.8).abs() < 1e-9));
    }

    #[test]
    fn short_numbers_use_korean_units() {
        assert_eq!(short(950), "950");
        assert_eq!(short(1_234), "1,234");
        assert_eq!(short(118_000), "11.8만");
        assert_eq!(short(260_000), "26만");
        assert_eq!(short(250_000_000), "2.5억");
    }
}
