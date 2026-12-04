//! 캘린더 포트. 앱 DB를 기준으로 일정을 저장하고, 원격 캘린더(Google)와 양방향으로 맞춘다.
//!
//! 반복 일정은 원본(RRULE) + 예외로 저장하고, 조회할 때 기간 안의 회차로 펼친다.
//! 회차는 `<원본 id>@<회차 원래 시작>` 형식의 ID로 도구와 UI에 노출한다.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    ids::{CalendarId, EventId, ReminderId, ScheduleId, SessionId, UndoId},
    session::StoreError,
};

/// 항상 있는 로컬 캘린더("Peter 로컬")의 ID.
pub const LOCAL_CALENDAR_ID: &str = "local";

/// 반복 회차 ID에서 원본 ID와 회차 시작을 가르는 글자.
pub const INSTANCE_SEPARATOR: char = '@';

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CalendarSource {
    Local,
    Google,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CalendarAccess {
    Owner,
    Writer,
    /// 공휴일, 구독, 공유받은 캘린더. 읽기 전용이다.
    Reader,
}

impl CalendarAccess {
    pub fn writable(self) -> bool {
        self != Self::Reader
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Calendar {
    pub id: CalendarId,
    pub source: CalendarSource,
    /// Google 캘린더 ID(`google`일 때).
    pub remote_id: Option<String>,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    pub access: CalendarAccess,
    /// 가져올지 여부(설정의 "가져올 캘린더"). 로컬 캘린더는 항상 참이다.
    pub enabled: bool,
    /// 캘린더 화면에 보일지.
    pub visible: bool,
    /// Google 계정의 기본 캘린더인지.
    pub primary: bool,
    /// 일정에 알림을 따로 정하지 않았을 때 쓰는 알림(분).
    pub default_reminders: Vec<u32>,
    /// Google 증분 동기화 토큰.
    #[serde(skip)]
    #[ts(skip)]
    pub sync_token: Option<String>,
}

impl Calendar {
    /// 처음 만드는 로컬 캘린더.
    pub fn local() -> Self {
        Self {
            id: CalendarId::new(LOCAL_CALENDAR_ID),
            source: CalendarSource::Local,
            remote_id: None,
            name: "Peter 로컬".into(),
            color: "#2563eb".into(),
            access: CalendarAccess::Owner,
            enabled: true,
            visible: true,
            primary: false,
            default_reminders: Vec::new(),
            sync_token: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EventStatus {
    Confirmed,
    /// 반복 일정의 회차 하나를 지운 표시(예외 일정에만 쓴다).
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EventCreator {
    User,
    Agent,
    /// Google에서 직접 만든 일정.
    Google,
}

/// 저장된 일정 하나(단일 일정, 반복 원본, 반복 예외).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Event {
    pub id: EventId,
    pub calendar_id: CalendarId,
    /// Google 일정 ID.
    pub remote_id: Option<String>,
    pub etag: Option<String>,
    /// Google 쪽 마지막 수정 시각(Unix 밀리초).
    #[ts(type = "number | null")]
    pub remote_updated: Option<u64>,
    pub title: String,
    pub location: String,
    pub notes: String,
    /// 시각 일정: RFC 3339 시각. 종일 일정: `YYYY-MM-DD`.
    pub start: String,
    /// 시각 일정: RFC 3339 시각. 종일 일정: 다음 날 `YYYY-MM-DD`(배타적).
    pub end: String,
    /// IANA 시간대. 반복 회차는 이 시간대의 벽시계 시각으로 펼친다.
    pub time_zone: String,
    pub all_day: bool,
    /// RRULE·EXDATE·RDATE 줄(반복 원본에만).
    pub recurrence: Vec<String>,
    /// 반복 중 한 회차만 바꾼 예외 일정이면 원본 ID.
    pub recurring_event_id: Option<EventId>,
    /// 예외 일정의 원래 회차 시작. 시각 일정은 UTC `YYYY-MM-DDTHH:MM:SSZ`, 종일 일정은 `YYYY-MM-DD`.
    pub original_start: Option<String>,
    pub status: EventStatus,
    /// 알림(분 전). 없으면 캘린더 기본값을 쓴다.
    pub reminders: Option<Vec<u32>>,
    /// Google에서 온 참석자(읽기 전용).
    pub attendees: Vec<String>,
    /// Google 캘린더에서 여는 주소.
    pub html_link: Option<String>,
    pub created_by: EventCreator,
    /// 에이전트가 만든 경우 출처 대화.
    pub origin_session_id: Option<SessionId>,
    /// 에이전트가 만든 근거(예: "메일 「예약 확인 안내」에서 추출").
    pub origin_note: Option<String>,
    #[ts(type = "number")]
    pub created_at: u64,
    #[ts(type = "number")]
    pub updated_at: u64,
    /// Google에 아직 반영하지 않은 로컬 변경.
    pub dirty: bool,
    /// 로컬에서 지웠지만 Google에 아직 반영하지 못함. 반영하면 행을 지운다.
    pub deleted: bool,
}

impl Event {
    pub fn is_recurring(&self) -> bool {
        !self.recurrence.is_empty()
    }
}

/// 기간 조회용 범위(Unix 밀리초, `[start, end)`).
/// 반복 원본은 반복이 끝나는 시각까지, 예외는 원래 회차 시각까지 포함한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventSpan {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AgentEditPolicy {
    /// 에이전트가 만든 일정만 수정·삭제할 수 있다.
    #[default]
    OwnOnly,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CalendarSettings {
    /// 에이전트가 새 일정을 넣을 캘린더. 없으면 Google 기본 캘린더, 그것도 없으면 로컬.
    pub default_calendar: Option<CalendarId>,
    /// 동기화 주기(분). 0이면 수동.
    pub sync_minutes: u32,
    pub agent_edit: AgentEditPolicy,
}

impl Default for CalendarSettings {
    fn default() -> Self {
        Self {
            default_calendar: None,
            sync_minutes: 5,
            agent_edit: AgentEditPolicy::OwnOnly,
        }
    }
}

/// 되돌리기 기록의 일정 하나. `before`가 없으면 작업이 만든 일정이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoEntry {
    pub event_id: EventId,
    pub before: Option<Event>,
}

/// 에이전트 작업 하나의 변경 전 상태.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoRecord {
    pub id: UndoId,
    pub session_id: Option<SessionId>,
    pub created_at: u64,
    pub entries: Vec<UndoEntry>,
}

/// 보냈거나(`fired`) 다시 알림으로 미룬 일정 알림.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Reminder {
    pub id: ReminderId,
    /// 알림 대상 일정 또는 반복 회차 ID.
    pub instance_id: String,
    pub calendar_id: CalendarId,
    pub title: String,
    pub location: String,
    pub start: String,
    pub all_day: bool,
    pub time_zone: String,
    /// 몇 분 전 알림인지. 다시 알림이면 0.
    pub minutes_before: u32,
    /// 알릴 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub fire_at: u64,
    pub fired: bool,
    /// 알릴 때 열린 웹이 있었는지. 없으면 다음 접속 때 "놓친 알림"으로 보여 준다.
    pub delivered: bool,
}

/// 캘린더 저장소. 호출 순서대로 반영된다.
pub trait CalendarStore: Send + Sync {
    fn list_calendars(&self) -> Result<Vec<Calendar>, StoreError>;
    /// 같은 ID가 있으면 덮어쓴다.
    fn save_calendar(&self, calendar: &Calendar) -> Result<(), StoreError>;
    /// 캘린더와 그 일정을 지운다.
    fn delete_calendar(&self, id: &CalendarId) -> Result<(), StoreError>;

    fn get_event(&self, id: &EventId) -> Result<Option<Event>, StoreError>;
    fn find_remote_event(
        &self,
        calendar: &CalendarId,
        remote_id: &str,
    ) -> Result<Option<Event>, StoreError>;
    /// 범위가 `[from_ms, to_ms)`와 겹치는 일정. 지운 표시(`deleted`)는 뺀다.
    fn events_between(&self, from_ms: i64, to_ms: i64) -> Result<Vec<Event>, StoreError>;
    /// 반복 원본의 예외 일정. 지운 표시는 뺀다.
    fn exceptions(&self, master: &EventId) -> Result<Vec<Event>, StoreError>;
    /// 캘린더의 모든 일정(지운 표시 포함).
    fn calendar_events(&self, calendar: &CalendarId) -> Result<Vec<Event>, StoreError>;
    /// Google에 반영할 일정(지운 표시 포함).
    fn dirty_events(&self, calendar: &CalendarId) -> Result<Vec<Event>, StoreError>;
    /// 같은 ID가 있으면 덮어쓴다.
    fn save_event(&self, event: &Event, span: EventSpan) -> Result<(), StoreError>;
    /// 행을 지운다. 없으면 아무 일도 하지 않는다.
    fn remove_event(&self, id: &EventId) -> Result<(), StoreError>;
    /// 충돌로 덮어쓴 쪽 내용을 일정 기록에 남긴다.
    fn log_overwritten(&self, event: &Event, reason: &str) -> Result<(), StoreError>;

    fn save_undo(&self, record: &UndoRecord) -> Result<(), StoreError>;
    fn get_undo(&self, id: &UndoId) -> Result<Option<UndoRecord>, StoreError>;
    fn delete_undo(&self, id: &UndoId) -> Result<(), StoreError>;

    fn load_settings(&self) -> Result<Option<CalendarSettings>, StoreError>;
    fn save_settings(&self, settings: &CalendarSettings) -> Result<(), StoreError>;

    /// 같은 회차·같은 알림 시각의 기록이 이미 있으면 넣지 않고 `false`.
    fn insert_reminder(&self, reminder: &Reminder) -> Result<bool, StoreError>;
    fn update_reminder(&self, reminder: &Reminder) -> Result<(), StoreError>;
    fn get_reminder(&self, id: &ReminderId) -> Result<Option<Reminder>, StoreError>;
    /// 아직 보내지 않았고 시각이 된 알림(다시 알림).
    fn due_reminders(&self, now: u64) -> Result<Vec<Reminder>, StoreError>;
    /// `since` 뒤에 보냈지만 열린 웹이 없어 전하지 못한 알림. 오래된 것부터.
    fn missed_reminders(&self, since: u64) -> Result<Vec<Reminder>, StoreError>;
}

/// 원격 캘린더 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCalendar {
    pub remote_id: String,
    pub name: String,
    pub color: String,
    pub access: CalendarAccess,
    pub primary: bool,
    /// 원격에서 화면에 켜 둔 캘린더인지. 처음 가져올 때 `enabled` 기본값으로 쓴다.
    pub selected: bool,
    pub default_reminders: Vec<u32>,
}

/// 원격 일정 하나. 필드 뜻은 [`Event`]와 같다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteEvent {
    pub remote_id: String,
    pub etag: Option<String>,
    /// 원격 마지막 수정 시각(Unix 밀리초).
    pub updated: u64,
    pub cancelled: bool,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub start: String,
    pub end: String,
    pub time_zone: String,
    pub all_day: bool,
    pub recurrence: Vec<String>,
    /// 반복 예외면 원본의 원격 ID.
    pub recurring_remote_id: Option<String>,
    pub original_start: Option<String>,
    pub reminders: Option<Vec<u32>>,
    pub attendees: Vec<String>,
    pub html_link: Option<String>,
}

/// 증분 동기화 결과.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteChanges {
    pub events: Vec<RemoteEvent>,
    pub sync_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoteError {
    /// 새로고침 토큰이 만료·취소됨. 다시 연결해야 한다.
    #[error("Google authorization expired or was revoked: {0}")]
    Unauthorized(String),
    /// 동기화 토큰 만료(410 Gone). 처음부터 다시 받아야 한다.
    #[error("the sync token expired")]
    SyncTokenExpired,
    /// `If-Match`가 맞지 않음(412). 원격이 그새 바뀌었다.
    #[error("the remote event changed")]
    Conflict,
    #[error("the remote event does not exist")]
    NotFound,
    /// 네트워크 오류. 다음 주기에 다시 시도한다.
    #[error("cannot reach Google: {0}")]
    Network(String),
    #[error("{0}")]
    Api(String),
}

/// 원격 캘린더(Google Calendar) 포트.
#[async_trait]
pub trait CalendarRemote: Send + Sync {
    async fn calendars(&self) -> Result<Vec<RemoteCalendar>, RemoteError>;
    /// 변경분을 모두(여러 쪽) 받는다. `sync_token`이 없으면 `time_min`부터 전체를 받는다.
    /// 반복 일정은 원본과 예외로 받는다.
    async fn changes(
        &self,
        calendar: &str,
        sync_token: Option<&str>,
        time_min: &str,
    ) -> Result<RemoteChanges, RemoteError>;
    async fn get_event(&self, calendar: &str, remote_id: &str) -> Result<RemoteEvent, RemoteError>;
    async fn insert_event(
        &self,
        calendar: &str,
        event: &RemoteEvent,
    ) -> Result<RemoteEvent, RemoteError>;
    /// 내용을 덮어쓴다. `etag`가 있으면 원격이 그대로일 때만 쓴다.
    async fn update_event(
        &self,
        calendar: &str,
        remote_id: &str,
        event: &RemoteEvent,
        etag: Option<&str>,
    ) -> Result<RemoteEvent, RemoteError>;
    async fn delete_event(
        &self,
        calendar: &str,
        remote_id: &str,
        etag: Option<&str>,
    ) -> Result<(), RemoteError>;
    /// 반복 원본의 한 회차를 가리키는 원격 ID.
    fn instance_id(&self, master_remote_id: &str, original_start: &str) -> String;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SyncState {
    /// Google 인증값이 없다. 로컬 캘린더로만 동작한다.
    NotConfigured,
    Idle,
    Syncing,
    /// 마지막 동기화가 실패했다(네트워크 등). 다음 주기에 다시 시도한다.
    Error,
    /// 새로고침 토큰이 만료·취소되어 동기화를 멈췄다.
    NeedsReconnect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SyncStatus {
    pub state: SyncState,
    /// 마지막으로 성공한 동기화 시각(Unix 밀리초).
    #[ts(type = "number | null")]
    pub last_synced_at: Option<u64>,
    pub message: Option<String>,
}

/// 펼친 일정 하나(단일 일정 또는 반복 회차). 도구 결과, REST, 대화 카드가 쓴다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EventView {
    /// 단일 일정이면 일정 ID, 반복 회차면 `<원본 id>@<회차 원래 시작>`.
    pub id: String,
    /// 이 회차를 담은 저장 일정(단일 일정, 원본, 예외).
    pub event_id: EventId,
    /// 반복 회차면 원본 ID.
    pub master_id: Option<EventId>,
    pub calendar_id: CalendarId,
    pub calendar_name: String,
    pub color: String,
    pub source: CalendarSource,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub start: String,
    pub end: String,
    pub time_zone: String,
    pub all_day: bool,
    /// 반복 원본의 규칙. 반복이 아니면 비어 있다.
    pub recurrence: Vec<String>,
    /// 실제로 울릴 알림(분 전).
    pub reminders: Vec<u32>,
    /// 알림이 캘린더 기본값인지.
    pub default_reminders: bool,
    pub created_by: EventCreator,
    pub origin_session_id: Option<SessionId>,
    pub origin_note: Option<String>,
    /// 출처 대화 제목. 출처 대화가 있는데 지워졌으면 없다.
    pub origin_title: Option<String>,
    /// 출처 대화가 지워졌는지("삭제된 대화").
    pub origin_deleted: bool,
    pub read_only: bool,
    /// Google 일정이고 로컬 변경이 모두 반영되었는지.
    pub synced: bool,
    pub html_link: Option<String>,
    pub attendees: Vec<String>,
    #[ts(type = "number")]
    pub created_at: u64,
    #[ts(type = "number")]
    pub updated_at: u64,
}

/// 캘린더에 겹쳐 보여 주는 예약 실행 회차(읽기 전용).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScheduleRun {
    pub schedule_id: ScheduleId,
    pub name: String,
    /// 실행 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub at: u64,
    /// 이미 실행한 회차인지.
    pub past: bool,
}

/// `/ws/calendar`로 보내는 알림.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum CalendarNotice {
    /// 일정이 바뀜. 화면은 보고 있는 기간을 다시 읽는다.
    EventsChanged,
    SyncStatus {
        status: SyncStatus,
    },
    Reminder {
        reminder: Reminder,
    },
}

/// 일정 추가 요청.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EventDraft {
    /// 생략하면 기본 캘린더.
    #[serde(default)]
    #[ts(optional)]
    pub calendar_id: Option<CalendarId>,
    pub title: String,
    /// 시각 일정: 시간대가 붙은 RFC 3339 시각. 종일 일정: `YYYY-MM-DD`.
    pub start: String,
    /// 생략하면 시각 일정은 1시간 뒤, 종일 일정은 다음 날. 종일 일정의 끝은 배타적이다.
    #[serde(default)]
    #[ts(optional)]
    pub end: Option<String>,
    #[serde(default)]
    pub all_day: bool,
    /// IANA 시간대. 생략하면 서버 시간대.
    #[serde(default)]
    #[ts(optional)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub notes: String,
    /// 알림(분 전). 생략하면 캘린더 기본값.
    #[serde(default)]
    #[ts(optional)]
    pub reminders: Option<Vec<u32>>,
    /// RRULE·EXDATE·RDATE 줄. `FREQ=`로 시작하면 RRULE로 본다.
    #[serde(default)]
    pub recurrence: Vec<String>,
    /// 에이전트가 만든 근거.
    #[serde(default)]
    #[ts(optional)]
    pub origin_note: Option<String>,
}

/// 일정 수정 요청. 없는 필드는 그대로 둔다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EventPatch {
    #[serde(default)]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub start: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub end: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub all_day: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub time_zone: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub location: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub notes: Option<String>,
    /// 빈 목록이면 알림 없음. 캘린더 기본값으로 되돌리려면 `use_default_reminders`.
    #[serde(default)]
    #[ts(optional)]
    pub reminders: Option<Vec<u32>>,
    #[serde(default)]
    #[ts(optional)]
    pub use_default_reminders: Option<bool>,
    /// 반복 규칙을 바꾼다(빈 목록이면 반복을 끈다). `this` 범위에서는 쓸 수 없다.
    #[serde(default)]
    #[ts(optional)]
    pub recurrence: Option<Vec<String>>,
}

/// 반복 일정을 고치거나 지울 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EditScope {
    /// 이 회차만(예외를 만든다).
    This,
    /// 이 회차와 이후 모든 회차(원본을 여기서 끊고 새 원본을 만든다).
    Following,
    /// 모든 회차(원본을 고친다).
    All,
}

/// 캘린더 표시·가져오기·색 변경.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CalendarUpdate {
    #[serde(default)]
    #[ts(optional)]
    pub enabled: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub visible: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub color: Option<String>,
}

/// 캘린더 목록 항목.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CalendarView {
    #[serde(flatten)]
    pub calendar: Calendar,
    pub read_only: bool,
    /// 에이전트가 새 일정을 넣는 캘린더인지.
    pub agent_default: bool,
}

/// 일정을 바꾼 결과. 지운 경우 `events`는 지우기 전 모습이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EventChange {
    pub events: Vec<EventView>,
    /// 에이전트 작업이면 되돌리기 작업 ID.
    pub undo_id: Option<UndoId>,
}

/// 캘린더 설정과 Google 연결 상태.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CalendarSettingsView {
    pub settings: CalendarSettings,
    pub sync: SyncStatus,
}

/// 기간 조회 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EventList {
    pub events: Vec<EventView>,
    /// 예약 실행 겹쳐 보기(요청했을 때만).
    pub schedule_runs: Vec<ScheduleRun>,
}
