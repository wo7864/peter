//! 캘린더 테스트 공용 도구.

use domain::{
    calendar::{Event, EventCreator, EventStatus},
    ids::{CalendarId, EventId},
};

pub const SEOUL: chrono_tz::Tz = chrono_tz::Asia::Seoul;

/// 서울 시간대의 시각 일정.
pub fn timed(id: &str, start: &str, end: &str) -> Event {
    Event {
        id: EventId::new(id),
        calendar_id: CalendarId::new("local"),
        remote_id: None,
        etag: None,
        remote_updated: None,
        title: format!("일정 {id}"),
        location: String::new(),
        notes: String::new(),
        start: start.into(),
        end: end.into(),
        time_zone: "Asia/Seoul".into(),
        all_day: false,
        recurrence: Vec::new(),
        recurring_event_id: None,
        original_start: None,
        status: EventStatus::Confirmed,
        reminders: None,
        attendees: Vec::new(),
        html_link: None,
        created_by: EventCreator::User,
        origin_session_id: None,
        origin_note: None,
        created_at: 0,
        updated_at: 0,
        dirty: false,
        deleted: false,
    }
}

pub fn recurring(id: &str, start: &str, end: &str, rule: &[&str]) -> Event {
    Event {
        recurrence: rule.iter().map(|line| (*line).to_owned()).collect(),
        ..timed(id, start, end)
    }
}

pub fn all_day(id: &str, start: &str, end: &str) -> Event {
    Event {
        all_day: true,
        ..timed(id, start, end)
    }
}
