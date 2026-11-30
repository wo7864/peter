//! 예약 실행 포트. 방치형 게임의 보상 수령처럼 같은 지시를 일정 간격으로,
//! 아침 메일 정리처럼 매일 같은 시각에 에이전트에게 맡긴다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    ids::{ScheduleId, SessionId},
    session::StoreError,
};

/// 하루의 분 수. `daily_at`은 `0..MINUTES_PER_DAY`다.
pub const MINUTES_PER_DAY: u16 = 24 * 60;

/// 일정 간격(또는 매일 정한 시각)마다 새 세션을 만들어 `prompt`를 보내는 예약.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Schedule {
    pub id: ScheduleId,
    pub name: String,
    /// 실행할 때 새 세션에 보내는 사용자 메시지.
    pub prompt: String,
    /// 실행 간격(분). `daily_at`이 있으면 쓰지 않는다.
    pub interval_minutes: u32,
    /// 매일 실행할 서버 로컬 시각(자정부터 분, 예: 9시 = 540). 있으면 간격 대신 이 시각에 실행한다.
    #[ts(type = "number | null")]
    pub daily_at: Option<u16>,
    pub enabled: bool,
    /// 생성 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub created_at: u64,
    /// 다음 실행 예정 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub next_run_at: u64,
    /// 마지막 실행 시각(Unix 밀리초). 실행한 적이 없으면 없다.
    #[ts(type = "number | null")]
    pub last_run_at: Option<u64>,
    /// 마지막 실행이 만든 세션.
    pub last_session_id: Option<SessionId>,
}

/// 예약 저장소.
pub trait ScheduleStore: Send + Sync {
    /// 만든 순서대로.
    fn list_schedules(&self) -> Result<Vec<Schedule>, StoreError>;
    fn get_schedule(&self, id: &ScheduleId) -> Result<Option<Schedule>, StoreError>;
    /// 같은 ID가 있으면 덮어쓴다.
    fn save_schedule(&self, schedule: &Schedule) -> Result<(), StoreError>;
    /// 없는 예약이면 `false`.
    fn delete_schedule(&self, id: &ScheduleId) -> Result<bool, StoreError>;
}

/// 새 예약 요청.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScheduleDraft {
    pub name: String,
    pub prompt: String,
    pub interval_minutes: u32,
    #[serde(default)]
    #[ts(optional, type = "number | null")]
    pub daily_at: Option<u16>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

/// 예약 수정 요청. 없는 필드는 그대로 둔다.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScheduleUpdate {
    #[ts(optional)]
    pub name: Option<String>,
    #[ts(optional)]
    pub prompt: Option<String>,
    #[ts(optional)]
    pub interval_minutes: Option<u32>,
    /// 필드가 없으면 그대로, `null`이면 간격 실행으로 되돌리고, 숫자면 매일 그 시각으로 바꾼다.
    #[serde(default, deserialize_with = "present")]
    #[ts(optional, type = "number | null")]
    pub daily_at: Option<Option<u16>>,
    #[ts(optional)]
    pub enabled: Option<bool>,
}

/// 필드가 있으면 `null`이어도 `Some`으로 읽는다. 없는 필드는 `#[serde(default)]`가 `None`으로 둔다.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}
