//! 알림: 알림 시각 계산(반복 포함), 중복 발송 방지, 놓친 알림, 다시 알림.

use domain::calendar::CalendarNotice;

use super::*;
use crate::calendar::time::{now_ms, parse_bound};

fn at(text: &str) -> i64 {
    parse_bound(text, SEOUL, false).unwrap()
}

#[test]
fn fires_each_reminder_once_including_repeating_occurrences() {
    let (_, service) = service(None);
    create(
        &service,
        EventDraft {
            reminders: Some(vec![30, 10]),
            location: "강남 미소치과".into(),
            ..draft(
                "치과 정기 검진",
                "2026-12-03T15:00:00+09:00",
                "2026-12-03T16:00:00+09:00",
            )
        },
        Actor::User,
    );
    let series = create(
        &service,
        EventDraft {
            reminders: Some(vec![5]),
            recurrence: vec!["FREQ=DAILY".into()],
            ..draft(
                "약 먹기",
                "2026-12-01T09:00:00+09:00",
                "2026-12-01T09:10:00+09:00",
            )
        },
        Actor::User,
    );
    let mut notices = service.subscribe();

    assert!(
        service
            .tick_reminders(at("2026-12-03T14:29:00+09:00"))
            .is_empty()
    );
    let sent = service.tick_reminders(at("2026-12-03T14:30:00+09:00"));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].minutes_before, sent[0].title.as_str()),
        (30, "치과 정기 검진")
    );
    assert!(sent[0].delivered);
    assert!(
        matches!(notices.try_recv(), Ok(CalendarNotice::Reminder { reminder }) if reminder.location == "강남 미소치과")
    );
    // 다음 확인 때 같은 알림을 다시 보내지 않는다.
    assert!(
        service
            .tick_reminders(at("2026-12-03T14:31:00+09:00"))
            .is_empty()
    );
    assert_eq!(
        service
            .tick_reminders(at("2026-12-03T14:50:30+09:00"))
            .len(),
        1
    );

    // 반복 일정은 회차마다 알린다.
    let sent = service.tick_reminders(at("2026-12-05T08:55:00+09:00"));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].instance_id,
        format!("{}@2026-12-05T00:00:00Z", series.event_id)
    );
    // 너무 오래 지난 알림은 보내지 않는다.
    assert!(
        service
            .tick_reminders(at("2026-12-06T09:30:00+09:00"))
            .is_empty()
    );
}

#[test]
fn keeps_undelivered_reminders_as_missed_and_snoozes() {
    let (_, service) = service(None);
    let now = now_ms();
    let start = chrono::DateTime::from_timestamp_millis(now + 25 * 60_000)
        .unwrap()
        .to_rfc3339();
    let end = chrono::DateTime::from_timestamp_millis(now + 85 * 60_000)
        .unwrap()
        .to_rfc3339();
    create(
        &service,
        EventDraft {
            reminders: Some(vec![30]),
            ..draft("보험 갱신", &start, &end)
        },
        Actor::User,
    );
    // 열린 웹(구독자)이 없으면 전하지 못한 알림으로 남는다.
    let sent = service.tick_reminders(now);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].delivered);
    let missed = service.take_missed_reminders().unwrap();
    assert_eq!(missed.len(), 1);
    assert!(service.take_missed_reminders().unwrap().is_empty());

    let snoozed = service.snooze(&missed[0].id, 10).unwrap();
    assert!(!snoozed.fired);
    let _notices = service.subscribe();
    assert!(service.tick_reminders(now + 5 * 60_000).is_empty());
    let sent = service.tick_reminders(now + 11 * 60_000);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, snoozed.id);
    assert!(sent[0].delivered);
    assert!(service.snooze(&missed[0].id, 0).is_err());
}

#[test]
fn builds_a_push_message_and_marks_pushed_reminders_delivered() {
    let (_, service) = service(None);
    create(
        &service,
        EventDraft {
            reminders: Some(vec![30]),
            location: "강남 미소치과".into(),
            ..draft(
                "치과 정기 검진",
                "2026-12-03T15:00:00+09:00",
                "2026-12-03T16:00:00+09:00",
            )
        },
        Actor::User,
    );
    let mut pushed = service.subscribe_reminders();
    // 열린 웹(`subscribe`)이 없으니 놓친 알림이 된다.
    let sent = service.tick_reminders(at("2026-12-03T14:30:00+09:00"));
    assert!(!sent[0].delivered);
    let reminder = pushed.try_recv().unwrap();
    assert_eq!(reminder.id, sent[0].id);

    let message = service.push_message(&reminder, at("2026-12-03T14:30:00+09:00"));
    assert_eq!(message.title, "Peter 일정 알림");
    assert_eq!(message.body, "30분 뒤 치과 정기 검진 · 강남 미소치과");
    assert_eq!(message.tag, reminder.id.as_str());
    assert!(
        message.url.starts_with("/#calendar/week/2026-12-03/"),
        "{}",
        message.url
    );

    service.mark_reminder_delivered(&reminder.id).unwrap();
    assert!(service.take_missed_reminders().unwrap().is_empty());
}
