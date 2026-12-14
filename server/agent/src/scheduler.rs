//! 예약 실행: 때가 된 예약마다 새 세션을 만들어 지시문을 보낸다.
//! 방치형 게임처럼 몇 시간마다 들어가 보상을 받는 작업이나, 매일 아침 메일 정리처럼
//! 정해진 시각에 하는 작업을 에이전트에게 맡기는 데 쓴다.

use domain::sys::lock;
use domain::sys::now_millis;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use chrono::{Local, NaiveTime, TimeZone};
use domain::{
    game::is_inflation_rpg_work,
    ids::ScheduleId,
    schedule::{MINUTES_PER_DAY, Schedule, ScheduleDraft, ScheduleStore, ScheduleUpdate},
    session::StoreError,
};

use crate::{
    conversation::{ConversationOptions, TraceTags, TurnOptions},
    session::SessionManager,
};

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

/// 예약 실행 직전 사전 조건 확인(예: 안드로이드 기기 연결 여부).
/// `Some(reason)`을 돌려주면 세션을 띄우지 않고 이번 주기를 건너뛴다.
#[async_trait::async_trait]
pub trait SchedulePreflight: Send + Sync {
    async fn skip_reason(&self, schedule: &Schedule) -> Option<String>;
}

pub struct Scheduler {
    sessions: Arc<SessionManager>,
    store: Arc<dyn ScheduleStore>,
    /// 읽고-고쳐-쓰는 동안 주기 실행과 API 요청이 겹치지 않게 한다.
    gate: Mutex<()>,
    /// 드레인(안전 종료) 중에는 새 예약 실행을 시작하지 않는다.
    draining: AtomicBool,
    /// 선택적 실행 전 사전 검사.
    preflight: Option<Arc<dyn SchedulePreflight>>,
}

impl Scheduler {
    pub fn new(sessions: Arc<SessionManager>, store: Arc<dyn ScheduleStore>) -> Self {
        Self {
            sessions,
            store,
            gate: Mutex::new(()),
            draining: AtomicBool::new(false),
            preflight: None,
        }
    }

    pub fn with_preflight(mut self, preflight: Arc<dyn SchedulePreflight>) -> Self {
        self.preflight = Some(preflight);
        self
    }

    pub fn set_draining(&self, draining: bool) {
        self.draining.store(draining, Ordering::SeqCst);
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }

    pub fn list(&self) -> Result<Vec<ScheduleStatus>, ScheduleError> {
        Ok(self
            .store
            .list_schedules()?
            .into_iter()
            .map(|schedule| self.status(schedule))
            .collect())
    }

    /// 첫 실행은 한 간격 뒤(매일 예약이면 다음 그 시각)다. 바로 돌리려면 `run_now`를 쓴다.
    pub fn create(&self, draft: ScheduleDraft) -> Result<ScheduleStatus, ScheduleError> {
        let name = validate_text(&draft.name, "name must not be empty")?;
        let prompt = validate_text(&draft.prompt, "prompt must not be empty")?;
        validate_interval(draft.interval_minutes)?;
        validate_daily(draft.daily_at)?;
        let now = now_millis();
        let schedule = Schedule {
            id: ScheduleId::new(uuid::Uuid::new_v4().to_string()),
            name,
            prompt,
            interval_minutes: draft.interval_minutes,
            daily_at: draft.daily_at,
            enabled: draft.enabled,
            created_at: now,
            next_run_at: next_run(draft.interval_minutes, draft.daily_at, now),
            last_run_at: None,
            last_session_id: None,
        };
        let _gate = lock(&self.gate);
        self.store.save_schedule(&schedule)?;
        Ok(self.status(schedule))
    }

    /// 간격을 바꾸면 다음 실행을 마지막 실행(없으면 지금)부터 새 간격 뒤로 다시 잡는다.
    /// 매일 시각을 바꾸면 지금 이후 그 시각으로, 매일 시각을 지우면 간격 기준으로 다시 잡는다.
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
        let mut reschedule = false;
        if let Some(minutes) = update.interval_minutes {
            validate_interval(minutes)?;
            if minutes != schedule.interval_minutes {
                schedule.interval_minutes = minutes;
                reschedule |= schedule.daily_at.is_none();
            }
        }
        if let Some(daily_at) = update.daily_at {
            validate_daily(daily_at)?;
            if daily_at != schedule.daily_at {
                schedule.daily_at = daily_at;
                reschedule = true;
            }
        }
        if reschedule {
            let from = match schedule.daily_at {
                Some(_) => now_millis(),
                None => schedule.last_run_at.unwrap_or_else(now_millis),
            };
            schedule.next_run_at = next_run(schedule.interval_minutes, schedule.daily_at, from);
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

    /// 진행 중인 실행을 멈추고 `note`를 앞에 붙인 지시문으로 지금 다시 실행한다.
    /// 게임존의 "지금 판 버리고 새로 시작"이 쓴다. 다음 실행 시각은 `run_now`와 같다.
    pub fn restart(&self, id: &ScheduleId, note: &str) -> Result<ScheduleStatus, ScheduleError> {
        let _gate = lock(&self.gate);
        let schedule = self
            .store
            .get_schedule(id)?
            .ok_or(ScheduleError::NotFound)?;
        if let Some(last) = schedule.last_session_id.as_ref()
            && let Some(session) = self.sessions.get(last)
        {
            session.cancel();
        }
        let prompt = format!("{}\n\n{}", note.trim(), schedule.prompt);
        let schedule = self.start_with(schedule, now_millis(), prompt)?;
        Ok(self.status(schedule))
    }

    /// 꺼져 있어도 지금 실행한다. 다음 실행은 지금부터 한 간격 뒤(매일 예약이면 다음 그 시각)다.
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
        if self.is_draining() {
            return;
        }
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

    /// 비동기 사전 검사(`preflight`)를 포함한 주기 실행.
    pub async fn tick_async(&self) {
        if self.is_draining() {
            return;
        }
        let now = now_millis();
        let due: Vec<Schedule> = {
            let _gate = lock(&self.gate);
            let schedules = match self.store.list_schedules() {
                Ok(schedules) => schedules,
                Err(error) => {
                    tracing::error!(%error, "failed to read schedules");
                    return;
                }
            };
            schedules
                .into_iter()
                .filter(|s| s.enabled && s.next_run_at <= now && !self.is_busy(s))
                .collect()
        };
        for schedule in due {
            if self.is_draining() {
                return;
            }
            let (id, name) = (schedule.id.clone(), schedule.name.clone());
            let mut skip = self.sessions.unavailable_reason();
            if skip.is_none()
                && let Some(preflight) = &self.preflight
            {
                skip = preflight.skip_reason(&schedule).await;
            }
            if let Some(reason) = skip {
                tracing::info!(
                    schedule = %id,
                    %name,
                    %reason,
                    "scheduled run skipped by preflight"
                );
                let _gate = lock(&self.gate);
                if let Ok(Some(mut latest)) = self.store.get_schedule(&id)
                    && latest.enabled
                    && latest.next_run_at <= now
                {
                    latest.next_run_at = next_run(latest.interval_minutes, latest.daily_at, now);
                    if let Err(error) = self.store.save_schedule(&latest) {
                        tracing::error!(%error, schedule = %id, "failed to advance skipped schedule");
                    }
                }
                continue;
            }
            let _gate = lock(&self.gate);
            let Ok(Some(latest)) = self.store.get_schedule(&id) else {
                continue;
            };
            if !latest.enabled || latest.next_run_at > now || self.is_busy(&latest) {
                continue;
            }
            match self.start(latest, now) {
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

    /// `period`마다 `tick_async`를 부른다. 끝나지 않는다.
    pub async fn run(self: Arc<Self>, period: Duration) {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            self.tick_async().await;
        }
    }

    fn start(&self, schedule: Schedule, now: u64) -> Result<Schedule, ScheduleError> {
        let prompt = schedule.prompt.clone();
        self.start_with(schedule, now, prompt)
    }

    fn start_with(
        &self,
        mut schedule: Schedule,
        now: u64,
        prompt: String,
    ) -> Result<Schedule, ScheduleError> {
        // Inflation RPG 예약은 게임존 세션(Gemini)으로만 돌린다.
        let session = if is_inflation_rpg_work(&format!("{}\n{}", schedule.name, schedule.prompt)) {
            self.sessions.create_game()?
        } else {
            self.sessions.create(ConversationOptions::default())?
        };
        let shown = prompt.clone();
        session.send_with_options(
            shown,
            prompt,
            None,
            Vec::new(),
            TurnOptions {
                trace: TraceTags::role("scheduled"),
                ..TurnOptions::default()
            },
        );
        schedule.last_run_at = Some(now);
        schedule.last_session_id = Some(session.id().clone());
        schedule.next_run_at = next_run(schedule.interval_minutes, schedule.daily_at, now);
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

fn validate_daily(daily_at: Option<u16>) -> Result<(), ScheduleError> {
    if daily_at.is_some_and(|minute| minute >= MINUTES_PER_DAY) {
        Err(ScheduleError::Invalid(
            "daily_at must be between 0 and 1439",
        ))
    } else {
        Ok(())
    }
}

/// `from` 다음 실행 시각. 매일 예약은 서버 로컬 시각 기준이다.
fn next_run(interval_minutes: u32, daily_at: Option<u16>, from: u64) -> u64 {
    match daily_at {
        Some(minute) => next_daily(&Local, from, minute),
        None => after(from, interval_minutes),
    }
}

/// `from`보다 뒤인 첫 `minute`(자정부터 분) 시각. 서머타임으로 그 시각이 없는 날은 건너뛴다.
fn next_daily<Tz: TimeZone>(zone: &Tz, from: u64, minute: u16) -> u64 {
    let fallback = after(from, u32::from(MINUTES_PER_DAY));
    let Some(time) = NaiveTime::from_hms_opt(u32::from(minute / 60), u32::from(minute % 60), 0)
    else {
        return fallback;
    };
    let Some(mut date) = i64::try_from(from)
        .ok()
        .and_then(|millis| zone.timestamp_millis_opt(millis).single())
        .map(|start| start.date_naive())
    else {
        return fallback;
    };
    for _ in 0..3 {
        let at = zone
            .from_local_datetime(&date.and_time(time))
            .earliest()
            .and_then(|at| u64::try_from(at.timestamp_millis()).ok());
        if let Some(at) = at.filter(|&at| at > from) {
            return at;
        }
        let Some(next) = date.succ_opt() else {
            break;
        };
        date = next;
    }
    fallback
}

fn after(start: u64, minutes: u32) -> u64 {
    start.saturating_add(u64::from(minutes) * 60_000)
}

#[cfg(test)]
mod tests;
