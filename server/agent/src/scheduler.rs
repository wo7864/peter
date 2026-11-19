//! 예약 실행: 때가 된 예약마다 새 세션을 만들어 지시문을 보낸다.
//! 방치형 게임처럼 몇 시간마다 들어가 보상을 받는 작업을 에이전트에게 맡기는 데 쓴다.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use domain::{
    ids::ScheduleId,
    schedule::{Schedule, ScheduleDraft, ScheduleStore, ScheduleUpdate},
    session::StoreError,
};

use crate::session::{SessionManager, now_millis};

/// 예약 목록에 붙이는 실행 상태.
#[derive(Debug, Clone)]
pub struct ScheduleStatus {
    pub schedule: Schedule,
    /// 마지막 실행 세션이 아직 턴을 진행 중인지.
    pub running: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ScheduleError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("schedule not found")]
    NotFound,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("the previous run is still in progress")]
    Busy,
}

pub struct Scheduler {
    sessions: Arc<SessionManager>,
    store: Arc<dyn ScheduleStore>,
    /// 읽고-고쳐-쓰는 동안 주기 실행과 API 요청이 겹치지 않게 한다.
    gate: Mutex<()>,
}

impl Scheduler {
    pub fn new(sessions: Arc<SessionManager>, store: Arc<dyn ScheduleStore>) -> Self {
        Self {
            sessions,
            store,
            gate: Mutex::new(()),
        }
    }

    pub fn list(&self) -> Result<Vec<ScheduleStatus>, ScheduleError> {
        Ok(self
            .store
            .list_schedules()?
            .into_iter()
            .map(|schedule| self.status(schedule))
            .collect())
    }

    /// 첫 실행은 한 간격 뒤다. 바로 돌리려면 `run_now`를 쓴다.
    pub fn create(&self, draft: ScheduleDraft) -> Result<ScheduleStatus, ScheduleError> {
        let name = validate_text(&draft.name, "name must not be empty")?;
        let prompt = validate_text(&draft.prompt, "prompt must not be empty")?;
        validate_interval(draft.interval_minutes)?;
        let now = now_millis();
        let schedule = Schedule {
            id: ScheduleId::new(uuid::Uuid::new_v4().to_string()),
            name,
            prompt,
            interval_minutes: draft.interval_minutes,
            enabled: draft.enabled,
            created_at: now,
            next_run_at: after(now, draft.interval_minutes),
            last_run_at: None,
            last_session_id: None,
        };
        let _gate = lock(&self.gate);
        self.store.save_schedule(&schedule)?;
        Ok(self.status(schedule))
    }

    /// 간격을 바꾸면 다음 실행을 마지막 실행(없으면 지금)부터 새 간격 뒤로 다시 잡는다.
    pub fn update(
        &self,
        id: &ScheduleId,
        update: ScheduleUpdate,
    ) -> Result<ScheduleStatus, ScheduleError> {
        let _gate = lock(&self.gate);
        let mut schedule = self
            .store
            .get_schedule(id)?
            .ok_or(ScheduleError::NotFound)?;
        if let Some(name) = update.name {
            schedule.name = validate_text(&name, "name must not be empty")?;
        }
        if let Some(prompt) = update.prompt {
            schedule.prompt = validate_text(&prompt, "prompt must not be empty")?;
        }
        if let Some(minutes) = update.interval_minutes {
            validate_interval(minutes)?;
            if minutes != schedule.interval_minutes {
                schedule.interval_minutes = minutes;
                schedule.next_run_at =
                    after(schedule.last_run_at.unwrap_or_else(now_millis), minutes);
            }
        }
        if let Some(enabled) = update.enabled {
            schedule.enabled = enabled;
        }
        self.store.save_schedule(&schedule)?;
        Ok(self.status(schedule))
    }

    /// 예약만 지운다. 이미 만든 세션은 남는다.
    pub fn delete(&self, id: &ScheduleId) -> Result<(), ScheduleError> {
        let _gate = lock(&self.gate);
        if self.store.delete_schedule(id)? {
            Ok(())
        } else {
            Err(ScheduleError::NotFound)
        }
    }

    /// 꺼져 있어도 지금 실행한다. 다음 실행은 지금부터 한 간격 뒤다.
    pub fn run_now(&self, id: &ScheduleId) -> Result<ScheduleStatus, ScheduleError> {
        let _gate = lock(&self.gate);
        let schedule = self
            .store
            .get_schedule(id)?
            .ok_or(ScheduleError::NotFound)?;
        if self.is_busy(&schedule) {
            return Err(ScheduleError::Busy);
        }
        let schedule = self.start(schedule, now_millis())?;
        Ok(self.status(schedule))
    }

    /// 켜져 있고 때가 된 예약을 실행한다. 지난 실행이 아직 진행 중이면 다음 확인 때로 미룬다.
    /// 서버가 꺼져 있어 여러 번을 놓쳤어도 한 번만 실행한다.
    pub fn tick(&self) {
        let _gate = lock(&self.gate);
        let schedules = match self.store.list_schedules() {
            Ok(schedules) => schedules,
            Err(error) => {
                tracing::error!(%error, "failed to read schedules");
                return;
            }
        };
        let now = now_millis();
        for schedule in schedules {
            if !schedule.enabled || schedule.next_run_at > now || self.is_busy(&schedule) {
                continue;
            }
            let (id, name) = (schedule.id.clone(), schedule.name.clone());
            match self.start(schedule, now) {
                Ok(schedule) => tracing::info!(
                    schedule = %id,
                    %name,
                    session = ?schedule.last_session_id.as_ref().map(ToString::to_string),
                    "scheduled run started"
                ),
                Err(error) => {
                    tracing::error!(%error, schedule = %id, %name, "scheduled run failed")
                }
            }
        }
    }

    /// `period`마다 `tick`을 부른다. 끝나지 않는다.
    pub async fn run(self: Arc<Self>, period: Duration) {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            self.tick();
        }
    }

    fn start(&self, mut schedule: Schedule, now: u64) -> Result<Schedule, ScheduleError> {
        let session = self.sessions.create()?;
        session.send(schedule.prompt.clone());
        schedule.last_run_at = Some(now);
        schedule.last_session_id = Some(session.id().clone());
        schedule.next_run_at = after(now, schedule.interval_minutes);
        self.store.save_schedule(&schedule)?;
        Ok(schedule)
    }

    fn is_busy(&self, schedule: &Schedule) -> bool {
        schedule
            .last_session_id
            .as_ref()
            .is_some_and(|id| self.sessions.is_running(id))
    }

    fn status(&self, schedule: Schedule) -> ScheduleStatus {
        ScheduleStatus {
            running: self.is_busy(&schedule),
            schedule,
        }
    }
}

fn validate_text(text: &str, message: &'static str) -> Result<String, ScheduleError> {
    let text = text.trim();
    if text.is_empty() {
        Err(ScheduleError::Invalid(message))
    } else {
        Ok(text.to_owned())
    }
}

fn validate_interval(minutes: u32) -> Result<(), ScheduleError> {
    if minutes == 0 {
        Err(ScheduleError::Invalid(
            "interval_minutes must be at least 1",
        ))
    } else {
        Ok(())
    }
}

fn after(start: u64, minutes: u32) -> u64 {
    start.saturating_add(u64::from(minutes) * 60_000)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
