//! 도구: 날짜 형식 오류, 중복 경고와 `force`, 권한 거부, 읽기 전용 캘린더, 출처 세션 기록, 되돌리기.

use domain::{
    calendar::{Calendar, CalendarAccess, CalendarSource, CalendarStore, EventDraft},
    event::{AgentEvent, EventSink},
    ids::{CalendarId, SessionId, UndoId},
    session::{SessionMeta, SessionStore},
};
use store_sqlite::SqliteStore;

use super::*;

struct NoSink;

impl EventSink for NoSink {
    fn emit(&self, _event: AgentEvent) {}
}

struct Fixture {
    store: Arc<SqliteStore>,
    service: Arc<CalendarService>,
    toolset: Toolset,
    session: SessionId,
}

fn fixture() -> Fixture {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let session = SessionId::new("s1");
    store
        .create(&SessionMeta {
            id: session.clone(),
            created_at: 1,
            title: Some("이번 주 일정 정리".into()),
            backend: "test".into(),
            model: "m".into(),
            work_dir: None,
            repo: None,
            branch: None,
        })
        .unwrap();
    let service = Arc::new(
        CalendarService::new(
            Arc::clone(&store) as _,
            Arc::clone(&store) as _,
            None,
            chrono_tz::Asia::Seoul,
        )
        .unwrap(),
    );
    Fixture {
        toolset: toolset(Arc::clone(&service)),
        store,
        service,
        session,
    }
}

impl Fixture {
    async fn call(&self, name: &str, input: Value) -> ToolOutput {
        let tool = self
            .toolset
            .tools
            .iter()
            .find(|tool| tool.spec().name == name)
            .unwrap();
        let ctx = ToolContext {
            sink: &NoSink,
            session_id: Some(&self.session),
        };
        tool.call(input, &ctx).await
    }

    async fn json(&self, name: &str, input: Value) -> Value {
        let output = self.call(name, input).await;
        assert!(!output.is_error, "{}", output.summary());
        serde_json::from_str(&output.summary()).unwrap()
    }
}

fn dentist() -> Value {
    json!({
        "title": "치과 정기 검진",
        "start": "2026-12-03T15:00:00+09:00",
        "location": "강남 미소치과",
        "reminders": [30],
        "origin_note": "메일 「예약 확인 안내」에서 추출"
    })
}

#[tokio::test]
async fn rejects_times_without_an_offset() {
    let fixture = fixture();
    let output = fixture
        .call(
            "calendar_create_event",
            json!({ "title": "치과", "start": "2026-12-03 15:00" }),
        )
        .await;
    assert!(output.is_error);
    assert!(
        output.summary().contains("UTC offset"),
        "{}",
        output.summary()
    );
    let output = fixture
        .call(
            "calendar_list_events",
            json!({ "from": "내일", "to": "2026-12-07" }),
        )
        .await;
    assert!(output.is_error);
}

#[tokio::test]
async fn creates_with_origin_and_warns_on_duplicates() {
    let fixture = fixture();
    let created = fixture.json("calendar_create_event", dentist()).await;
    assert_eq!(created["result"], "created");
    assert_eq!(created["event"]["end"], "2026-12-03T16:00:00+09:00");
    assert_eq!(created["event"]["origin_session_id"], "s1");
    assert_eq!(created["event"]["origin_title"], "이번 주 일정 정리");
    assert_eq!(created["event"]["created_by"], "agent");
    assert!(created["undo_id"].is_string());

    let again = fixture.json("calendar_create_event", dentist()).await;
    assert_eq!(again["result"], "duplicate");
    assert_eq!(again["existing"][0]["title"], "치과 정기 검진");

    let mut forced = dentist();
    forced["force"] = json!(true);
    assert_eq!(
        fixture.json("calendar_create_event", forced).await["result"],
        "created"
    );

    let listed = fixture
        .json(
            "calendar_list_events",
            json!({ "from": "2026-12-03", "to": "2026-12-03", "query": "치과" }),
        )
        .await;
    assert_eq!(listed["count"], 2);
}

#[tokio::test]
async fn all_day_ends_are_inclusive_for_the_model() {
    let fixture = fixture();
    let created = fixture
        .json(
            "calendar_create_event",
            json!({ "title": "제주 여행", "start": "2026-12-10", "end": "2026-12-12", "all_day": true }),
        )
        .await;
    assert_eq!(created["event"]["end"], "2026-12-13");
    let listed = fixture
        .json(
            "calendar_list_events",
            json!({ "from": "2026-12-12", "to": "2026-12-12" }),
        )
        .await;
    assert_eq!(listed["events"][0]["end"], "2026-12-12");
}

#[tokio::test]
async fn refuses_to_change_user_events_and_read_only_calendars() {
    let fixture = fixture();
    let created = fixture
        .service
        .create(
            EventDraft {
                title: "사용자 일정".into(),
                start: "2026-12-04T10:00:00+09:00".into(),
                ..EventDraft::default()
            },
            Actor::User,
            false,
        )
        .unwrap();
    let CreateOutcome::Created(change) = created else {
        panic!("not created");
    };
    let output = fixture
        .call(
            "calendar_delete_event",
            json!({ "id": change.events[0].id }),
        )
        .await;
    assert!(output.is_error);
    assert!(output.summary().contains("created by the user"));

    fixture
        .store
        .save_calendar(&Calendar {
            id: CalendarId::new("holidays"),
            source: CalendarSource::Google,
            remote_id: Some("ko#holiday".into()),
            name: "대한민국 공휴일".into(),
            access: CalendarAccess::Reader,
            ..Calendar::local()
        })
        .unwrap();
    let mut input = dentist();
    input["calendar"] = json!("대한민국 공휴일");
    let output = fixture.call("calendar_create_event", input).await;
    assert!(output.is_error);
    assert!(output.summary().contains("read-only"));

    let calendars = fixture.json("calendar_list_calendars", json!({})).await;
    assert_eq!(calendars["time_zone"], "Asia/Seoul");
    assert_eq!(calendars["calendars"][1]["read_only"], true);
}

#[tokio::test]
async fn updates_repeating_events_by_scope_and_undoes() {
    let fixture = fixture();
    let created = fixture
        .json(
            "calendar_create_event",
            json!({
                "title": "운동",
                "start": "2026-12-01T09:00:00+09:00",
                "recurrence": "FREQ=WEEKLY;BYDAY=TU"
            }),
        )
        .await;
    let first = created["event"]["id"].as_str().unwrap().to_owned();
    let second = first.replace("2026-12-01", "2026-12-08");

    let output = fixture
        .call(
            "calendar_update_event",
            json!({ "id": second, "start": "2026-12-08T10:00:00+09:00" }),
        )
        .await;
    assert!(output.is_error);
    assert!(output.summary().contains("scope"));

    let updated = fixture
        .json(
            "calendar_update_event",
            json!({ "id": second, "start": "2026-12-08T10:00:00+09:00", "scope": "this" }),
        )
        .await;
    assert_eq!(updated["event"]["start"], "2026-12-08T10:00:00+09:00");
    let undo = UndoId::new(updated["undo_id"].as_str().unwrap());
    fixture.service.undo(&undo).unwrap();
    let listed = fixture
        .json(
            "calendar_list_events",
            json!({ "from": "2026-12-08", "to": "2026-12-08" }),
        )
        .await;
    assert_eq!(listed["events"][0]["start"], "2026-12-08T09:00:00+09:00");

    let deleted = fixture
        .json(
            "calendar_delete_event",
            json!({ "id": first, "scope": "all" }),
        )
        .await;
    assert_eq!(deleted["result"], "deleted");
    let listed = fixture
        .json(
            "calendar_list_events",
            json!({ "from": "2026-12-01", "to": "2026-12-31" }),
        )
        .await;
    assert_eq!(listed["count"], 0);
}
