//! 가짜 Google Calendar 서버를 상대로 한 요청·응답 처리.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Form, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use google_oauth::Credentials;
use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct Fake {
    revoked: bool,
    token_requests: usize,
    queries: Vec<HashMap<String, String>>,
    writes: Vec<(String, String, Option<String>, Value)>,
}

type Shared = Arc<Mutex<Fake>>;

async fn token(State(fake): State<Shared>, Form(form): Form<HashMap<String, String>>) -> Response {
    assert_eq!(form["grant_type"], "refresh_token");
    let mut fake = fake.lock().unwrap();
    fake.token_requests += 1;
    if fake.revoked {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_grant", "error_description": "Token has been expired or revoked." })),
        )
            .into_response();
    }
    Json(json!({ "access_token": "access", "expires_in": 3600 })).into_response()
}

async fn calendar_list() -> Json<Value> {
    Json(json!({ "items": [
        { "id": "me@example.com", "summary": "me@example.com", "accessRole": "owner", "primary": true, "selected": true,
          "backgroundColor": "#0b8043", "defaultReminders": [{ "method": "popup", "minutes": 30 }] },
        { "id": "ko#holiday@group", "summary": "공휴일", "accessRole": "reader", "selected": true }
    ]}))
}

async fn list_events(
    State(fake): State<Shared>,
    Path(calendar): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    assert_eq!(calendar, "ko#holiday@group");
    assert_eq!(query["singleEvents"], "false");
    assert_eq!(query["showDeleted"], "true");
    fake.lock().unwrap().queries.push(query.clone());
    if query.get("syncToken").map(String::as_str) == Some("old") {
        return (StatusCode::GONE, "fullSyncRequired").into_response();
    }
    match query.get("pageToken").map(String::as_str) {
        None => Json(json!({
            "items": [{ "id": "a", "status": "confirmed", "summary": "첫 쪽",
                        "start": { "date": "2026-12-25" }, "end": { "date": "2026-12-26" } }],
            "nextPageToken": "p2"
        }))
        .into_response(),
        Some(_) => Json(json!({
            "items": [{ "id": "b", "status": "cancelled" }],
            "nextSyncToken": "s1"
        }))
        .into_response(),
    }
}

async fn insert_event(
    State(fake): State<Shared>,
    Path(calendar): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert_eq!(query["sendUpdates"], "none");
    fake.lock()
        .unwrap()
        .writes
        .push(("POST".into(), calendar, None, body.clone()));
    let mut event = body;
    event["id"] = json!("new");
    event["etag"] = json!("\"1\"");
    event["updated"] = json!("2026-12-01T00:00:00Z");
    Json(event)
}

async fn patch_event(
    State(fake): State<Shared>,
    Path((calendar, id)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    assert_eq!(query["sendUpdates"], "none");
    let etag = headers
        .get("if-match")
        .map(|value| value.to_str().unwrap().to_owned());
    fake.lock().unwrap().writes.push((
        "PATCH".into(),
        format!("{calendar}/{id}"),
        etag.clone(),
        body.clone(),
    ));
    if etag.is_some() && etag.as_deref() != Some("\"current\"") {
        return (StatusCode::PRECONDITION_FAILED, "conditionNotMet").into_response();
    }
    let mut event = body;
    event["id"] = json!(id);
    event["etag"] = json!("\"2\"");
    Json(event).into_response()
}

async fn delete_event(Path((_calendar, id)): Path<(String, String)>) -> StatusCode {
    if id == "gone" {
        StatusCode::GONE
    } else {
        StatusCode::NO_CONTENT
    }
}

async fn fake_google() -> (GoogleCalendarClient, Shared) {
    let fake = Shared::default();
    let app = Router::new()
        .route("/token", post(token))
        .route("/calendar/v3/users/me/calendarList", get(calendar_list))
        .route(
            "/calendar/v3/calendars/{calendar}/events",
            get(list_events).post(insert_event),
        )
        .route(
            "/calendar/v3/calendars/{calendar}/events/{id}",
            axum::routing::patch(patch_event).delete(delete_event),
        )
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = GoogleCalendarClient::new(GoogleCalendarConfig {
        credentials: Credentials {
            token_url: format!("{base}/token"),
            ..Credentials::new("id".into(), "secret".into(), "refresh".into())
        },
        api_base: base.clone(),
    });
    (client, fake)
}

#[tokio::test]
async fn lists_calendars_and_pages_through_changes() {
    let (client, fake) = fake_google().await;
    let calendars = client.calendars().await.unwrap();
    assert_eq!(calendars.len(), 2);
    assert!(calendars[0].primary);
    assert_eq!(calendars[0].default_reminders, [30]);

    let changes = client
        .changes("ko#holiday@group", None, "2025-12-01T00:00:00Z")
        .await
        .unwrap();
    assert_eq!(changes.events.len(), 2);
    assert!(changes.events[1].cancelled);
    assert_eq!(changes.sync_token.as_deref(), Some("s1"));
    let fake = fake.lock().unwrap();
    assert_eq!(fake.queries[0]["timeMin"], "2025-12-01T00:00:00Z");
    assert_eq!(fake.queries[1]["pageToken"], "p2");
    // 토큰은 한 번 받아 캐시한다.
    assert_eq!(fake.token_requests, 1);
}

#[tokio::test]
async fn reports_expired_sync_tokens_and_conflicts() {
    let (client, fake) = fake_google().await;
    let expired = client.changes("ko#holiday@group", Some("old"), "x").await;
    assert_eq!(expired, Err(RemoteError::SyncTokenExpired));
    assert!(!fake.lock().unwrap().queries[0].contains_key("timeMin"));

    let event = RemoteEvent {
        title: "치과".into(),
        start: "2026-12-03T15:00:00+09:00".into(),
        end: "2026-12-03T16:00:00+09:00".into(),
        time_zone: "Asia/Seoul".into(),
        ..RemoteEvent::default()
    };
    let created = client.insert_event("me@example.com", &event).await.unwrap();
    assert_eq!(created.remote_id, "new");
    assert_eq!(created.title, "치과");

    let conflict = client
        .update_event("me@example.com", "new", &event, Some("\"stale\""))
        .await;
    assert_eq!(conflict, Err(RemoteError::Conflict));
    let updated = client
        .update_event("me@example.com", "new", &event, Some("\"current\""))
        .await
        .unwrap();
    assert_eq!(updated.etag.as_deref(), Some("\"2\""));
    assert_eq!(
        fake.lock().unwrap().writes[1].2.as_deref(),
        Some("\"stale\"")
    );

    assert_eq!(
        client.delete_event("me@example.com", "new", None).await,
        Ok(())
    );
    assert_eq!(
        client.delete_event("me@example.com", "gone", None).await,
        Err(RemoteError::NotFound)
    );
}

#[tokio::test]
async fn revoked_refresh_tokens_need_reconnecting() {
    let (client, fake) = fake_google().await;
    fake.lock().unwrap().revoked = true;
    match client.calendars().await {
        Err(RemoteError::Unauthorized(message)) => assert!(message.contains("invalid_grant")),
        other => panic!("expected Unauthorized, got {other:?}"),
    }
}
