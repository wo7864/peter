//! 비서 알림. 1분마다 알림 시각이 된 일정(반복 일정은 회차별)을 찾아 `/ws/calendar`로 보낸다.
//! 보낸 알림은 기록해 다시 보내지 않고, 열린 웹이 없어 전하지 못한 알림은 "놓친 알림"으로 남긴다.

use std::{sync::Arc, time::Duration};

use domain::{
    calendar::{CalendarNotice, Reminder},
    ids::ReminderId,
    push::PushMessage,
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
        let _ = self.reminders.send(reminder.clone());
        Ok(reminder)
    }

    /// 열린 웹이 아닌 곳(Web Push 등)으로 전한 알림을 "놓친 알림"에서 뺀다.
    pub fn mark_reminder_delivered(&self, id: &ReminderId) -> Result<()> {
        if let Some(mut reminder) = self.store.get_reminder(id)?
            && !reminder.delivered
        {
            reminder.delivered = true;
            self.store.update_reminder(&reminder)?;
        }
        Ok(())
    }

    /// OS 알림(Web Push)으로 보낼 내용. 문구는 웹의 비서 알림 카드와 같다(`30분 뒤 치과 · 강남`).
    /// 누르면 그 일정이 있는 주를 열고 일정을 보여 준다.
    pub fn push_message(&self, reminder: &Reminder, now: i64) -> PushMessage {
        let zone = reminder.time_zone.parse().unwrap_or(self.zone);
        let start = parse_stored(&reminder.start, reminder.all_day, zone).ok();
        let when = match start {
            _ if reminder.all_day => "오늘".to_owned(),
            Some(start) => format_until(start.millis(zone) - now),
            None => "곧".to_owned(),
        };
        let body = [
            format!("{when} {}", reminder.title),
            reminder.location.clone(),
        ]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let date = start
            .map(|start| start.date().to_string())
            .unwrap_or_default();
        let url = if date.is_empty() {
            "/#calendar".to_owned()
        } else {
            format!(
                "/#calendar/week/{date}/{}",
                encode_component(&reminder.instance_id)
            )
        };
        PushMessage {
            title: "Peter 일정 알림".to_owned(),
            body,
            tag: reminder.id.as_str().to_owned(),
            url,
        }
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

/// 웹 `formatUntil`과 같은 표현: `지금`, `30분 뒤`, `2시간 뒤`, `3일 뒤`.
fn format_until(millis: i64) -> String {
    let minutes = (millis as f64 / 60_000.0).round() as i64;
    if minutes <= 0 {
        "지금".to_owned()
    } else if minutes < 60 {
        format!("{minutes}분 뒤")
    } else if minutes < 1440 {
        format!("{}시간 뒤", (minutes as f64 / 60.0).round() as i64)
    } else {
        format!("{}일 뒤", (minutes as f64 / 1440.0).round() as i64)
    }
}

/// 주소 한 조각으로 쓸 수 있게 영문·숫자·`-_.~` 밖의 바이트를 퍼센트 인코딩한다(웹이 `decodeURIComponent`로 푼다).
fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
