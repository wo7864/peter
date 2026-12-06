//! 캘린더 유스케이스: 일정 CRUD, 반복 회차 펼치기, 권한 확인, 되돌리기, Google 동기화 루프, 알림 루프.
//!
//! 앱 DB(`CalendarStore`)가 기준이고, Google(`CalendarRemote`)은 연결했을 때만 양방향으로 맞춘다.
//! 바뀐 일정은 `dirty`로 표시해 두고 동기화 루프가 원격에 반영한다.

mod edit;
mod expand;
mod reminders;
mod schedules;
mod sync;
pub mod time;
mod undo;
mod view;

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use chrono_tz::Tz;
use domain::{
    calendar::{
        Calendar, CalendarNotice, CalendarRemote, CalendarSettings, CalendarSource, CalendarStore,
        CalendarUpdate, CalendarView, Event, EventSpan, EventView, LOCAL_CALENDAR_ID, Reminder,
        SyncState, SyncStatus,
    },
    ids::{CalendarId, SessionId},
    session::{SessionStore, StoreError},
};
use tokio::sync::{Notify, broadcast};

pub use edit::CreateOutcome;
pub use schedules::schedule_runs;
pub use time::current_time_line;

use self::time::{event_end, event_start, event_zone, parse_original_key};

#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    #[error(transparent)]
    Store(#[from] StoreError),
    /// 입력이 잘못됨(날짜 형식, 범위 누락 등).
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
    /// 읽기 전용 캘린더이거나 권한 설정상 바꿀 수 없음.
    #[error("{0}")]
    Forbidden(String),
}

type Result<T> = std::result::Result<T, CalendarError>;

/// 일정을 바꾸는 쪽.
#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    User,
    /// 에이전트. 출처 대화를 기록하고, 권한 설정을 따르며, 되돌리기 기록을 남긴다.
    Agent {
        session: Option<&'a SessionId>,
    },
}

/// 기간 조회 조건.
#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub calendar: Option<CalendarId>,
    /// 제목·장소·메모에 들어 있는 글자(대소문자 무시).
    pub query: Option<String>,
}

pub struct CalendarService {
    store: Arc<dyn CalendarStore>,
    sessions: Arc<dyn SessionStore>,
    remote: Option<Arc<dyn CalendarRemote>>,
    zone: Tz,
    notices: broadcast::Sender<CalendarNotice>,
    /// 보낸 비서 알림. Web Push처럼 열린 웹과 상관없이 알림을 전하는 쪽이 받는다.
    /// `notices`와 나눈 것은 `notices`의 수신자 수로 "놓친 알림"을 판단하기 때문이다.
    reminders: broadcast::Sender<Reminder>,
    status: Mutex<SyncStatus>,
    /// 동기화 루프를 깨운다("지금 동기화", 로컬 변경, 설정 변경).
    wake: Notify,
    /// 동기화를 한 번에 하나만 돌린다.
    syncing: tokio::sync::Mutex<()>,
    /// 캘린더별 증분 동기화 토큰 상태.
    tokens: Mutex<sync::TokenHealth>,
}

impl CalendarService {
    /// 로컬 캘린더가 없으면 만든다. `remote`가 없으면 동기화 없이 로컬 캘린더로만 동작한다.
    pub fn new(
        store: Arc<dyn CalendarStore>,
        sessions: Arc<dyn SessionStore>,
        remote: Option<Arc<dyn CalendarRemote>>,
        zone: Tz,
    ) -> Result<Self> {
        if !store
            .list_calendars()?
            .iter()
            .any(|calendar| calendar.id.as_str() == LOCAL_CALENDAR_ID)
        {
            store.save_calendar(&Calendar::local())?;
        }
        let state = if remote.is_some() {
            SyncState::Idle
        } else {
            SyncState::NotConfigured
        };
        Ok(Self {
            store,
            sessions,
            remote,
            zone,
            notices: broadcast::channel(64).0,
            reminders: broadcast::channel(64).0,
            status: Mutex::new(SyncStatus {
                state,
                last_synced_at: None,
                message: None,
            }),
            wake: Notify::new(),
            syncing: tokio::sync::Mutex::new(()),
            tokens: Mutex::new(sync::TokenHealth::default()),
        })
    }

    /// 사용자의 시간대(`AGENT_TIMEZONE`).
    pub fn zone(&self) -> Tz {
        self.zone
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CalendarNotice> {
        self.notices.subscribe()
    }

    /// 알림 시각이 되어 보낸 비서 알림(다시 알림 포함).
    pub fn subscribe_reminders(&self) -> broadcast::Receiver<Reminder> {
        self.reminders.subscribe()
    }

    pub fn sync_status(&self) -> SyncStatus {
        lock(&self.status).clone()
    }

    pub fn settings(&self) -> Result<CalendarSettings> {
        Ok(self.store.load_settings()?.unwrap_or_default())
    }

    pub fn update_settings(&self, settings: CalendarSettings) -> Result<CalendarSettings> {
        if let Some(id) = &settings.default_calendar {
            let calendar = self.calendar(id)?;
            if !calendar.access.writable() || !calendar.enabled {
                return Err(CalendarError::Invalid(format!(
                    "`{}` cannot be the default calendar: it is read-only or not imported",
                    calendar.name
                )));
            }
        }
        self.store.save_settings(&settings)?;
        // 주기가 바뀌었을 수 있으니 동기화 루프가 새 주기로 다시 기다리게 한다.
        self.wake.notify_one();
        Ok(settings)
    }

    pub fn calendars(&self) -> Result<Vec<CalendarView>> {
        let default = self.default_calendar()?.id;
        Ok(self
            .store
            .list_calendars()?
            .into_iter()
            .map(|calendar| CalendarView {
                read_only: !calendar.access.writable(),
                agent_default: calendar.id == default,
                calendar,
            })
            .collect())
    }

    /// 표시 여부·색은 바로 바꾸고, 가져오기를 끄면 그 캘린더의 일정을 지운다(켜면 다음 동기화에서 받는다).
    pub fn update_calendar(&self, id: &CalendarId, update: CalendarUpdate) -> Result<CalendarView> {
        let mut calendar = self.calendar(id)?;
        if let Some(color) = update.color {
            if !is_color(&color) {
                return Err(CalendarError::Invalid(format!(
                    "`{color}` is not a #rrggbb color"
                )));
            }
            calendar.color = color;
        }
        if let Some(visible) = update.visible {
            calendar.visible = visible;
        }
        if let Some(enabled) = update.enabled
            && enabled != calendar.enabled
        {
            if calendar.source == CalendarSource::Local {
                return Err(CalendarError::Invalid(
                    "the local calendar is always imported".into(),
                ));
            }
            calendar.enabled = enabled;
            if !enabled {
                for event in self.store.calendar_events(&calendar.id)? {
                    self.store.remove_event(&event.id)?;
                }
                calendar.sync_token = None;
            }
        }
        self.store.save_calendar(&calendar)?;
        self.changed();
        let default = self.default_calendar()?.id;
        Ok(CalendarView {
            read_only: !calendar.access.writable(),
            agent_default: calendar.id == default,
            calendar,
        })
    }

    /// 에이전트가 새 일정을 넣을 캘린더: 설정값, 없으면 Google 기본 캘린더, 그것도 없으면 로컬.
    pub fn default_calendar(&self) -> Result<Calendar> {
        let calendars = self.store.list_calendars()?;
        let usable = |calendar: &&Calendar| calendar.enabled && calendar.access.writable();
        let settings = self.settings()?;
        let chosen = settings
            .default_calendar
            .and_then(|id| calendars.iter().filter(usable).find(|c| c.id == id))
            .or_else(|| {
                calendars
                    .iter()
                    .filter(usable)
                    .find(|c| c.primary && c.source == CalendarSource::Google)
            })
            .or_else(|| {
                calendars
                    .iter()
                    .find(|c| c.id.as_str() == LOCAL_CALENDAR_ID)
            });
        chosen
            .cloned()
            .ok_or_else(|| CalendarError::NotFound("no calendar to write to".into()))
    }

    pub fn calendar(&self, id: &CalendarId) -> Result<Calendar> {
        self.store
            .list_calendars()?
            .into_iter()
            .find(|calendar| &calendar.id == id)
            .ok_or_else(|| CalendarError::NotFound(format!("calendar `{id}` not found")))
    }

    /// ID 또는 이름(대소문자 무시)으로 캘린더를 찾는다.
    pub fn find_calendar(&self, name_or_id: &str) -> Result<Calendar> {
        let wanted = name_or_id.trim();
        let calendars = self.store.list_calendars()?;
        calendars
            .iter()
            .find(|calendar| calendar.id.as_str() == wanted)
            .or_else(|| {
                calendars
                    .iter()
                    .find(|calendar| calendar.name.eq_ignore_ascii_case(wanted))
            })
            .or_else(|| {
                calendars
                    .iter()
                    .find(|calendar| calendar.remote_id.as_deref() == Some(wanted))
            })
            .cloned()
            .ok_or_else(|| {
                let names: Vec<&str> = calendars.iter().map(|c| c.name.as_str()).collect();
                CalendarError::NotFound(format!(
                    "no calendar named `{wanted}` (calendars: {})",
                    names.join(", ")
                ))
            })
    }

    fn calendar_map(&self) -> Result<HashMap<CalendarId, Calendar>> {
        Ok(self
            .store
            .list_calendars()?
            .into_iter()
            .map(|calendar| (calendar.id.clone(), calendar))
            .collect())
    }

    /// 기간 조회용 범위를 계산해 저장한다.
    fn save(&self, event: &Event) -> std::result::Result<(), StoreError> {
        self.store.save_event(event, self.span(event))
    }

    fn span(&self, event: &Event) -> EventSpan {
        let zone = event_zone(event, self.zone);
        let mut start = event_start(event, self.zone).map_or(0, |start| start.millis(zone));
        let mut end = if event.is_recurring() {
            expand::last_end_ms(event, self.zone).unwrap_or(i64::MAX)
        } else {
            event_end(event, self.zone).map_or(start, |end| end.millis(zone))
        };
        if let Some(original) = event
            .original_start
            .as_deref()
            .and_then(|key| parse_original_key(key, event.all_day, zone).ok())
        {
            let original = original.millis(zone);
            start = start.min(original);
            end = end.max(original.saturating_add(1));
        }
        EventSpan {
            start_ms: start,
            end_ms: end.max(start.saturating_add(1)),
        }
    }

    /// 화면에 일정이 바뀌었다고 알리고, 원격에 반영하도록 동기화 루프를 깨운다.
    fn changed(&self) {
        let _ = self.notices.send(CalendarNotice::EventsChanged);
        if self.remote.is_some() {
            self.wake.notify_one();
        }
    }

    fn set_status(&self, status: SyncStatus) {
        *lock(&self.status) = status.clone();
        let _ = self.notices.send(CalendarNotice::SyncStatus { status });
    }

    /// 펼친 일정 하나를 ID(일정 ID 또는 회차 ID)로 읽는다.
    pub fn event(&self, id: &str) -> Result<EventView> {
        self.view_by_id(id)
    }

    pub fn list_events(
        &self,
        from_ms: i64,
        to_ms: i64,
        filter: &EventFilter,
    ) -> Result<Vec<EventView>> {
        if to_ms <= from_ms {
            return Err(CalendarError::Invalid("`to` must be after `from`".into()));
        }
        self.list_between(from_ms, to_ms, filter)
    }
}

fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_millis() -> u64 {
    u64::try_from(time::now_ms()).unwrap_or_default()
}
