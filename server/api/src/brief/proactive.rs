//! 제안의 발송 우선순위와 응답 수명주기. 제안 문구와 선정 기준은 suggestions에 둔다.
use super::{AppState, Brief, Saved, Settings, When, day, push};
use agent::calendar::EventFilter;
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Local, NaiveTime, Timelike};
use domain::push::PushMessage;
use serde::{Deserialize, Serialize};

mod suggestions;
use suggestions::{checkin, interview, quota};

pub(super) const MINUTE: i64 = 60_000;
const COOLDOWN: i64 = 90 * MINUTE;
const SNOOZE: i64 = 30 * MINUTE;
const MAX_DAILY: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub projects: bool,
    pub hiring: bool,
    pub quota: bool,
    pub planning: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            projects: true,
            hiring: true,
            quota: true,
            planning: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Topic {
    Interview,
    Jobs,
    Silent,
    Questions,
    Running,
    Review,
    Recovery,
    Quota,
    #[default]
    Plan,
}

impl Topic {
    fn enabled(self, s: &Settings) -> bool {
        let p = &s.suggestions;
        s.proactive
            && match self {
                Self::Interview => p.hiring,
                Self::Jobs => p.hiring && s.rules.deadline != When::Off,
                Self::Silent => p.hiring && s.rules.silent != When::Off,
                Self::Questions => p.projects && s.rules.ask != When::Off,
                Self::Recovery => p.projects && s.rules.failure != When::Off,
                Self::Review => p.projects && s.rules.done != When::Off,
                Self::Running => p.projects,
                Self::Quota => p.quota && s.rules.failure != When::Off,
                Self::Plan => p.planning,
            }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Suggestion {
    id: String,
    at: i64,
    until: i64,
    question: String,
    prompt: String,
    #[serde(default)]
    topic: Topic,
    #[serde(default)]
    label: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    reminder: Option<i64>,
    #[serde(default)]
    reminded: bool,
}

impl Suggestion {
    /// 수락했을 때 대화창에 보이는 말. 모델에게 가는 지시문(`prompt`)은 보이지 않는다.
    fn shown(&self) -> String {
        if self.label.is_empty() {
            self.question.clone()
        } else {
            format!("{} · {}", self.label, self.question)
        }
    }

    pub(super) fn matches(&self, message: &PushMessage, settings: &Settings, at: i64) -> bool {
        self.visible(settings, at) && self.notification() == *message
    }

    fn notification(&self) -> PushMessage {
        let title = if self.reminded {
            "Peter · 다시 알림"
        } else {
            "Peter"
        };
        push(
            title.into(),
            &self.question,
            "peter-suggestion".into(),
            "/#peter".into(),
        )
    }

    fn visible(&self, settings: &Settings, at: i64) -> bool {
        self.until > at && self.reminder.is_none() && self.topic.enabled(settings)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Daily {
    date: String,
    count: u8,
    skipped: Vec<Topic>,
    /// 오늘 이미 꺼낸 종류. 같은 종류는 하루 한 번만 묻는다.
    offered: Vec<Topic>,
}

/// 하루가 바뀌는 시각. 새벽 5시 전은 전날 생활의 연장으로 센다.
pub(super) const DAY_STARTS: u32 = 5;

/// 새벽에 물은 것도 전날 한도·"하루 한 번"에 센다.
pub(super) fn life_day(now: DateTime<Local>) -> chrono::NaiveDate {
    let date = now.date_naive();
    if now.hour() < DAY_STARTS {
        date - chrono::Days::new(1)
    } else {
        date
    }
}

/// 먼저 묻는 시간(12:00~다음 날 04:59). 조용한 시간이 꺼져 있어도 새벽 5시~낮 12시에는 묻지 않는다.
/// 19시부터는 저녁으로 보고 끝난 작업 검토도 고른다.
fn slot(time: NaiveTime) -> Option<bool> {
    match time.hour() {
        12..=18 => Some(false),
        19..=23 | 0..DAY_STARTS => Some(true),
        _ => None,
    }
}

impl Saved {
    pub(super) fn morning_card(&mut self, view: &super::Overview, now: DateTime<Local>) {
        if self
            .suggestion
            .as_ref()
            .is_some_and(|s| s.until > now.timestamp_millis())
        {
            return;
        }
        if let Some(card) = suggestions::morning(view, &self.settings, now) {
            self.install(now, card);
        }
    }

    fn can_contact(&self, now: DateTime<Local>) -> bool {
        self.settings.proactive && !self.settings.is_quiet(now.time()) && !self.wake.paused(now)
    }

    fn ready(&self, now: DateTime<Local>) -> bool {
        self.can_contact(now)
            && self.suggestion.as_ref().is_none_or(|s| {
                now.timestamp_millis() - s.at >= COOLDOWN
                    && s.reminder.is_none_or(|_| s.until <= now.timestamp_millis())
            })
    }

    fn ready_for(&self, now: DateTime<Local>, topic: Topic) -> bool {
        if self.ready(now) {
            return true;
        }
        // 보고에 붙인 카드는 별도 푸시가 없으므로 임박한 면접 제안을 가리지 않는다.
        topic == Topic::Interview
            && self.can_contact(now)
            && self
                .suggestion
                .as_ref()
                .is_some_and(|s| s.id.starts_with("review:") && s.reminder.is_none() && !s.reminded)
    }

    fn allowed(&self, now: DateTime<Local>, topic: Topic) -> bool {
        topic.enabled(&self.settings)
            && (self.daily.date != day(life_day(now))
                || (self.daily.count < MAX_DAILY && !self.daily.skipped.contains(&topic)))
    }

    fn install(&mut self, now: DateTime<Local>, item: Suggestion) -> bool {
        if !self.ready_for(now, item.topic)
            || !self.allowed(now, item.topic)
            || !self.first(&item.id)
        {
            return false;
        }
        let date = day(life_day(now));
        if self.daily.date != date {
            self.daily = Daily {
                date,
                ..Default::default()
            };
        }
        self.daily.count += 1;
        if !self.daily.offered.contains(&item.topic) {
            self.daily.offered.push(item.topic);
        }
        self.suggestion = Some(item);
        true
    }

    fn respond(
        &mut self,
        now: DateTime<Local>,
        request: &Reply,
    ) -> Result<(String, String), &'static str> {
        let item = self
            .suggestion
            .as_mut()
            .filter(|s| s.id == request.id && s.visible(&self.settings, now.timestamp_millis()))
            .ok_or("이미 처리했거나 시간이 지난 제안이에요.")?;
        match request.action {
            Action::Snooze => {
                let end = now.timestamp_millis() + SNOOZE;
                if item.reminded || end >= item.until {
                    return Err("이 제안은 30분 뒤에 다시 알릴 수 없어요.");
                }
                item.reminder = Some(end);
            }
            Action::Skip | Action::Accept => {
                item.until = 0;
                if matches!(request.action, Action::Skip)
                    && !self.daily.skipped.contains(&item.topic)
                {
                    self.daily.skipped.push(item.topic);
                }
            }
        }
        Ok((item.shown(), item.prompt.clone()))
    }
}

impl Saved {
    pub(super) fn drop_disabled_suggestion(&mut self, next: &Settings) {
        if self
            .suggestion
            .as_ref()
            .is_some_and(|s| !s.topic.enabled(next))
        {
            self.suggestion = None;
        }
    }

    pub(super) fn current_suggestion(&self, now: i64) -> Option<Suggestion> {
        self.suggestion
            .as_ref()
            .filter(|s| s.visible(&self.settings, now))
            .cloned()
    }
}

impl Brief {
    fn reminder(&self, now: DateTime<Local>) -> Option<PushMessage> {
        let mut msg = None;
        self.edit(|saved| {
            if !saved.can_contact(now) {
                return false;
            }
            let Some(s) = saved.suggestion.as_mut() else {
                return false;
            };
            if s.reminder.is_none_or(|at| at > now.timestamp_millis()) {
                return false;
            }
            s.reminder = None;
            if s.visible(&saved.settings, now.timestamp_millis()) {
                s.reminded = true;
                s.at = now.timestamp_millis();
                msg = Some(s.notification());
            }
            true
        });
        msg
    }

    pub(super) fn suggest(&self, now: DateTime<Local>) -> Option<PushMessage> {
        if let Some(msg) = self.reminder(now) {
            return Some(msg);
        }
        let at = now.timestamp_millis();
        let date = day(life_day(now));
        let key = format!("interview:{date}");
        let check_interview = {
            let saved = self.lock();
            if !saved.ready_for(now, Topic::Interview) {
                return None;
            }
            saved.allowed(now, Topic::Interview) && !saved.alerted.contains(&key)
        };
        if check_interview {
            let events = self
                .sources
                .calendar
                .list_events(at, at + 120 * MINUTE + 1, &EventFilter::default())
                .unwrap_or_default();
            let nearest = events
                .iter()
                .filter(|e| !e.all_day)
                .filter_map(|e| interview(now, &e.title, &e.start))
                .min_by_key(|s| s.until);
            if let Some(item) = nearest {
                return self.offer(now, item);
            }
        }
        // 계정 한도와 일반 제안은 기상 보고를 기다린다. 면접처럼 시간이 정해진 일정은 예외다.
        let check_quota = {
            let saved = self.lock();
            if !saved.ready(now)
                || (saved.settings.pc_wake
                    && saved.settings.enabled
                    && !saved.reports.first().is_some_and(|r| r.date == date))
            {
                return None;
            }
            saved.allowed(now, Topic::Quota)
        };
        if check_quota {
            let warnings = self
                .usages
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .warnings(at);
            for warning in warnings {
                if !self.lock().alerted.contains(&warning.key) {
                    return self.offer(now, quota(now, warning));
                }
            }
        }
        let evening = slot(now.time())?;
        let (settings, skipped) = {
            let saved = self.lock();
            if saved
                .reports
                .first()
                .is_some_and(|r| at - r.at < 45 * MINUTE)
            {
                return None;
            }
            // 건너뛴 종류와 오늘 이미 물은 종류는 빼고 다음으로 중요한 것을 고른다.
            let mut skipped = if saved.daily.date == date {
                [saved.daily.skipped.as_slice(), &saved.daily.offered].concat()
            } else {
                Vec::new()
            };
            // 답 없는 지원은 매일 같은 말이 되므로 사흘에 한 번만 꺼낸다.
            let recent = |back: u64| {
                let past = life_day(now) - chrono::Days::new(back);
                saved
                    .alerted
                    .contains(&format!("checkin:{}:{:?}", day(past), Topic::Silent))
            };
            if recent(1) || recent(2) {
                skipped.push(Topic::Silent);
            }
            (saved.settings.clone(), skipped)
        };
        let view = self.overview();
        let item = checkin(&view, &settings, evening, &skipped, now, |topic| {
            format!("checkin:{date}:{topic:?}")
        })?;
        self.offer(now, item)
    }

    fn offer(&self, now: DateTime<Local>, item: Suggestion) -> Option<PushMessage> {
        let msg = item.notification();
        let mut sent = false;
        self.edit(|saved| {
            sent = saved.install(now, item);
            sent
        });
        sent.then_some(msg)
    }
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Action {
    Accept,
    #[default]
    Skip,
    Snooze,
}

#[derive(Deserialize)]
pub struct Reply {
    id: String,
    #[serde(default)]
    action: Action,
}

pub async fn dismiss(State(state): State<AppState>, Json(request): Json<Reply>) -> Response {
    // 같은 제안을 휴대폰과 PC에서 동시에 수락해도 한 번만 실행한다.
    let target = if matches!(request.action, Action::Accept) {
        let Some(session) = state
            .projects
            .chief_project()
            .ok()
            .and_then(|p| p.coordinator)
            .and_then(|id| state.sessions.get(&id))
        else {
            return (StatusCode::CONFLICT, "Peter 대화를 찾지 못했어요.").into_response();
        };
        Some(session)
    } else {
        None
    };
    let (shown, prompt) = match state
        .brief
        .commit(|saved| saved.respond(Local::now(), &request))
    {
        Ok(sent) => sent,
        Err(error) => return error.into_response(),
    };
    if let Some(session) = target {
        state
            .projects
            .send_with_hidden_context(&session, shown, prompt);
    }
    Json(true).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brief::clock;
    use chrono::TimeZone;
    #[test]
    fn dismiss_keeps_cooldown_and_dedup_after_restart() {
        let now = Local.with_ymd_and_hms(2026, 12, 23, 12, 30, 0).unwrap();
        let mut saved = Saved::default();
        assert!(saved.first("checkin:2026-12-23:lunch"));
        saved.suggestion = Some(Suggestion {
            id: "checkin:2026-12-23:lunch".into(),
            at: now.timestamp_millis(),
            until: 0,
            question: "계획을 세울까요?".into(),
            prompt: "계획을 추천해 주세요.".into(),
            ..Default::default()
        });
        let mut loaded: Saved =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert!(!loaded.first("checkin:2026-12-23:lunch"));
        assert!(!loaded.ready(now + chrono::Duration::minutes(89)));
        assert!(loaded.ready(now + chrono::Duration::minutes(90)));
        assert!(loaded.first("checkin:2026-12-23:evening"));
    }

    #[test]
    fn windows_and_old_settings() {
        let mut saved: Saved = serde_json::from_str(r#"{"settings":{"enabled":true}}"#).unwrap();
        let now = Local.with_ymd_and_hms(2026, 12, 23, 12, 30, 0).unwrap();
        assert!(saved.ready(now));
        assert_eq!(slot(now.time()), Some(false));
        assert_eq!(slot(clock("11:59").unwrap()), None);
        assert_eq!(slot(clock("15:00").unwrap()), Some(false));
        assert_eq!(slot(clock("19:00").unwrap()), Some(true));
        assert_eq!(slot(clock("23:30").unwrap()), Some(true));
        assert_eq!(slot(clock("04:59").unwrap()), Some(true));
        assert_eq!(slot(clock("05:00").unwrap()), None);
        let late = Local.with_ymd_and_hms(2026, 12, 24, 1, 0, 0).unwrap();
        assert_eq!(life_day(late), now.date_naive());
        assert!(!saved.ready(now.with_hour(23).unwrap()));
        saved.settings.proactive = false;
        assert!(!saved.ready(now));
    }

    #[test]
    fn silent_applications_are_offered_every_third_day() {
        let now = noon();
        let view = super::super::Overview {
            notes: vec![super::super::Line {
                kind: "jobs",
                title: "2주 넘게 답 없는 곳 3곳".into(),
                detail: String::new(),
                href: "#jobs",
            }],
            ..Default::default()
        };
        let settings = Settings::default();
        let id = |topic| format!("checkin:{}:{topic:?}", day(life_day(now)));
        let item = suggestions::checkin(&view, &settings, false, &[], now, id).unwrap();
        assert_eq!(item.topic, Topic::Silent);
        assert!(suggestions::checkin(&view, &settings, false, &[Topic::Silent], now, id).is_none());
    }

    fn noon() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 23, 12, 30, 0).unwrap()
    }
    fn card(now: DateTime<Local>, id: &str, topic: Topic) -> Suggestion {
        Suggestion {
            id: id.into(),
            at: now.timestamp_millis(),
            until: now.timestamp_millis() + 60 * MINUTE,
            topic,
            prompt: "점검".into(),
            ..Default::default()
        }
    }
    #[test]
    fn reply_claim_is_once_and_scoped_to_the_right_card() {
        let now = noon();
        let mut saved = Saved::default();
        assert!(saved.install(now, card(now, "a", Topic::Running)));
        let request = Reply {
            id: "a".into(),
            action: Action::Accept,
        };
        assert!(
            saved
                .respond(
                    now,
                    &Reply {
                        id: "b".into(),
                        action: Action::Skip
                    }
                )
                .is_err()
        );
        assert_eq!(saved.respond(now, &request), Ok((String::new(), "점검".into())));
        assert!(saved.respond(now, &request).is_err());
    }
    #[test]
    fn snoozed_card_is_hidden_and_expiring_card_cannot_be_snoozed() {
        let now = noon();
        let mut saved = Saved::default();
        assert!(saved.install(now, card(now, "a", Topic::Interview)));
        let request = Reply {
            id: "a".into(),
            action: Action::Snooze,
        };
        assert!(
            saved
                .respond(now + chrono::Duration::minutes(30), &request)
                .is_err()
        );
        assert!(saved.respond(now, &request).is_ok());
        let current = saved.suggestion.as_ref().unwrap();
        assert_eq!(current.reminder, Some(now.timestamp_millis() + SNOOZE));
        assert!(!current.visible(&saved.settings, now.timestamp_millis()));
        assert!(saved.respond(now, &request).is_err());
    }
    #[test]
    fn same_topic_is_offered_once_a_day() {
        let now = noon();
        let mut saved = Saved::default();
        assert!(saved.install(now, card(now, "a", Topic::Running)));
        assert_eq!(saved.daily.offered, vec![Topic::Running]);
        let tomorrow = now + chrono::Days::new(1);
        assert!(saved.install(tomorrow, card(tomorrow, "b", Topic::Questions)));
        assert_eq!(saved.daily.offered, vec![Topic::Questions]);
    }
    #[test]
    fn skip_blocks_only_that_topic_today() {
        let now = noon();
        let mut saved = Saved::default();
        assert!(saved.install(now, card(now, "a", Topic::Jobs)));
        saved
            .respond(
                now,
                &Reply {
                    id: "a".into(),
                    action: Action::Skip,
                },
            )
            .unwrap();
        assert!(!saved.allowed(now, Topic::Jobs));
        assert!(saved.allowed(now, Topic::Running));
        assert!(saved.allowed(now + chrono::Days::new(1), Topic::Jobs));
    }
    #[test]
    fn limits_new_suggestions_and_respects_quiet_hours() {
        let mut saved = Saved::default();
        let now = noon();
        for i in 0..=4 {
            let t = now + chrono::Duration::minutes(i * 95);
            assert_eq!(
                saved.install(t, card(t, &format!("test-{i}"), Topic::Running)),
                i < 4
            );
        }
        assert!(!saved.ready(now.with_hour(23).unwrap()));
    }
    #[test]
    fn no_synthetic_chat_and_canceled_interviews_are_ignored() {
        let now = noon();
        let view = crate::brief::Overview::default();
        let mut settings = Settings::default();
        assert!(checkin(&view, &settings, false, &[], now, |_| "slot".into()).is_none());
        settings.suggestions.planning = true;
        assert_eq!(
            checkin(&view, &settings, false, &[], now, |_| "slot".into())
                .unwrap()
                .topic,
            Topic::Plan
        );
        let start = (now + chrono::Duration::minutes(30)).to_rfc3339();
        for title in ["면접 취소", "면접 연기", "모의 면접", "일반 회의"] {
            assert!(interview(now, title, &start).is_none());
        }
        assert!(interview(now, "개발 면접", &start).is_some());
        assert!(
            interview(
                now,
                "면접",
                &(now + chrono::Duration::minutes(14)).to_rfc3339()
            )
            .is_none()
        );
    }
    #[test]
    fn cancelled_work_is_not_reported_as_success_and_recovery_has_priority() {
        use crate::brief::{Overview, Work};
        use domain::{event::TurnEndReason, ids::SessionId};
        let item = |reason| Work {
            session: SessionId::new("s"),
            project_name: "개발".into(),
            title: "예시".into(),
            activity: None,
            outcome: Some(reason),
            at: None,
        };
        let mut view = Overview {
            done: vec![item(TurnEndReason::Cancelled)],
            ..Default::default()
        };
        let settings = Settings::default();
        assert!(suggestions::morning(&view, &settings, noon()).is_none());
        view.done.push(item(TurnEndReason::Completed));
        assert_eq!(
            suggestions::morning(&view, &settings, noon())
                .unwrap()
                .topic,
            Topic::Review
        );
        view.done.push(item(TurnEndReason::Error));
        assert_eq!(
            suggestions::morning(&view, &settings, noon())
                .unwrap()
                .topic,
            Topic::Recovery
        );
        assert!(crate::brief::morning_headline(&view, &settings.rules).contains("중단된 작업 1건"));
    }
}
