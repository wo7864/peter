//! 예약 실행 포트. 방치형 게임의 보상 수령처럼 같은 지시를 일정 간격으로 에이전트에게 맡긴다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    ids::{ScheduleId, SessionId},
    session::StoreError,
};

/// 일정 간격으로 새 세션을 만들어 `prompt`를 보내는 예약.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Schedule {
    pub id: ScheduleId,
    pub name: String,
    /// 실행할 때 새 세션에 보내는 사용자 메시지.
    pub prompt: String,
    /// 실행 간격(분).
    pub interval_minutes: u32,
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
    #[ts(optional)]
    pub enabled: Option<bool>,
}
