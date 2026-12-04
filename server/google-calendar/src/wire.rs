//! Google Calendar API v3의 JSON과 도메인 타입(`RemoteCalendar`, `RemoteEvent`) 사이 변환.

use chrono::{DateTime, Utc};
use domain::calendar::{CalendarAccess, RemoteCalendar, RemoteEvent};
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarListEntry {
    id: String,
    #[serde(default)]
    summary: String,
    summary_override: Option<String>,
    #[serde(default)]
    background_color: Option<String>,
    #[serde(default)]
    access_role: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    default_reminders: Vec<Reminder>,
}

#[derive(Debug, Deserialize)]
pub struct Reminder {
    #[serde(default)]
    minutes: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTime {
    date: Option<String>,
    date_time: Option<String>,
    time_zone: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminders {
    #[serde(default)]
    use_default: bool,
    #[serde(default)]
    overrides: Vec<Reminder>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attendee {
    email: Option<String>,
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleEvent {
    id: String,
    etag: Option<String>,
    #[serde(default)]
    status: String,
    updated: Option<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    start: EventTime,
    #[serde(default)]
    end: EventTime,
    #[serde(default)]
    recurrence: Vec<String>,
    recurring_event_id: Option<String>,
    original_start_time: Option<EventTime>,
    reminders: Option<Reminders>,
    #[serde(default)]
    attendees: Vec<Attendee>,
    html_link: Option<String>,
}

pub fn calendar(entry: CalendarListEntry) -> RemoteCalendar {
    let access = match entry.access_role.as_str() {
        "owner" => CalendarAccess::Owner,
        "writer" => CalendarAccess::Writer,
        _ => CalendarAccess::Reader,
    };
    RemoteCalendar {
        name: entry
            .summary_override
            .filter(|name| !name.is_empty())
            .unwrap_or(entry.summary),
        remote_id: entry.id,
        color: entry
            .background_color
            .filter(|color| color.len() == 7)
            .unwrap_or_else(|| "#4285f4".into()),
        access,
        primary: entry.primary,
        selected: entry.selected,
        default_reminders: entry.default_reminders.iter().map(|r| r.minutes).collect(),
    }
}

pub fn event(event: GoogleEvent) -> RemoteEvent {
    let all_day = event.start.date.is_some();
    let time_zone = event
        .start
        .time_zone
        .clone()
        .or_else(|| {
            event
                .original_start_time
                .as_ref()
                .and_then(|time| time.time_zone.clone())
        })
        .unwrap_or_default();
    let reminders = match event.reminders {
        Some(reminders) if !reminders.use_default => {
            let mut minutes: Vec<u32> = reminders.overrides.iter().map(|r| r.minutes).collect();
            minutes.sort_unstable();
            minutes.dedup();
            Some(minutes)
        }
        _ => None,
    };
    RemoteEvent {
        remote_id: event.id,
        etag: event.etag,
        updated: event.updated.as_deref().map_or(0, millis),
        cancelled: event.status == "cancelled",
        title: event.summary,
        location: event.location,
        notes: event.description,
        start: time_text(&event.start),
        end: time_text(&event.end),
        time_zone,
        all_day,
        recurrence: event.recurrence,
        recurring_remote_id: event.recurring_event_id,
        original_start: event.original_start_time.as_ref().and_then(original_key),
        reminders,
        attendees: event
            .attendees
            .into_iter()
            .filter_map(|attendee| attendee.display_name.or(attendee.email))
            .collect(),
        html_link: event.html_link,
    }
}

fn time_text(time: &EventTime) -> String {
    time.date
        .clone()
        .or_else(|| time.date_time.clone())
        .unwrap_or_default()
}

/// 원래 회차 시작을 도메인 형식(UTC `YYYY-MM-DDTHH:MM:SSZ` 또는 날짜)으로.
fn original_key(time: &EventTime) -> Option<String> {
    if let Some(date) = &time.date {
        return Some(date.clone());
    }
    let at = DateTime::parse_from_rfc3339(time.date_time.as_deref()?).ok()?;
    Some(
        at.with_timezone(&Utc)
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string(),
    )
}

fn millis(text: &str) -> u64 {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|at| u64::try_from(at.timestamp_millis()).ok())
        .unwrap_or_default()
}

/// 넣거나 덮어쓸 본문. 참석자는 넣지 않는다.
/// PATCH가 `date`와 `dateTime`을 함께 남기지 않도록 쓰지 않는 쪽은 `null`로 보낸다.
pub fn body(event: &RemoteEvent) -> Value {
    let time = |text: &str| {
        if event.all_day {
            json!({ "date": text, "dateTime": null, "timeZone": null })
        } else {
            json!({ "dateTime": text, "timeZone": event.time_zone, "date": null })
        }
    };
    let mut body = Map::new();
    body.insert("summary".into(), json!(event.title));
    body.insert("location".into(), json!(event.location));
    body.insert("description".into(), json!(event.notes));
    body.insert("start".into(), time(&event.start));
    body.insert("end".into(), time(&event.end));
    body.insert("status".into(), json!("confirmed"));
    body.insert(
        "reminders".into(),
        match &event.reminders {
            None => json!({ "useDefault": true }),
            Some(minutes) => json!({
                "useDefault": false,
                "overrides": minutes
                    .iter()
                    .map(|minutes| json!({ "method": "popup", "minutes": minutes }))
                    .collect::<Vec<_>>(),
            }),
        },
    );
    // 반복 예외는 원본의 규칙을 따르므로 보내지 않는다.
    if event.original_start.is_none() {
        body.insert("recurrence".into(), json!(event.recurrence));
    }
    Value::Object(body)
}

/// 반복 원본의 한 회차 ID: `<원본>_<YYYYMMDDTHHMMSSZ>`, 종일 일정은 `<원본>_<YYYYMMDD>`.
pub fn instance_id(master: &str, original_start: &str) -> String {
    let compact: String = original_start
        .chars()
        .filter(|c| *c != '-' && *c != ':')
        .collect();
    format!("{master}_{compact}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_events_with_exceptions_and_reminders() {
        let exception: GoogleEvent = serde_json::from_value(json!({
            "id": "gym_20261208T000000Z",
            "etag": "\"1\"",
            "status": "confirmed",
            "updated": "2026-12-01T01:00:00.000Z",
            "summary": "운동",
            "start": { "dateTime": "2026-12-08T10:00:00+09:00", "timeZone": "Asia/Seoul" },
            "end": { "dateTime": "2026-12-08T11:00:00+09:00", "timeZone": "Asia/Seoul" },
            "recurringEventId": "gym",
            "originalStartTime": { "dateTime": "2026-12-08T09:00:00+09:00", "timeZone": "Asia/Seoul" },
            "reminders": { "useDefault": false, "overrides": [{ "method": "popup", "minutes": 30 }, { "method": "email", "minutes": 30 }] },
            "attendees": [{ "email": "a@example.com", "displayName": "김민수" }, { "email": "b@example.com" }]
        }))
        .unwrap();
        let event = event(exception);
        assert_eq!(event.recurring_remote_id.as_deref(), Some("gym"));
        assert_eq!(
            event.original_start.as_deref(),
            Some("2026-12-08T00:00:00Z")
        );
        assert_eq!(event.reminders, Some(vec![30]));
        assert_eq!(event.attendees, ["김민수", "b@example.com"]);
        assert_eq!(event.updated, 1_796_086_800_000);

        let holiday: GoogleEvent = serde_json::from_value(json!({
            "id": "h", "status": "confirmed", "summary": "성탄절",
            "start": { "date": "2026-12-25" }, "end": { "date": "2026-12-26" },
            "reminders": { "useDefault": true }
        }))
        .unwrap();
        let holiday = super::event(holiday);
        assert!(holiday.all_day && holiday.reminders.is_none());
        assert_eq!(
            (holiday.start.as_str(), holiday.end.as_str()),
            ("2026-12-25", "2026-12-26")
        );

        let cancelled: GoogleEvent = serde_json::from_value(json!({
            "id": "gym_20261215", "status": "cancelled", "recurringEventId": "gym",
            "originalStartTime": { "date": "2026-12-15" }
        }))
        .unwrap();
        let cancelled = super::event(cancelled);
        assert!(cancelled.cancelled);
        assert_eq!(cancelled.original_start.as_deref(), Some("2026-12-15"));
    }

    #[test]
    fn writes_bodies_and_instance_ids() {
        let event = RemoteEvent {
            title: "치과".into(),
            start: "2026-12-03T15:00:00+09:00".into(),
            end: "2026-12-03T16:00:00+09:00".into(),
            time_zone: "Asia/Seoul".into(),
            reminders: Some(vec![30]),
            recurrence: vec!["RRULE:FREQ=WEEKLY".into()],
            ..RemoteEvent::default()
        };
        let body = body(&event);
        assert_eq!(body["start"]["dateTime"], "2026-12-03T15:00:00+09:00");
        assert!(body["start"]["date"].is_null());
        assert_eq!(body["reminders"]["overrides"][0]["minutes"], 30);
        assert_eq!(body["recurrence"][0], "RRULE:FREQ=WEEKLY");
        assert!(body.get("attendees").is_none());

        let exception = RemoteEvent {
            all_day: true,
            start: "2026-12-04".into(),
            end: "2026-12-05".into(),
            original_start: Some("2026-12-04".into()),
            ..RemoteEvent::default()
        };
        let body = super::body(&exception);
        assert_eq!(body["start"]["date"], "2026-12-04");
        assert!(body.get("recurrence").is_none());
        assert_eq!(body["reminders"]["useDefault"], true);

        assert_eq!(
            instance_id("gym", "2026-12-08T00:00:00Z"),
            "gym_20261208T000000Z"
        );
        assert_eq!(instance_id("gym", "2026-12-08"), "gym_20261208");
    }

    #[test]
    fn maps_calendar_access() {
        let entry: CalendarListEntry = serde_json::from_value(json!({
            "id": "ko.south_korea#holiday@group.v.calendar.google.com",
            "summary": "대한민국의 휴일", "summaryOverride": "대한민국 공휴일",
            "backgroundColor": "#d50000", "accessRole": "reader", "selected": true
        }))
        .unwrap();
        let calendar = calendar(entry);
        assert_eq!(calendar.name, "대한민국 공휴일");
        assert_eq!(calendar.access, CalendarAccess::Reader);
        assert!(calendar.selected && !calendar.primary);
    }
}
