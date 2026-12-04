//! 캘린더 REST API와 `/ws/calendar`(일정 변경, 동기화 상태, 비서 알림).

use agent::calendar::{
    Actor, CalendarError, CreateOutcome, EventFilter, schedule_runs, time::parse_bound,
};
use axum::{
    Json,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    calendar::{
        CalendarNotice, CalendarSettings, CalendarSettingsView, CalendarUpdate, EditScope,
        EventDraft, EventList, EventPatch,
    },
    ids::{CalendarId, ReminderId, UndoId},
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;
use ts_rs::TS;

use crate::{AppState, ws::WS_PROTOCOL};

/// 다시 알림 기본값(분).
const DEFAULT_SNOOZE_MINUTES: u32 = 10;

/// 일정 수정 요청: 바꿀 필드와, 반복 일정이면 범위.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EventUpdateRequest {
    #[serde(flatten)]
    pub patch: EventPatch,
    #[serde(default)]
    #[ts(optional)]
    pub scope: Option<EditScope>,
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    from: String,
    to: String,
    /// 예약 실행을 겹쳐 보여 줄지.
    #[serde(default)]
    schedules: bool,
    calendar: Option<String>,
    query: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScopeQuery {
    scope: Option<EditScope>,
}

#[derive(Debug, Default, Deserialize, Serialize, TS)]
#[ts(export)]
pub struct SnoozeRequest {
    #[serde(default)]
    #[ts(optional)]
    pub minutes: Option<u32>,
}

fn failed(error: &CalendarError) -> Response {
    let status = match error {
        CalendarError::Store(_) => {
            tracing::error!(%error, "calendar store failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
        CalendarError::Invalid(_) => StatusCode::BAD_REQUEST,
        CalendarError::NotFound(_) => StatusCode::NOT_FOUND,
        CalendarError::Forbidden(_) => StatusCode::FORBIDDEN,
    };
    (status, error.to_string()).into_response()
}

fn respond<T: Serialize>(result: Result<T, CalendarError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn calendars(State(state): State<AppState>) -> Response {
    respond(state.calendar.calendars())
}

pub async fn update_calendar(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<CalendarUpdate>,
) -> Response {
    let enabled = update.enabled == Some(true);
    let result = state.calendar.update_calendar(&CalendarId::new(id), update);
    // 가져오기를 켜면 바로 받는다.
    if enabled && result.is_ok() {
        state.calendar.request_sync();
    }
    respond(result)
}

pub async fn events(State(state): State<AppState>, Query(query): Query<EventsQuery>) -> Response {
    let zone = state.calendar.zone();
    let (from, to) = match (
        parse_bound(&query.from, zone, false),
        parse_bound(&query.to, zone, false),
    ) {
        (Ok(from), Ok(to)) => (from, to),
        (Err(error), _) | (_, Err(error)) => {
            return (StatusCode::BAD_REQUEST, error).into_response();
        }
    };
    let filter = EventFilter {
        calendar: query.calendar.map(CalendarId::new),
        query: query.query,
    };
    let events = match state.calendar.list_events(from, to, &filter) {
        Ok(events) => events,
        Err(error) => return failed(&error),
    };
    let schedule_runs = if query.schedules {
        match state.schedules.list() {
            Ok(list) => {
                let schedules: Vec<_> = list.into_iter().map(|status| status.schedule).collect();
                schedule_runs(&schedules, from, to)
            }
            Err(error) => {
                tracing::error!(%error, "cannot read schedules for the calendar");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    Json(EventList {
        events,
        schedule_runs,
    })
    .into_response()
}

pub async fn event(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    respond(state.calendar.event(&id))
}

pub async fn create_event(
    State(state): State<AppState>,
    Json(draft): Json<EventDraft>,
) -> Response {
    match state.calendar.create(draft, Actor::User, true) {
        Ok(CreateOutcome::Created(change)) => (StatusCode::CREATED, Json(change)).into_response(),
        // 사용자 추가는 중복을 확인하지 않는다(force).
        Ok(CreateOutcome::Duplicates(_)) => StatusCode::CONFLICT.into_response(),
        Err(error) => failed(&error),
    }
}

pub async fn update_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<EventUpdateRequest>,
) -> Response {
    respond(
        state
            .calendar
            .update(&id, request.patch, request.scope, Actor::User),
    )
}

pub async fn delete_event(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Response {
    respond(state.calendar.delete(&id, query.scope, Actor::User))
}

pub async fn undo(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    respond(state.calendar.undo(&UndoId::new(id)))
}

pub async fn sync(State(state): State<AppState>) -> Response {
    Json(state.calendar.sync().await).into_response()
}

pub async fn settings(State(state): State<AppState>) -> Response {
    respond(
        state
            .calendar
            .settings()
            .map(|settings| CalendarSettingsView {
                settings,
                sync: state.calendar.sync_status(),
            }),
    )
}

pub async fn update_settings(
    State(state): State<AppState>,
    Json(settings): Json<CalendarSettings>,
) -> Response {
    respond(
        state
            .calendar
            .update_settings(settings)
            .map(|settings| CalendarSettingsView {
                settings,
                sync: state.calendar.sync_status(),
            }),
    )
}

pub async fn missed_reminders(State(state): State<AppState>) -> Response {
    respond(state.calendar.take_missed_reminders())
}

pub async fn snooze(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<SnoozeRequest>>,
) -> Response {
    let minutes = body
        .and_then(|Json(request)| request.minutes)
        .unwrap_or(DEFAULT_SNOOZE_MINUTES);
    respond(state.calendar.snooze(&ReminderId::new(id), minutes))
}

/// 연결하면 지금 동기화 상태를 보내고, 이후 일정 변경·동기화 상태·알림을 이어서 보낸다.
pub async fn socket(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .protocols([WS_PROTOCOL])
        .on_upgrade(move |socket| serve(socket, state))
}

async fn serve(mut socket: WebSocket, state: AppState) {
    let mut notices = state.calendar.subscribe();
    let hello = CalendarNotice::SyncStatus {
        status: state.calendar.sync_status(),
    };
    if send(&mut socket, &hello).await.is_err() {
        return;
    }
    loop {
        let notice = tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return,
            },
            notice = notices.recv() => match notice {
                Ok(notice) => notice,
                // 놓친 알림이 있으면 화면이 다시 읽게 한다.
                Err(RecvError::Lagged(_)) => CalendarNotice::EventsChanged,
                Err(RecvError::Closed) => return,
            },
        };
        if send(&mut socket, &notice).await.is_err() {
            return;
        }
    }
}

async fn send(socket: &mut WebSocket, notice: &CalendarNotice) -> Result<(), axum::Error> {
    let json = serde_json::to_string(notice).map_err(axum::Error::new)?;
    socket.send(Message::Text(json.into())).await
}
