//! 반복 회차 펼치기: 요일·n번째 요일, COUNT·UNTIL, EXDATE, 시간대·서머타임 경계.

use chrono_tz::Tz;

use super::*;
use crate::calendar::{
    testing::{SEOUL, all_day, recurring},
    time::{parse_bound, parse_stored},
};

fn starts(event: &Event, zone: Tz, from: &str, to: &str) -> Vec<String> {
    occurrences_between(
        event,
        zone,
        parse_bound(from, zone, false).unwrap(),
        parse_bound(to, zone, false).unwrap(),
    )
    .unwrap()
    .into_iter()
    .map(Moment::to_stored)
    .collect()
}

#[test]
fn weekly_on_weekdays() {
    let event = recurring(
        "w",
        "2026-12-01T09:00:00+09:00",
        "2026-12-01T10:00:00+09:00",
        &["RRULE:FREQ=WEEKLY;BYDAY=TU,TH"],
    );
    assert_eq!(
        starts(&event, SEOUL, "2026-12-01", "2026-12-11"),
        [
            "2026-12-01T09:00:00+09:00",
            "2026-12-03T09:00:00+09:00",
            "2026-12-08T09:00:00+09:00",
            "2026-12-10T09:00:00+09:00",
        ]
    );
    assert_eq!(last_end_ms(&event, SEOUL).unwrap(), i64::MAX);
}

#[test]
fn monthly_on_the_second_tuesday() {
    let event = recurring(
        "m",
        "2026-12-08T19:00:00+09:00",
        "2026-12-08T20:00:00+09:00",
        &["RRULE:FREQ=MONTHLY;BYDAY=2TU"],
    );
    assert_eq!(
        starts(&event, SEOUL, "2026-12-01", "2027-03-01"),
        [
            "2026-12-08T19:00:00+09:00",
            "2027-01-12T19:00:00+09:00",
            "2027-02-09T19:00:00+09:00",
        ]
    );
}

#[test]
fn count_and_until_end_the_series() {
    let counted = recurring(
        "c",
        "2026-12-01T09:00:00+09:00",
        "2026-12-01T09:30:00+09:00",
        &["RRULE:FREQ=DAILY;COUNT=3"],
    );
    assert_eq!(starts(&counted, SEOUL, "2026-11-01", "2027-01-01").len(), 3);
    assert_eq!(
        last_end_ms(&counted, SEOUL).unwrap(),
        parse_bound("2026-12-03T09:30:00+09:00", SEOUL, false).unwrap()
    );

    // 날짜만 있는 UNTIL은 그날까지 포함한다.
    let until = recurring(
        "u",
        "2026-12-01T09:00:00+09:00",
        "2026-12-01T09:30:00+09:00",
        &["RRULE:FREQ=DAILY;UNTIL=20261204"],
    );
    assert_eq!(starts(&until, SEOUL, "2026-11-01", "2027-01-01").len(), 4);
    let utc_until = recurring(
        "z",
        "2026-12-01T09:00:00+09:00",
        "2026-12-01T09:30:00+09:00",
        &["RRULE:FREQ=DAILY;UNTIL=20261202T235959Z"],
    );
    // 12월 3일 9시(00:00Z)는 UNTIL보다 뒤다.
    assert_eq!(
        starts(&utc_until, SEOUL, "2026-11-01", "2027-01-01").len(),
        2
    );
    let before = parse_stored("2026-12-03T09:00:00+09:00", false, SEOUL).unwrap();
    assert_eq!(count_before(&counted, SEOUL, before).unwrap(), 2);
}

#[test]
fn exdates_remove_occurrences() {
    let event = recurring(
        "x",
        "2026-12-01T09:00:00+09:00",
        "2026-12-01T10:00:00+09:00",
        &[
            "RRULE:FREQ=DAILY;COUNT=4",
            "EXDATE;TZID=Asia/Seoul:20261202T090000",
            "EXDATE:20261203T000000Z",
        ],
    );
    assert_eq!(
        starts(&event, SEOUL, "2026-12-01", "2026-12-10"),
        ["2026-12-01T09:00:00+09:00", "2026-12-04T09:00:00+09:00"]
    );
}

#[test]
fn keeps_wall_clock_time_across_daylight_saving() {
    let new_york: Tz = chrono_tz::America::New_York;
    let mut event = recurring(
        "d",
        "2026-10-27T09:00:00-04:00",
        "2026-10-27T10:00:00-04:00",
        &["RRULE:FREQ=WEEKLY"],
    );
    event.time_zone = "America/New_York".into();
    // 2026-11-01에 서머타임이 끝난다.
    assert_eq!(
        starts(&event, new_york, "2026-10-26", "2026-11-11"),
        [
            "2026-10-27T09:00:00-04:00",
            "2026-11-03T09:00:00-05:00",
            "2026-11-10T09:00:00-05:00",
        ]
    );
}

#[test]
fn all_day_events_repeat_by_date_and_overlap_the_range() {
    let mut event = all_day("b", "2026-12-04", "2026-12-05");
    event.recurrence = vec!["RRULE:FREQ=YEARLY;UNTIL=20281204".into()];
    assert_eq!(
        starts(&event, SEOUL, "2026-01-01", "2030-01-01"),
        ["2026-12-04", "2027-12-04", "2028-12-04"]
    );
    // 범위 시작이 일정 중간이어도 겹치면 포함한다.
    let mut multi = all_day("t", "2026-12-01", "2026-12-04");
    multi.recurrence = vec!["RRULE:FREQ=WEEKLY;COUNT=2".into()];
    assert_eq!(
        starts(&multi, SEOUL, "2026-12-03", "2026-12-06"),
        ["2026-12-01"]
    );
}

#[test]
fn rewrites_the_end_of_a_rule() {
    let line = "RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=10";
    assert_eq!(rule_end(line), (Some(10), None));
    assert_eq!(
        with_end(line, RuleEnd::Until("20261207T235959Z".into())),
        "RRULE:FREQ=WEEKLY;BYDAY=TU;UNTIL=20261207T235959Z"
    );
    assert_eq!(
        with_end(
            line,
            RuleEnd::Keep {
                count: Some(4),
                until: None
            }
        ),
        "RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=4"
    );
    let at = parse_stored("2026-12-08T09:00:00+09:00", false, SEOUL).unwrap();
    assert_eq!(until_before(at), "20261207T235959Z");
    assert_eq!(until_before(Moment::Date(at.date())), "20261207");
    let invalid = recurring(
        "v",
        "2026-12-01T09:00:00+09:00",
        "2026-12-01T10:00:00+09:00",
        &["RRULE:FREQ=SOMETIMES"],
    );
    assert!(validate(&invalid, SEOUL).is_err());
}
