//! 비서 알림. 1분마다 알림 시각이 된 일정(반복 일정은 회차별)을 찾아 `/ws/calendar`로 보낸다.
//! 보낸 알림은 기록해 다시 보내지 않고, 열린 웹이 없어 전하지 못한 알림은 "놓친 알림"으로 남긴다.

use std::{sync::Arc, time::Duration};

use domain::{
    calendar::{CalendarNotice, Reminder},
    ids::ReminderId,
};

use super::{
    CalendarError, CalendarService, EventFilter, Result, new_id, now_millis,
    time::{now_ms, parse_stored},
};

/// 이만큼 지난 알림까지는 늦게라도 보낸다(확인 주기, 짧은 서버 재시작).
const LOOKBACK_MS: i64 = 10 * 60_000;
/// 알림을 찾을 때 내다보는 기간. Google 알림의 최대값(4주)과 같다.
const LEAD_MS: i64 = 28 * 24 * 60 * 60_000;
/// 놓친 알림으로 보여 주는 기간.
const MISSED_WINDOW_MS: u64 = 24 * 60 * 60_000;
const MAX_SNOOZE_MINUTES: u32 = 24 * 60;

impl CalendarService {
    /// `period`마다 알림을 확인한다. 끝나지 않는다.
    pub async fn run_reminders(self: Arc<Self>, period: Duration) {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            self.tick_reminders(now_ms());
        }
    }

    /// 시각이 된 알림을 보내고 보낸 것을 돌려준다.
    pub fn tick_reminders(&self, now: i64) -> Vec<Reminder> {
        match self.check_reminders(now) {
            Ok(sent) => sent,
            Err(error) => {
                tracing::error!(%error, "failed to check calendar reminders");
                Vec::new()
            }
        }
    }

    fn check_reminders(&self, now: i64) -> Result<Vec<Reminder>> {
        let mut sent = Vec::new();
        let views = self.list_between(now - LOOKBACK_MS, now + LEAD_MS, &EventFilter::default())?;
        for view in views {
            let zone = view.time_zone.parse().unwrap_or(self.zone);
            let Ok(start) = parse_stored(&view.start, view.all_day, zone) else {
                continue;
            };
            let start_ms = start.millis(zone);
            for &minutes in &view.reminders {
                let fire_at = start_ms - i64::from(minutes) * 60_000;
                if fire_at > now || fire_at <= now - LOOKBACK_MS {
                    continue;
                }
                let reminder = Reminder {
                    id: ReminderId::new(new_id()),
                    instance_id: view.id.clone(),
                    calendar_id: view.calendar_id.clone(),
                    title: view.title.clone(),
                    location: view.location.clone(),
                    start: view.start.clone(),
                    all_day: view.all_day,
                    time_zone: view.time_zone.clone(),
                    minutes_before: minutes,
                    fire_at: u64::try_from(fire_at).unwrap_or_default(),
                    fired: true,
                    delivered: false,
                };
                if self.store.insert_reminder(&reminder)? {
                    sent.push(self.deliver(reminder)?);
                }
            }
        }
        for mut snoozed in self
            .store
            .due_reminders(u64::try_from(now).unwrap_or_default())?
        {
            snoozed.fired = true;
            sent.push(self.deliver(snoozed)?);
        }
        Ok(sent)
    }

    fn deliver(&self, mut reminder: Reminder) -> Result<Reminder> {
        let notice = CalendarNotice::Reminder {
            reminder: reminder.clone(),
        };
        reminder.delivered = self.notices.send(notice).is_ok();
        self.store.update_reminder(&reminder)?;
        Ok(reminder)
    }

    /// 지난 하루 동안 열린 웹이 없어 전하지 못한 알림. 돌려준 것은 전한 것으로 표시한다.
    pub fn take_missed_reminders(&self) -> Result<Vec<Reminder>> {
        let since = now_millis().saturating_sub(MISSED_WINDOW_MS);
        let mut missed = self.store.missed_reminders(since)?;
        for reminder in &mut missed {
            reminder.delivered = true;
            self.store.update_reminder(reminder)?;
        }
        Ok(missed)
    }

    /// `minutes` 뒤에 다시 알린다.
    pub fn snooze(&self, id: &ReminderId, minutes: u32) -> Result<Reminder> {
        if minutes == 0 || minutes > MAX_SNOOZE_MINUTES {
            return Err(CalendarError::Invalid(format!(
                "snooze between 1 and {MAX_SNOOZE_MINUTES} minutes"
            )));
        }
        let original = self
            .store
            .get_reminder(id)?
            .ok_or_else(|| CalendarError::NotFound(format!("reminder `{id}` not found")))?;
        let snoozed = Reminder {
            id: ReminderId::new(new_id()),
            minutes_before: 0,
            fire_at: now_millis() + u64::from(minutes) * 60_000,
            fired: false,
            delivered: false,
            ..original
        };
        self.store.insert_reminder(&snoozed)?;
        Ok(snoozed)
    }
}
