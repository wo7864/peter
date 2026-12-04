//! 반복 회차 펼치기. RRULE 해석은 `rrule` 크레이트에 맡기고, 여기서는 저장 형식(Google과 같은
//! RRULE·EXDATE·RDATE 줄)을 그 입력으로 바꾸고 회차를 시간대 안의 시각으로 되돌린다.
//!
//! 시각 일정은 일정 시간대의 벽시계 시각으로 펼친다(서머타임이 바뀌어도 9시는 9시).
//! 종일 일정은 날짜만 의미가 있으므로 UTC 0시로 펼친 뒤 날짜만 쓴다.

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use domain::calendar::Event;
use rrule::{RRule, RRuleSet, Tz as RuleTz, Unvalidated};

use super::time::{Length, Moment, add_length, event_end, event_start, event_zone, length};

/// 한 번 조회에서 펼치는 최대 회차 수.
const MAX_OCCURRENCES: u16 = 2_000;
/// 반복이 끝나는 시각을 셀 때 펼쳐 보는 최대 회차 수. 넘으면 끝이 없다고 본다.
const MAX_COUNTED: u16 = 5_000;
const DAY_MS: i64 = 86_400_000;

/// 반복 원본의 회차 시작을 `[from_ms, to_ms)`와 겹치는 것만 시간순으로.
pub fn occurrences_between(
    event: &Event,
    fallback: Tz,
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<Moment>, String> {
    let zone = event_zone(event, fallback);
    let length = event_length(event, fallback)?;
    let span = match length {
        Length::Days(days) => days * DAY_MS,
        Length::Millis(millis) => millis,
    };
    let set = rule_set(event, fallback)?;
    let (Some(after), Some(before)) = (
        rule_time(from_ms.saturating_sub(span).saturating_sub(DAY_MS)),
        rule_time(to_ms.saturating_add(DAY_MS)),
    ) else {
        return Ok(Vec::new());
    };
    let result = set.after(after).before(before).all(MAX_OCCURRENCES);
    Ok(result
        .dates
        .into_iter()
        .map(|at| from_rule_time(at, event.all_day, zone))
        .filter(|start| {
            start.millis(zone) < to_ms && add_length(*start, length).millis(zone) > from_ms
        })
        .collect())
}

/// 이 시각 전에 있는 회차 수.
pub fn count_before(event: &Event, fallback: Tz, before: Moment) -> Result<u32, String> {
    let zone = event_zone(event, fallback);
    let Some(limit) = rule_time(before.millis(zone) - 1) else {
        return Ok(0);
    };
    let dates = rule_set(event, fallback)?
        .before(limit)
        .all(MAX_COUNTED)
        .dates;
    Ok(u32::try_from(dates.len()).unwrap_or(u32::MAX))
}

/// 반복이 끝나는 시각(마지막 회차의 끝, Unix 밀리초). 끝이 없으면 `i64::MAX`.
pub fn last_end_ms(event: &Event, fallback: Tz) -> Result<i64, String> {
    let set = rule_set(event, fallback)?;
    if set
        .get_rrule()
        .iter()
        .any(|rule| rule.get_count().is_none() && rule.get_until().is_none())
    {
        return Ok(i64::MAX);
    }
    let zone = event_zone(event, fallback);
    let length = event_length(event, fallback)?;
    let result = set.all(MAX_COUNTED);
    if result.limited {
        return Ok(i64::MAX);
    }
    let last = result
        .dates
        .into_iter()
        .map(|at| from_rule_time(at, event.all_day, zone))
        .max_by_key(|start| start.millis(zone));
    let start = event_start(event, fallback)?;
    let end = add_length(last.unwrap_or(start), length);
    Ok(end.millis(zone))
}

/// 저장된 반복 줄이 올바른지 확인한다(펼칠 수 있는지).
pub fn validate(event: &Event, fallback: Tz) -> Result<(), String> {
    rule_set(event, fallback).map(drop)
}

fn event_length(event: &Event, fallback: Tz) -> Result<Length, String> {
    Ok(length(
        event_start(event, fallback)?,
        event_end(event, fallback)?,
    ))
}

fn rule_set(event: &Event, fallback: Tz) -> Result<RRuleSet, String> {
    let zone = event_zone(event, fallback);
    let start = event_start(event, fallback)?;
    let dt_start = to_rule_time(start, zone);
    let mut set = RRuleSet::new(dt_start);
    for line in &event.recurrence {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (head, value) = line
            .split_once(':')
            .ok_or_else(|| format!("invalid recurrence line `{line}`"))?;
        let mut parts = head.split(';');
        let name = parts.next().unwrap_or_default().trim().to_ascii_uppercase();
        let params: Vec<(String, String)> = parts
            .filter_map(|part| part.split_once('='))
            .map(|(key, value)| (key.trim().to_ascii_uppercase(), value.trim().to_owned()))
            .collect();
        match name.as_str() {
            "RRULE" => {
                let normalized = normalize_rule(value, event.all_day, zone)?;
                let rule: RRule<Unvalidated> = normalized
                    .parse()
                    .map_err(|error| format!("invalid RRULE `{value}`: {error}"))?;
                let rule = rule
                    .validate(dt_start)
                    .map_err(|error| format!("invalid RRULE `{value}`: {error}"))?;
                set = set.rrule(rule);
            }
            "EXDATE" => {
                for date in parse_dates(value, &params, event.all_day, zone, start)? {
                    set = set.exdate(date);
                }
            }
            "RDATE" => {
                for date in parse_dates(value, &params, event.all_day, zone, start)? {
                    set = set.rdate(date);
                }
            }
            // EXRULE 등 다른 줄은 Google도 쓰지 않는다.
            _ => {}
        }
    }
    Ok(set)
}

/// RRULE의 UNTIL을 `rrule`이 받는 UTC 형식으로 바꾼다. 날짜만 있으면 그날 끝까지 포함한다.
fn normalize_rule(value: &str, all_day: bool, zone: Tz) -> Result<String, String> {
    value
        .split(';')
        .filter(|part| !part.trim().is_empty())
        .map(|part| match part.split_once('=') {
            Some((key, until)) if key.trim().eq_ignore_ascii_case("UNTIL") => {
                normalize_until(until.trim(), all_day, zone).map(|until| format!("UNTIL={until}"))
            }
            _ => Ok(part.trim().to_owned()),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join(";"))
}

fn normalize_until(value: &str, all_day: bool, zone: Tz) -> Result<String, String> {
    if value.ends_with('Z') || value.ends_with('z') {
        return Ok(value.to_ascii_uppercase());
    }
    let invalid = || format!("invalid UNTIL `{value}`");
    if value.len() == 8 {
        let date = NaiveDate::parse_from_str(value, "%Y%m%d").map_err(|_| invalid())?;
        if all_day {
            return Ok(format!("{value}T000000Z"));
        }
        let end_of_day = date.and_hms_opt(23, 59, 59).ok_or_else(invalid)?;
        return Ok(utc_basic(local_to_utc(end_of_day, zone)));
    }
    let local = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").map_err(|_| invalid())?;
    if all_day {
        Ok(format!("{value}Z"))
    } else {
        Ok(utc_basic(local_to_utc(local, zone)))
    }
}

fn local_to_utc(local: NaiveDateTime, zone: Tz) -> DateTime<Utc> {
    zone.from_local_datetime(&local)
        .latest()
        .map_or_else(|| local.and_utc(), |at| at.with_timezone(&Utc))
}

fn utc_basic(at: DateTime<Utc>) -> String {
    at.format("%Y%m%dT%H%M%SZ").to_string()
}

/// EXDATE·RDATE 값. `TZID`가 있으면 그 시간대, 없고 `Z`도 없으면 일정 시간대로 읽는다.
fn parse_dates(
    value: &str,
    params: &[(String, String)],
    all_day: bool,
    zone: Tz,
    start: Moment,
) -> Result<Vec<DateTime<RuleTz>>, String> {
    let line_zone = match params.iter().find(|(key, _)| key == "TZID") {
        Some((_, name)) => name
            .parse::<Tz>()
            .map_err(|_| format!("unknown TZID `{name}`"))?,
        None => zone,
    };
    value
        .split(',')
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| {
            let invalid = || format!("invalid date `{text}` in recurrence");
            let date_part = text.get(..8).ok_or_else(invalid)?;
            let date = NaiveDate::parse_from_str(date_part, "%Y%m%d").map_err(|_| invalid())?;
            if all_day {
                return Ok(to_rule_time(Moment::Date(date), zone));
            }
            if text.len() == 8 {
                // 시각 일정의 날짜 제외: 그날의 원래 시작 시각.
                let time = match start {
                    Moment::At(at) => at.time(),
                    Moment::Date(_) => NaiveTime::MIN,
                };
                let at = local_to_utc(date.and_time(time), zone);
                return Ok(at.with_timezone(&RuleTz::UTC));
            }
            let basic = text.trim_end_matches(['Z', 'z']);
            let local =
                NaiveDateTime::parse_from_str(basic, "%Y%m%dT%H%M%S").map_err(|_| invalid())?;
            let at = if basic.len() < text.len() {
                local.and_utc()
            } else {
                local_to_utc(local, line_zone)
            };
            Ok(at.with_timezone(&RuleTz::UTC))
        })
        .collect()
}

fn to_rule_time(moment: Moment, zone: Tz) -> DateTime<RuleTz> {
    match moment {
        Moment::Date(date) => RuleTz::UTC.from_utc_datetime(&date.and_time(NaiveTime::MIN)),
        Moment::At(at) => at.with_timezone(&RuleTz::Tz(zone)),
    }
}

fn from_rule_time(at: DateTime<RuleTz>, all_day: bool, zone: Tz) -> Moment {
    if all_day {
        Moment::Date(at.with_timezone(&Utc).date_naive())
    } else {
        Moment::At(at.with_timezone(&zone))
    }
}

/// 펼칠 수 있는 시각 범위(1900년~2200년). 끝이 없는 조회 범위를 여기로 줄인다.
const MIN_RULE_MS: i64 = -2_208_988_800_000;
const MAX_RULE_MS: i64 = 7_258_118_400_000;

fn rule_time(millis: i64) -> Option<DateTime<RuleTz>> {
    RuleTz::UTC
        .timestamp_millis_opt(millis.clamp(MIN_RULE_MS, MAX_RULE_MS))
        .single()
}

/// RRULE 줄의 COUNT·UNTIL을 바꾼다. 반복을 이 시각 전에서 끊거나, 남은 횟수로 새로 시작할 때 쓴다.
pub fn with_end(line: &str, end: RuleEnd) -> String {
    let Some(value) = line
        .strip_prefix("RRULE:")
        .or_else(|| line.strip_prefix("rrule:"))
    else {
        return line.to_owned();
    };
    let mut parts: Vec<String> = value
        .split(';')
        .filter(|part| {
            let key = part.split('=').next().unwrap_or_default().trim();
            !part.trim().is_empty()
                && !key.eq_ignore_ascii_case("COUNT")
                && !key.eq_ignore_ascii_case("UNTIL")
        })
        .map(str::to_owned)
        .collect();
    match end {
        RuleEnd::Keep { count, until } => {
            if let Some(count) = count {
                parts.push(format!("COUNT={count}"));
            }
            if let Some(until) = until {
                parts.push(format!("UNTIL={until}"));
            }
        }
        RuleEnd::Until(until) => parts.push(format!("UNTIL={until}")),
    }
    format!("RRULE:{}", parts.join(";"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleEnd {
    Keep {
        count: Option<u32>,
        until: Option<String>,
    },
    Until(String),
}

/// RRULE 줄의 COUNT와 UNTIL 값.
pub fn rule_end(line: &str) -> (Option<u32>, Option<String>) {
    let value = line.split_once(':').map_or(line, |(_, value)| value);
    let mut count = None;
    let mut until = None;
    for part in value.split(';') {
        match part.split_once('=') {
            Some((key, value)) if key.trim().eq_ignore_ascii_case("COUNT") => {
                count = value.trim().parse().ok();
            }
            Some((key, value)) if key.trim().eq_ignore_ascii_case("UNTIL") => {
                until = Some(value.trim().to_owned());
            }
            _ => {}
        }
    }
    (count, until)
}

/// 이 회차 바로 전까지로 끊는 UNTIL 값.
pub fn until_before(start: Moment) -> String {
    match start {
        Moment::Date(date) => date.pred_opt().unwrap_or(date).format("%Y%m%d").to_string(),
        Moment::At(at) => utc_basic(at.with_timezone(&Utc) - chrono::Duration::seconds(1)),
    }
}

#[cfg(test)]
mod tests;
