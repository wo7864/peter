//! Google 동기화(가짜 원격): 가져오기, 내보내기, 취소, 410 재동기화, 충돌, 인증 만료.

use domain::{
    calendar::{CalendarAccess, CalendarStore, EditScope, EventCreator, EventPatch, SyncState},
    session::StoreError,
};

use super::*;
use crate::calendar::{sync::remote_calendar, time::now_ms};

fn remote_event(id: &str, title: &str, start: &str, end: &str) -> RemoteEvent {
    RemoteEvent {
        remote_id: id.into(),
        updated: 1,
        title: title.into(),
        start: start.into(),
        end: end.into(),
        time_zone: "Asia/Seoul".into(),
        ..RemoteEvent::default()
    }
}

fn google() -> Arc<FakeRemote> {
    let mut family = remote_calendar("family", CalendarAccess::Reader, false);
    family.selected = false;
    FakeRemote::with_calendars(vec![
        remote_calendar("me@example.com", CalendarAccess::Owner, true),
        remote_calendar("holiday", CalendarAccess::Reader, false),
        family,
    ])
}

fn titles(service: &CalendarService) -> Vec<String> {
    listed(service, "2026-11-30", "2026-12-31")
        .into_iter()
        .map(|(_, title)| title)
        .collect()
}

fn calendar_id(service: &CalendarService, remote: &str) -> domain::ids::CalendarId {
    service.find_calendar(remote).unwrap().id
}

#[tokio::test]
async fn imports_calendars_and_events_with_exceptions() {
    let remote = google();
    remote.put(
        "me@example.com",
        remote_event(
            "review",
            "분기 리뷰",
            "2026-12-03T11:00:00+09:00",
            "2026-12-03T12:00:00+09:00",
        ),
    );
    remote.put(
        "me@example.com",
        RemoteEvent {
            recurrence: vec!["RRULE:FREQ=WEEKLY;COUNT=3".into()],
            reminders: Some(vec![10]),
            ..remote_event(
                "gym",
                "운동",
                "2026-12-01T09:00:00+09:00",
                "2026-12-01T10:00:00+09:00",
            )
        },
    );
    remote.put(
        "me@example.com",
        RemoteEvent {
            recurring_remote_id: Some("gym".into()),
            original_start: Some("2026-12-08T00:00:00Z".into()),
            ..remote_event(
                "gym_2026-12-08T00:00:00Z",
                "운동",
                "2026-12-08T10:00:00+09:00",
                "2026-12-08T11:00:00+09:00",
            )
        },
    );
    remote.put(
        "me@example.com",
        RemoteEvent {
            remote_id: "gym_2026-12-15T00:00:00Z".into(),
            cancelled: true,
            recurring_remote_id: Some("gym".into()),
            original_start: Some("2026-12-15T00:00:00Z".into()),
            ..RemoteEvent::default()
        },
    );
    remote.put(
        "family",
        remote_event(
            "f",
            "가족 모임",
            "2026-12-05T18:00:00+09:00",
            "2026-12-05T20:00:00+09:00",
        ),
    );

    let (_, service) = service(Some(Arc::clone(&remote)));
    let status = service.sync().await;
    assert_eq!(status.state, SyncState::Idle, "{status:?}");

    let calendars = service.calendars().unwrap();
    assert_eq!(calendars.len(), 4);
    let primary = calendars.iter().find(|c| c.calendar.primary).unwrap();
    assert!(primary.agent_default && primary.calendar.enabled);
    let family = calendars
        .iter()
        .find(|c| c.calendar.name == "family")
        .unwrap();
    assert!(!family.calendar.enabled && family.read_only);

    assert_eq!(
        listed(&service, "2026-11-30", "2026-12-31"),
        [
            ("2026-12-01T09:00:00+09:00".into(), "운동".into()),
            ("2026-12-03T11:00:00+09:00".into(), "분기 리뷰".into()),
            ("2026-12-08T10:00:00+09:00".into(), "운동".into()),
        ]
    );
    let review = service
        .list_events(
            0,
            i64::MAX,
            &EventFilter {
                query: Some("리뷰".into()),
                calendar: None,
            },
        )
        .unwrap();
    assert_eq!(review[0].created_by, EventCreator::Google);
    assert_eq!(review[0].reminders, [30]);
    assert!(review[0].synced);
}

#[tokio::test]
async fn exports_local_changes() {
    let remote = google();
    let (store, service) = service(Some(Arc::clone(&remote)));
    service.sync().await;

    let view = create(
        &service,
        draft(
            "치과 정기 검진",
            "2026-12-03T15:00:00+09:00",
            "2026-12-03T16:00:00+09:00",
        ),
        Actor::Agent { session: None },
    );
    assert!(!view.synced);
    service.sync().await;
    let pushed = remote.live();
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].title, "치과 정기 검진");
    assert!(service.event(&view.id).unwrap().synced);

    service
        .update(
            &view.id,
            EventPatch {
                location: Some("강남 미소치과".into()),
                ..EventPatch::default()
            },
            None,
            Actor::Agent { session: None },
        )
        .unwrap();
    service.sync().await;
    assert_eq!(remote.live()[0].location, "강남 미소치과");

    // 반복 일정의 한 회차만 바꾸면 원격 회차 ID로 예외를 만든다.
    let series = create(
        &service,
        EventDraft {
            recurrence: vec!["FREQ=WEEKLY".into()],
            ..draft(
                "운동",
                "2026-12-01T09:00:00+09:00",
                "2026-12-01T10:00:00+09:00",
            )
        },
        Actor::User,
    );
    service.sync().await;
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
        .delete(
            &format!("{}@2026-12-15T00:00:00Z", series.event_id),
            Some(EditScope::This),
            Actor::User,
        )
        .unwrap();
    service.sync().await;
    let master_remote = store
        .get_event(&series.event_id)
        .unwrap()
        .unwrap()
        .remote_id
        .unwrap();
    let instance = remote
        .get(&format!("{master_remote}_2026-12-08T00:00:00Z"))
        .unwrap();
    assert_eq!(instance.start, "2026-12-08T10:00:00+09:00");
    assert!(
        remote
            .get(&format!("{master_remote}_2026-12-15T00:00:00Z"))
            .unwrap()
            .cancelled
    );

    service
        .delete(&view.id, None, Actor::Agent { session: None })
        .unwrap();
    service.sync().await;
    assert!(
        remote
            .get(
                remote
                    .calls()
                    .iter()
                    .find_map(|c| c.strip_prefix("delete "))
                    .unwrap()
            )
            .unwrap()
            .cancelled
    );
    assert!(store.get_event(&view.event_id).unwrap().is_none());
}

#[tokio::test]
async fn applies_remote_additions_and_deletions_incrementally() {
    let remote = google();
    remote.put(
        "me@example.com",
        remote_event(
            "a",
            "팀 회의",
            "2026-12-03T17:00:00+09:00",
            "2026-12-03T18:00:00+09:00",
        ),
    );
    let (_, service) = service(Some(Arc::clone(&remote)));
    service.sync().await;
    assert_eq!(titles(&service), ["팀 회의"]);

    remote.put(
        "me@example.com",
        remote_event(
            "b",
            "저녁 약속",
            "2026-12-18T19:00:00+09:00",
            "2026-12-18T21:00:00+09:00",
        ),
    );
    remote.put(
        "me@example.com",
        RemoteEvent {
            cancelled: true,
            ..remote.get("a").unwrap()
        },
    );
    service.sync().await;
    assert_eq!(titles(&service), ["저녁 약속"]);
    assert!(
        remote
            .calls()
            .iter()
            .any(|call| call.starts_with("changes ") && call != "changes full")
    );
}

#[tokio::test]
async fn refetches_everything_when_the_sync_token_expires() {
    let remote = google();
    remote.put(
        "me@example.com",
        remote_event(
            "a",
            "팀 회의",
            "2026-12-03T17:00:00+09:00",
            "2026-12-03T18:00:00+09:00",
        ),
    );
    remote.put(
        "me@example.com",
        remote_event(
            "b",
            "1:1 미팅",
            "2026-12-04T10:00:00+09:00",
            "2026-12-04T11:00:00+09:00",
        ),
    );
    let (_, service) = service(Some(Arc::clone(&remote)));
    service.sync().await;

    // 토큰이 만료된 사이 지워진 일정은 전체를 다시 받으면 사라진다.
    {
        let mut state = remote.state.lock().unwrap();
        state.expire_token = true;
        state.events.remove("b");
    }
    let status = service.sync().await;
    assert_eq!(status.state, SyncState::Idle);
    assert_eq!(titles(&service), ["팀 회의"]);
    // 처음 두 캘린더 전체 받기 + 만료된 캘린더 다시 받기.
    assert_eq!(
        remote
            .calls()
            .iter()
            .filter(|call| *call == "changes full")
            .count(),
        3
    );
}

#[tokio::test]
async fn keeps_the_later_change_on_conflict() {
    let remote = google();
    remote.put(
        "me@example.com",
        remote_event(
            "a",
            "원래 제목",
            "2026-12-03T17:00:00+09:00",
            "2026-12-03T18:00:00+09:00",
        ),
    );
    let (store, service) = service(Some(Arc::clone(&remote)));
    service.sync().await;
    let id = service
        .list_events(0, i64::MAX, &EventFilter::default())
        .unwrap()[0]
        .id
        .clone();
    let rename = |title: &str| EventPatch {
        title: Some(title.into()),
        ..EventPatch::default()
    };
    let now = u64::try_from(now_ms()).unwrap();

    // Google 쪽이 더 늦게 고쳤으면 Google을 남긴다.
    service
        .update(&id, rename("로컬 제목"), None, Actor::User)
        .unwrap();
    remote.put(
        "me@example.com",
        RemoteEvent {
            title: "Google 제목".into(),
            updated: now + 3_600_000,
            ..remote.get("a").unwrap()
        },
    );
    service.sync().await;
    assert_eq!(titles(&service), ["Google 제목"]);

    // 로컬이 더 늦게 고쳤으면 로컬을 남기고 Google에 보낸다.
    remote.put(
        "me@example.com",
        RemoteEvent {
            title: "오래된 Google 제목".into(),
            updated: now - 3_600_000,
            ..remote.get("a").unwrap()
        },
    );
    service
        .update(&id, rename("새 로컬 제목"), None, Actor::User)
        .unwrap();
    service.sync().await;
    assert_eq!(titles(&service), ["새 로컬 제목"]);
    assert_eq!(remote.get("a").unwrap().title, "새 로컬 제목");

    // 보내는 사이에 Google이 바뀌면(412) 다시 비교한다.
    service
        .update(&id, rename("보낼 제목"), None, Actor::User)
        .unwrap();
    remote.put_unseen(RemoteEvent {
        title: "끼어든 제목".into(),
        updated: now + 7_200_000,
        ..remote.get("a").unwrap()
    });
    service.sync().await;
    assert_eq!(titles(&service), ["끼어든 제목"]);
    let local = store
        .get_event(&domain::ids::EventId::new(&id))
        .unwrap()
        .unwrap();
    assert!(!local.dirty);
}

#[tokio::test]
async fn pauses_and_asks_to_reconnect_when_authorization_fails() {
    let remote = google();
    remote.state.lock().unwrap().unauthorized = true;
    let (_, service) = service(Some(Arc::clone(&remote)));
    let status = service.sync().await;
    assert_eq!(status.state, SyncState::NeedsReconnect);
    assert_eq!(service.sync_status().state, SyncState::NeedsReconnect);
}

#[tokio::test]
async fn disabling_a_calendar_drops_its_events() {
    let remote = google();
    remote.put(
        "holiday",
        remote_event(
            "h",
            "성탄절",
            "2026-12-25T00:00:00+09:00",
            "2026-12-26T00:00:00+09:00",
        ),
    );
    let (_, service) = service(Some(Arc::clone(&remote)));
    service.sync().await;
    assert_eq!(titles(&service), ["성탄절"]);
    let holiday = calendar_id(&service, "holiday");
    service
        .update_calendar(
            &holiday,
            domain::calendar::CalendarUpdate {
                enabled: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(titles(&service).is_empty());
    let _: Option<StoreError> = None;
}

#[tokio::test]
async fn fetches_calendars_without_incremental_sync_in_full() {
    let remote = FakeRemote::with_calendars(vec![remote_calendar(
        "holiday",
        CalendarAccess::Reader,
        false,
    )]);
    remote.state.lock().unwrap().never_incremental = vec!["holiday".into()];
    remote.put(
        "holiday",
        remote_event(
            "h",
            "성탄절",
            "2026-12-25T00:00:00+09:00",
            "2026-12-26T00:00:00+09:00",
        ),
    );
    let (_, service) = service(Some(Arc::clone(&remote)));
    for _ in 0..4 {
        assert_eq!(service.sync().await.state, SyncState::Idle);
    }
    assert_eq!(titles(&service), ["성탄절"]);
    // 처음 전체 + 410 두 번(각각 다시 전체) 뒤로는 토큰 없이 바로 전체를 받는다.
    let calls = remote.calls();
    let incremental = calls.iter().filter(|call| *call != "changes full").count();
    assert_eq!(incremental, 2, "{calls:?}");
    assert_eq!(calls.len(), 6, "{calls:?}");
}
