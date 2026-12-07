//! 캘린더 유스케이스 테스트: 메모리 SQLite와 가짜 원격 캘린더를 쓴다.

mod edit;
mod reminders;
mod sync;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use domain::{
    calendar::{
        CalendarRemote, EventDraft, EventView, RemoteCalendar, RemoteChanges, RemoteError,
        RemoteEvent,
    },
    ids::SessionId,
    session::{SessionMeta, SessionStore},
};
use store_sqlite::SqliteStore;

use super::{
    Actor, CalendarService, CreateOutcome, EventFilter, testing::SEOUL, time::parse_bound,
};

pub(super) fn service(remote: Option<Arc<FakeRemote>>) -> (Arc<SqliteStore>, CalendarService) {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let service = CalendarService::new(
        Arc::clone(&store) as _,
        Arc::clone(&store) as _,
        remote.map(|remote| remote as Arc<dyn CalendarRemote>),
        SEOUL,
    )
    .unwrap();
    (store, service)
}

pub(super) fn session(store: &SqliteStore, id: &str, title: &str) -> SessionId {
    let id = SessionId::new(id);
    store
        .create(&SessionMeta {
            id: id.clone(),
            created_at: 1,
            title: Some(title.into()),
            backend: "test".into(),
            model: "m".into(),
            work_dir: None,
            repo: None,
            branch: None,
        })
        .unwrap();
    id
}

pub(super) fn draft(title: &str, start: &str, end: &str) -> EventDraft {
    EventDraft {
        title: title.into(),
        start: start.into(),
        end: Some(end.into()),
        ..EventDraft::default()
    }
}

pub(super) fn created(outcome: CreateOutcome) -> (EventView, Option<domain::ids::UndoId>) {
    match outcome {
        CreateOutcome::Created(change) => {
            (change.events.into_iter().next().unwrap(), change.undo_id)
        }
        CreateOutcome::Duplicates(found) => panic!("unexpected duplicates: {found:?}"),
    }
}

pub(super) fn create(service: &CalendarService, draft: EventDraft, actor: Actor<'_>) -> EventView {
    created(service.create(draft, actor, false).unwrap()).0
}

/// 기간 안 일정의 (시작, 제목).
pub(super) fn listed(service: &CalendarService, from: &str, to: &str) -> Vec<(String, String)> {
    service
        .list_events(
            parse_bound(from, SEOUL, false).unwrap(),
            parse_bound(to, SEOUL, false).unwrap(),
            &EventFilter::default(),
        )
        .unwrap()
        .into_iter()
        .map(|view| (view.start, view.title))
        .collect()
}

/// 원격 일정 하나와 바뀐 순번.
#[derive(Clone)]
struct Stored {
    calendar: String,
    event: RemoteEvent,
    seq: u64,
}

#[derive(Default)]
pub(super) struct FakeState {
    pub calendars: Vec<RemoteCalendar>,
    events: HashMap<String, Stored>,
    seq: u64,
    next_id: u64,
    /// 다음 증분 요청에 410을 돌려준다.
    pub expire_token: bool,
    /// 이 캘린더는 증분 요청에 늘 410을 돌려준다(공휴일 캘린더처럼).
    pub never_incremental: Vec<String>,
    pub unauthorized: bool,
    pub calls: Vec<String>,
}

/// 메모리 원격 캘린더. 동기화 토큰은 마지막으로 본 변경 순번이다.
#[derive(Default)]
pub(super) struct FakeRemote {
    pub state: Mutex<FakeState>,
}

impl FakeRemote {
    pub fn with_calendars(calendars: Vec<RemoteCalendar>) -> Arc<Self> {
        let remote = Self::default();
        remote.state.lock().unwrap().calendars = calendars;
        Arc::new(remote)
    }

    /// Google에서 직접 넣거나 고친 일정.
    pub fn put(&self, calendar: &str, mut event: RemoteEvent) -> RemoteEvent {
        let mut state = self.state.lock().unwrap();
        state.seq += 1;
        event.etag = Some(format!("etag-{}", state.seq));
        let seq = state.seq;
        state.events.insert(
            event.remote_id.clone(),
            Stored {
                calendar: calendar.into(),
                event: event.clone(),
                seq,
            },
        );
        event
    }

    /// 증분 동기화에 보이지 않게(순번을 올리지 않고) 원격을 바꾼다. 보내는 사이의 변경을 흉내 낸다.
    pub fn put_unseen(&self, mut event: RemoteEvent) {
        let mut state = self.state.lock().unwrap();
        let stored = state.events.get_mut(&event.remote_id).unwrap();
        event.etag = Some(format!(
            "{}-unseen",
            stored.event.etag.clone().unwrap_or_default()
        ));
        stored.event = event;
    }

    pub fn get(&self, id: &str) -> Option<RemoteEvent> {
        self.state
            .lock()
            .unwrap()
            .events
            .get(id)
            .map(|stored| stored.event.clone())
    }

    pub fn live(&self) -> Vec<RemoteEvent> {
        let state = self.state.lock().unwrap();
        let mut events: Vec<RemoteEvent> = state
            .events
            .values()
            .filter(|stored| !stored.event.cancelled)
            .map(|stored| stored.event.clone())
            .collect();
        events.sort_by(|a, b| a.remote_id.cmp(&b.remote_id));
        events
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }

    fn check(&self) -> Result<(), RemoteError> {
        if self.state.lock().unwrap().unauthorized {
            Err(RemoteError::Unauthorized("invalid_grant".into()))
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl CalendarRemote for FakeRemote {
    async fn calendars(&self) -> Result<Vec<RemoteCalendar>, RemoteError> {
        self.check()?;
        Ok(self.state.lock().unwrap().calendars.clone())
    }

    async fn changes(
        &self,
        calendar: &str,
        sync_token: Option<&str>,
        _time_min: &str,
    ) -> Result<RemoteChanges, RemoteError> {
        self.check()?;
        let mut state = self.state.lock().unwrap();
        state
            .calls
            .push(format!("changes {}", sync_token.unwrap_or("full")));
        if sync_token.is_some() && state.never_incremental.iter().any(|id| id == calendar) {
            return Err(RemoteError::SyncTokenExpired);
        }
        if sync_token.is_some() && state.expire_token {
            state.expire_token = false;
            return Err(RemoteError::SyncTokenExpired);
        }
        let since: u64 = sync_token.and_then(|token| token.parse().ok()).unwrap_or(0);
        let mut events: Vec<RemoteEvent> = state
            .events
            .values()
            .filter(|stored| stored.calendar == calendar && stored.seq > since)
            .filter(|stored| {
                // 전체 받기에도 취소된 반복 회차는 온다(showDeleted=true).
                sync_token.is_some()
                    || !stored.event.cancelled
                    || stored.event.recurring_remote_id.is_some()
            })
            .map(|stored| stored.event.clone())
            .collect();
        events.sort_by(|a, b| a.remote_id.cmp(&b.remote_id));
        Ok(RemoteChanges {
            events,
            sync_token: Some(state.seq.to_string()),
        })
    }

    async fn get_event(
        &self,
        _calendar: &str,
        remote_id: &str,
    ) -> Result<RemoteEvent, RemoteError> {
        self.get(remote_id).ok_or(RemoteError::NotFound)
    }

    async fn insert_event(
        &self,
        calendar: &str,
        event: &RemoteEvent,
    ) -> Result<RemoteEvent, RemoteError> {
        self.check()?;
        let id = {
            let mut state = self.state.lock().unwrap();
            state.next_id += 1;
            state.calls.push(format!("insert {}", event.title));
            format!("r{}", state.next_id)
        };
        let mut stored = event.clone();
        stored.remote_id = id;
        stored.updated = event.updated;
        Ok(self.put(calendar, stored))
    }

    async fn update_event(
        &self,
        calendar: &str,
        remote_id: &str,
        event: &RemoteEvent,
        etag: Option<&str>,
    ) -> Result<RemoteEvent, RemoteError> {
        self.check()?;
        let current = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(format!("update {remote_id}"));
            state.events.get(remote_id).cloned()
        };
        let mut stored = event.clone();
        stored.remote_id = remote_id.into();
        match current {
            Some(current) => {
                if etag.is_some() && current.event.etag.as_deref() != etag {
                    return Err(RemoteError::Conflict);
                }
                stored.recurring_remote_id = current.event.recurring_remote_id.clone();
            }
            None => {
                // 아직 바꾼 적 없는 반복 회차: `<원본>_<원래 시작>`.
                let (master, _) = remote_id.split_once('_').ok_or(RemoteError::NotFound)?;
                stored.recurring_remote_id = Some(master.into());
            }
        }
        Ok(self.put(calendar, stored))
    }

    async fn delete_event(
        &self,
        calendar: &str,
        remote_id: &str,
        etag: Option<&str>,
    ) -> Result<(), RemoteError> {
        self.check()?;
        let current = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(format!("delete {remote_id}"));
            state.events.get(remote_id).cloned()
        };
        let mut event = match current {
            Some(current) => {
                if etag.is_some() && current.event.etag.as_deref() != etag {
                    return Err(RemoteError::Conflict);
                }
                current.event
            }
            None => {
                let (master, key) = remote_id.split_once('_').ok_or(RemoteError::NotFound)?;
                RemoteEvent {
                    remote_id: remote_id.into(),
                    recurring_remote_id: Some(master.into()),
                    original_start: Some(key.into()),
                    ..RemoteEvent::default()
                }
            }
        };
        event.cancelled = true;
        self.put(calendar, event);
        Ok(())
    }

    fn instance_id(&self, master_remote_id: &str, original_start: &str) -> String {
        format!("{master_remote_id}_{original_start}")
    }
}
