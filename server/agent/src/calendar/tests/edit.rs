//! 추가·수정·삭제: 반복 범위(this/following/all), 권한, 읽기 전용, 출처, 중복 경고, 되돌리기.

use domain::{
    calendar::{
        AgentEditPolicy, Calendar, CalendarAccess, CalendarSettings, CalendarSource, CalendarStore,
        EditScope, EventCreator, EventDraft, EventPatch,
    },
    ids::CalendarId,
    session::SessionStore,
};

use super::*;
use crate::calendar::CalendarError;

const TUESDAY: &str = "2026-12-01T09:00:00+09:00";

fn weekly(service: &CalendarService, actor: Actor<'_>, rule: &str) -> EventView {
    create(
        service,
        EventDraft {
            recurrence: vec![rule.into()],
            ..draft("운동", TUESDAY, "2026-12-01T10:00:00+09:00")
        },
        actor,
    )
}

fn agent() -> Actor<'static> {
    Actor::Agent { session: None }
}

fn starts(service: &CalendarService) -> Vec<(String, String)> {
    listed(service, "2026-11-30", "2026-12-30")
}

#[test]
fn scope_this_changes_one_occurrence() {
    let (_, service) = service(None);
    let series = weekly(&service, Actor::User, "FREQ=WEEKLY;BYDAY=TU");
    assert_eq!(
        series.id,
        format!("{}@2026-12-01T00:00:00Z", series.event_id)
    );
    let second = format!("{}@2026-12-08T00:00:00Z", series.event_id);
    let patch = EventPatch {
        start: Some("2026-12-08T10:00:00+09:00".into()),
        ..EventPatch::default()
    };

    let missing = service.update(&second, patch.clone(), None, Actor::User);
    assert!(matches!(missing, Err(CalendarError::Invalid(message)) if message.contains("scope")));

    let change = service
        .update(&second, patch, Some(EditScope::This), Actor::User)
        .unwrap();
    assert_eq!(change.events[0].id, second);
    assert_eq!(change.events[0].end, "2026-12-08T11:00:00+09:00");
    let times: Vec<String> = starts(&service)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    assert_eq!(
        times,
        [
            "2026-12-01T09:00:00+09:00",
            "2026-12-08T10:00:00+09:00",
            "2026-12-15T09:00:00+09:00",
            "2026-12-22T09:00:00+09:00",
            "2026-12-29T09:00:00+09:00",
        ]
    );

    // 같은 회차를 다시 고치면 예외를 고친다.
    service
        .update(
            &second,
            EventPatch {
                title: Some("늦은 운동".into()),
                ..EventPatch::default()
            },
            Some(EditScope::This),
            Actor::User,
        )
        .unwrap();
    assert_eq!(starts(&service)[1].1, "늦은 운동");
}

#[test]
fn scope_following_splits_the_series() {
    let (store, service) = service(None);
    let series = weekly(&service, Actor::User, "FREQ=WEEKLY;BYDAY=TU;COUNT=5");
    let third = format!("{}@2026-12-15T00:00:00Z", series.event_id);
    let change = service
        .update(
            &third,
            EventPatch {
                title: Some("새 운동".into()),
                ..EventPatch::default()
            },
            Some(EditScope::Following),
            Actor::User,
        )
        .unwrap();
    assert_ne!(change.events[0].event_id, series.event_id);
    assert_eq!(
        starts(&service),
        [
            ("2026-12-01T09:00:00+09:00".into(), "운동".into()),
            ("2026-12-08T09:00:00+09:00".into(), "운동".into()),
            ("2026-12-15T09:00:00+09:00".into(), "새 운동".into()),
            ("2026-12-22T09:00:00+09:00".into(), "새 운동".into()),
            ("2026-12-29T09:00:00+09:00".into(), "새 운동".into()),
        ]
    );
    let old = store.get_event(&series.event_id).unwrap().unwrap();
    assert_eq!(
        old.recurrence,
        ["RRULE:FREQ=WEEKLY;BYDAY=TU;UNTIL=20261214T235959Z"]
    );
    assert_eq!(
        change.events[0].recurrence,
        ["RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=3"]
    );
}

#[test]
fn scope_all_moves_every_occurrence() {
    let (_, service) = service(None);
    let series = weekly(&service, Actor::User, "FREQ=WEEKLY;BYDAY=TU");
    let second = format!("{}@2026-12-08T00:00:00Z", series.event_id);
    service
        .update(
            &second,
            EventPatch {
                start: Some("2026-12-08T10:00:00+09:00".into()),
                ..EventPatch::default()
            },
            Some(EditScope::This),
            Actor::User,
        )
        .unwrap();
    service
        .update(
            &second,
            EventPatch {
                start: Some("2026-12-08T07:30:00+09:00".into()),
                title: Some("아침 운동".into()),
                ..EventPatch::default()
            },
            Some(EditScope::All),
            Actor::User,
        )
        .unwrap();
    let all = starts(&service);
    assert_eq!(all.len(), 5);
    assert!(
        all.iter()
            .all(|(start, title)| start.ends_with("T07:30:00+09:00") && title == "아침 운동")
    );
    assert_eq!(all[0].0, "2026-12-01T07:30:00+09:00");
}

#[test]
fn deletes_this_following_and_all() {
    let (_, service) = service(None);
    let series = weekly(&service, Actor::User, "FREQ=WEEKLY;BYDAY=TU");
    let id = |date: &str| format!("{}@{date}T00:00:00Z", series.event_id);
    service
        .delete(&id("2026-12-08"), Some(EditScope::This), Actor::User)
        .unwrap();
    assert_eq!(starts(&service).len(), 4);
    service
        .delete(&id("2026-12-22"), Some(EditScope::Following), Actor::User)
        .unwrap();
    let times: Vec<String> = starts(&service)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    assert_eq!(
        times,
        ["2026-12-01T09:00:00+09:00", "2026-12-15T09:00:00+09:00"]
    );
    service
        .delete(&id("2026-12-15"), Some(EditScope::All), Actor::User)
        .unwrap();
    assert!(starts(&service).is_empty());
}

#[test]
fn rejects_bad_times_with_reasons() {
    let (_, service) = service(None);
    let error = service
        .create(
            draft("x", "2026-12-03T15:00:00", "2026-12-03T16:00:00"),
            Actor::User,
            false,
        )
        .unwrap_err();
    assert!(error.to_string().contains("UTC offset"));
    let error = service
        .create(
            draft(
                "x",
                "2026-12-03T16:00:00+09:00",
                "2026-12-03T15:00:00+09:00",
            ),
            Actor::User,
            false,
        )
        .unwrap_err();
    assert!(error.to_string().contains("after start"));
    let all_day = create(
        &service,
        EventDraft {
            title: "부모님 생신".into(),
            start: "2026-12-04".into(),
            all_day: true,
            ..EventDraft::default()
        },
        Actor::User,
    );
    assert_eq!(
        (all_day.start.as_str(), all_day.end.as_str()),
        ("2026-12-04", "2026-12-05")
    );
}

#[test]
fn agent_may_only_change_its_own_events_by_default() {
    let (store, service) = service(None);
    let mine = create(
        &service,
        draft(
            "사용자 일정",
            "2026-12-03T15:00:00+09:00",
            "2026-12-03T16:00:00+09:00",
        ),
        Actor::User,
    );
    let denied = service.delete(&mine.id, None, agent());
    assert!(
        matches!(denied, Err(CalendarError::Forbidden(message)) if message.contains("created by the user"))
    );

    let agents = create(
        &service,
        draft(
            "에이전트 일정",
            "2026-12-04T15:00:00+09:00",
            "2026-12-04T16:00:00+09:00",
        ),
        agent(),
    );
    assert_eq!(agents.created_by, EventCreator::Agent);
    service.delete(&agents.id, None, agent()).unwrap();

    store
        .save_settings(&CalendarSettings {
            agent_edit: AgentEditPolicy::All,
            ..CalendarSettings::default()
        })
        .unwrap();
    service.delete(&mine.id, None, agent()).unwrap();
}

#[test]
fn read_only_calendars_reject_writes() {
    let (store, service) = service(None);
    store
        .save_calendar(&Calendar {
            id: CalendarId::new("holidays"),
            source: CalendarSource::Google,
            remote_id: Some("ko#holiday".into()),
            name: "대한민국 공휴일".into(),
            access: CalendarAccess::Reader,
            ..Calendar::local()
        })
        .unwrap();
    let error = service
        .create(
            EventDraft {
                calendar_id: Some(CalendarId::new("holidays")),
                ..draft(
                    "휴일",
                    "2026-12-25T09:00:00+09:00",
                    "2026-12-25T10:00:00+09:00",
                )
            },
            agent(),
            false,
        )
        .unwrap_err();
    assert!(matches!(error, CalendarError::Forbidden(message) if message.contains("read-only")));
    assert!(service.find_calendar("대한민국 공휴일").is_ok());
    assert!(
        service
            .update_settings(CalendarSettings {
                default_calendar: Some(CalendarId::new("holidays")),
                ..CalendarSettings::default()
            })
            .is_err()
    );
}

#[test]
fn records_the_origin_session_and_marks_deleted_conversations() {
    let (store, service) = service(None);
    let session_id = session(&store, "s1", "이번 주 일정 정리");
    let view = create(
        &service,
        EventDraft {
            origin_note: Some("메일 「예약 확인 안내」에서 추출".into()),
            ..draft(
                "치과 정기 검진",
                "2026-12-03T15:00:00+09:00",
                "2026-12-03T16:00:00+09:00",
            )
        },
        Actor::Agent {
            session: Some(&session_id),
        },
    );
    assert_eq!(view.origin_session_id.as_ref(), Some(&session_id));
    assert_eq!(view.origin_title.as_deref(), Some("이번 주 일정 정리"));
    assert!(!view.origin_deleted);

    store.delete(&session_id).unwrap();
    let view = service.event(&view.id).unwrap();
    assert_eq!(view.origin_session_id.as_ref(), Some(&session_id));
    assert!(view.origin_deleted);
    assert_eq!(
        view.origin_note.as_deref(),
        Some("메일 「예약 확인 안내」에서 추출")
    );
}

#[test]
fn warns_about_duplicates_unless_forced() {
    let (_, service) = service(None);
    let first = draft(
        "치과 정기 검진",
        "2026-12-03T15:00:00+09:00",
        "2026-12-03T16:00:00+09:00",
    );
    created(service.create(first.clone(), agent(), false).unwrap());
    let again = draft(
        "치과 정기검진",
        "2026-12-03T15:30:00+09:00",
        "2026-12-03T16:30:00+09:00",
    );
    match service.create(again.clone(), agent(), false).unwrap() {
        CreateOutcome::Duplicates(found) => assert_eq!(found[0].title, "치과 정기 검진"),
        CreateOutcome::Created(_) => panic!("expected a duplicate warning"),
    }
    // 다른 시각이면 중복이 아니다.
    created(
        service
            .create(
                draft(
                    "치과 정기 검진",
                    "2026-12-10T15:00:00+09:00",
                    "2026-12-10T16:00:00+09:00",
                ),
                agent(),
                false,
            )
            .unwrap(),
    );
    created(service.create(again, agent(), true).unwrap());
    assert_eq!(listed(&service, "2026-12-01", "2026-12-31").len(), 3);
}

#[test]
fn undo_restores_agent_changes() {
    let (_, service) = service(None);
    let (view, undo) = created(
        service
            .create(
                draft(
                    "치과",
                    "2026-12-03T15:00:00+09:00",
                    "2026-12-03T16:00:00+09:00",
                ),
                agent(),
                false,
            )
            .unwrap(),
    );
    service.undo(&undo.unwrap()).unwrap();
    assert!(service.event(&view.id).is_err());

    let series = weekly(&service, agent(), "FREQ=WEEKLY;BYDAY=TU");
    let before = starts(&service);
    let third = format!("{}@2026-12-15T00:00:00Z", series.event_id);
    let change = service
        .update(
            &third,
            EventPatch {
                start: Some("2026-12-15T11:00:00+09:00".into()),
                ..EventPatch::default()
            },
            Some(EditScope::Following),
            agent(),
        )
        .unwrap();
    assert_ne!(starts(&service), before);
    service.undo(change.undo_id.as_ref().unwrap()).unwrap();
    assert_eq!(starts(&service), before);
    assert!(service.undo(change.undo_id.as_ref().unwrap()).is_err());

    let deleted = service
        .delete(&third, Some(EditScope::All), agent())
        .unwrap();
    assert!(starts(&service).is_empty());
    service.undo(deleted.undo_id.as_ref().unwrap()).unwrap();
    assert_eq!(starts(&service), before);

    // 사용자 작업은 되돌리기 기록을 남기지 않는다.
    let (_, undo) = created(
        service
            .create(
                draft(
                    "회의",
                    "2026-12-05T15:00:00+09:00",
                    "2026-12-05T16:00:00+09:00",
                ),
                Actor::User,
                false,
            )
            .unwrap(),
    );
    assert!(undo.is_none());
}
