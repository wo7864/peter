//! 실제 Google Calendar API 확인. 로컬에서만 플래그로 돌린다:
//! `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, `GOOGLE_REFRESH_TOKEN`을 넣고
//! `cargo test -p google-calendar --test live -- --ignored`.
//! 기본 캘린더에 일정 하나를 넣었다가 지운다.

use domain::calendar::{CalendarRemote, RemoteEvent};
use google_calendar::{GoogleCalendarClient, GoogleCalendarConfig};

fn client() -> GoogleCalendarClient {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    GoogleCalendarClient::new(GoogleCalendarConfig {
        client_id: var("GOOGLE_CLIENT_ID"),
        client_secret: var("GOOGLE_CLIENT_SECRET"),
        refresh_token: var("GOOGLE_REFRESH_TOKEN"),
        api_base: GoogleCalendarConfig::DEFAULT_API_BASE.into(),
        token_url: GoogleCalendarConfig::DEFAULT_TOKEN_URL.into(),
    })
}

#[tokio::test]
#[ignore = "needs GOOGLE_* credentials with the calendar scope"]
async fn round_trips_an_event_on_the_primary_calendar() {
    let client = client();
    let calendars = client.calendars().await.unwrap();
    let primary = calendars
        .iter()
        .find(|c| c.primary)
        .expect("primary calendar");
    let changes = client
        .changes(&primary.remote_id, None, "2026-01-01T00:00:00Z")
        .await
        .unwrap();
    assert!(changes.sync_token.is_some());

    let event = RemoteEvent {
        title: "Peter 연동 확인(자동 삭제)".into(),
        start: "2030-01-01T09:00:00+09:00".into(),
        end: "2030-01-01T09:30:00+09:00".into(),
        time_zone: "Asia/Seoul".into(),
        reminders: Some(vec![]),
        ..RemoteEvent::default()
    };
    let created = client
        .insert_event(&primary.remote_id, &event)
        .await
        .unwrap();
    let renamed = RemoteEvent {
        title: "Peter 연동 확인(수정됨)".into(),
        ..event
    };
    let updated = client
        .update_event(
            &primary.remote_id,
            &created.remote_id,
            &renamed,
            created.etag.as_deref(),
        )
        .await
        .unwrap();
    assert_eq!(updated.title, renamed.title);
    client
        .delete_event(&primary.remote_id, &created.remote_id, None)
        .await
        .unwrap();
}
