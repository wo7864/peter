//! PC 입력 시각을 기상 추정으로 바꾸고 보고 가능 시각을 결정한다.
//! 활동 후보는 메모리에만 둔다. 재시작 뒤에는 반드시 새 입력을 다시 확인한다.
use super::{AppState, Brief, Settings, clock, day, day_start};
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Days, Local, NaiveTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};

const MIN: i64 = 60_000;
const REST: i64 = 240 * MIN;
const MAX_GAP: i64 = 75_000;
const RECENT: i64 = 20 * MIN;
const CONFIRM: i64 = 2 * MIN;
const PAUSE: i64 = 2 * 60 * MIN;

#[derive(Clone, Debug)]
struct Candidate {
    first: i64,
    count: u8,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Activity {
    last: Option<i64>,
    rested: bool,
    confirmed: Option<i64>,
    manual: bool,
    paused_until: Option<i64>,
    history: Vec<i64>,
    #[serde(skip)]
    candidate: Option<Candidate>,
}

#[derive(Debug, Serialize)]
pub(super) struct Summary {
    date: String,
    pub(super) at: Option<i64>,
    pub(super) pending: bool,
    pub(super) manual: bool,
    paused_until: Option<i64>,
    fallback: String,
    from: String,
    quiet_until: Option<String>,
    typical: Option<String>,
    days: usize,
    waiting_for_return: bool,
}

fn date_of(ms: i64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

impl Activity {
    fn today(&self, now: DateTime<Local>) -> Option<i64> {
        self.confirmed
            .filter(|t| (day_start(now.date_naive())..=now.timestamp_millis()).contains(t))
    }

    pub(super) fn paused(&self, now: DateTime<Local>) -> bool {
        self.paused_until
            .is_some_and(|end| end > now.timestamp_millis())
    }

    fn waiting_for_return(&self, now: DateTime<Local>) -> bool {
        self.today(now).is_some()
            && !self.manual
            && self
                .last
                .is_none_or(|last| now.timestamp_millis() - last > RECENT)
    }

    pub(super) fn summary(&self, settings: &Settings, now: DateTime<Local>) -> Option<Summary> {
        if !settings.pc_wake || !settings.enabled {
            return None;
        }
        let at = self.today(now);
        let pending = self.candidate.as_ref().is_some_and(|c| {
            at.is_none()
                && eligible(c.first, now, settings)
                && self
                    .last
                    .is_some_and(|t| now.timestamp_millis() - t <= MAX_GAP)
        });
        let mut times: Vec<_> = self
            .history
            .iter()
            .filter_map(|&ms| date_of(ms))
            .filter(|d| {
                d.date_naive() < now.date_naive()
                    && d.date_naive() + Days::new(7) >= now.date_naive()
            })
            .map(|d| d.hour() * 60 + d.minute())
            .collect();
        times.sort_unstable();
        let days = times.len();
        let typical = (days >= 3).then(|| {
            let minutes = (times[days / 2] + times[(days - 1) / 2]) / 2;
            format!("{:02}:{:02}", minutes / 60, minutes % 60)
        });
        Some(Summary {
            date: day(now.date_naive()),
            at,
            pending,
            manual: at.is_some() && self.manual,
            paused_until: self.paused_until.filter(|_| self.paused(now)),
            fallback: settings.fallback_time.clone(),
            from: settings.wake_from.clone(),
            quiet_until: settings
                .is_quiet(now.time())
                .then(|| settings.quiet_to.clone()),
            typical,
            days,
            waiting_for_return: self.waiting_for_return(now),
        })
    }

    fn record(&mut self, now: DateTime<Local>, input: Option<i64>, manual: bool) {
        let today = now.date_naive();
        self.history.retain(|&t| {
            date_of(t)
                .is_some_and(|d| d.date_naive() < today && d.date_naive() + Days::new(7) >= today)
        });
        self.history.extend(input);
        self.confirmed = input;
        self.manual = manual;
        self.candidate = None;
        self.rested = false;
        self.paused_until = None;
    }

    // 계속 입력 중일 때는 5분에 한 번만 디스크에 쓴다.
    fn checkpoint(&self) -> (Option<i64>, bool, Option<i64>, usize) {
        (
            self.last.map(|t| t / (5 * MIN)),
            self.rested,
            self.confirmed,
            self.history.len(),
        )
    }

    fn observe(&mut self, now: DateTime<Local>, idle: u32, settings: &Settings) -> bool {
        let ms = now.timestamp_millis();
        let input = ms - i64::from(idle);
        let old = self.checkpoint();
        // 그날의 첫 관측에서 오래된 기록을 비운다. PC를 안 쓴 날도 보관 기간에 포함한다.
        if self
            .last
            .is_none_or(|last| last < day_start(now.date_naive()))
        {
            let cutoff = day_start(now.date_naive() - Days::new(7));
            self.history.retain(|t| *t >= cutoff);
        }
        let previous = self.last;
        if previous.is_some_and(|t| t > ms + MIN) {
            self.last = None;
            self.candidate = None;
            self.rested = false;
            return true;
        }
        if i64::from(idle) >= REST || previous.is_some_and(|t| input - t >= REST) {
            self.rested = true;
        }
        if previous.is_some_and(|t| ms - t > MAX_GAP) || i64::from(idle) > MAX_GAP {
            self.candidate = None;
        }
        // 경과 시간과 시스템 시각 사이의 작은 오차를 새 입력으로 세지 않는다.
        if previous.is_none_or(|t| input > t + 1000) {
            self.last = Some(input);
            if self.rested && idle <= 30_000 && !self.paused(now) {
                let c = self.candidate.get_or_insert(Candidate {
                    first: input,
                    count: 0,
                });
                c.count = c.count.saturating_add(1);
                if input - c.first >= CONFIRM && c.count >= 4 {
                    let first = c.first;
                    self.rested = false;
                    self.candidate = None;
                    if self.today(now).is_none() && eligible(first, now, settings) {
                        self.record(now, Some(first), false);
                    }
                }
            }
        }
        old != self.checkpoint()
    }

    pub(super) fn report_time(
        &self,
        settings: &Settings,
        now: DateTime<Local>,
    ) -> Option<NaiveTime> {
        if settings.is_quiet(now.time()) || self.paused(now) {
            return None;
        }
        if !settings.pc_wake {
            return clock(&settings.time);
        }
        if self.today(now).is_some() && !self.waiting_for_return(now) {
            return Some(now.time());
        }
        clock(&settings.fallback_time)
    }
}

fn eligible(first: i64, now: DateTime<Local>, settings: &Settings) -> bool {
    date_of(first).is_some_and(|at| {
        at.date_naive() == now.date_naive()
            && clock(&settings.wake_from).is_some_and(|start| at.time() >= start)
            && at.hour() < 16
    })
}

impl Brief {
    pub(super) fn sample_pc(&self, now: DateTime<Local>, idle_ms: fn() -> Option<u32>) {
        self.edit(|saved| {
            saved.settings.enabled
                && saved.settings.pc_wake
                && idle_ms().is_some_and(|idle| saved.wake.observe(now, idle, &saved.settings))
        });
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum WakeAction {
    Awake { time: Option<String> },
    Rest,
    Resume,
}

#[derive(Deserialize)]
pub struct Request {
    date: String,
    #[serde(flatten)]
    action: WakeAction,
}

impl Activity {
    fn apply(&mut self, now: DateTime<Local>, request: Request) -> Result<(), &'static str> {
        if request.date != day(now.date_naive()) {
            return Err("날짜가 바뀌었어요. 새로 고침 후 다시 시도해 주세요.");
        }
        match request.action {
            WakeAction::Awake { time } => {
                let at = match time {
                    None => now,
                    Some(text) => clock(&text)
                        .and_then(|time| {
                            now.date_naive()
                                .and_time(time)
                                .and_local_timezone(Local)
                                .single()
                        })
                        .filter(|at| *at <= now)
                        .ok_or("오늘 이미 지난 시각을 입력해 주세요.")?,
                };
                self.record(now, Some(at.timestamp_millis()), true);
            }
            WakeAction::Rest => {
                self.record(now, None, false);
                self.paused_until = Some(now.timestamp_millis() + PAUSE);
                self.rested = true;
            }
            WakeAction::Resume => self.paused_until = None,
        }
        Ok(())
    }
}

pub async fn update_wake(State(state): State<AppState>, Json(request): Json<Request>) -> Response {
    let result = state.brief.commit(|saved| {
        if !saved.settings.enabled || !saved.settings.pc_wake {
            return Err("기상 추정이 꺼져 있어요.");
        }
        saved.wake.apply(Local::now(), request)
    });
    match result {
        Ok(()) => Json(true).into_response(),
        Err(error) => error.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    impl Activity {
        fn sample(&mut self, now: DateTime<Local>, idle: u32) {
            self.observe(now, idle, &Settings::default());
        }
        fn status(&self, now: DateTime<Local>) -> (Option<i64>, bool) {
            let view = self
                .summary(
                    &Settings {
                        pc_wake: true,
                        ..Default::default()
                    },
                    now,
                )
                .unwrap();
            (view.at, view.pending)
        }
    }
    fn morning() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 23, 9, 15, 0).unwrap()
    }
    fn active(a: &mut Activity, start: DateTime<Local>) {
        for i in 0..=6 {
            a.sample(start + chrono::Duration::seconds(i * 20), 0);
        }
    }
    #[test]
    fn overnight_then_sustained_input() {
        let now = morning();
        let mut a = Activity::default();
        a.sample(now - chrono::Duration::minutes(1), REST as u32);
        a.sample(now, 0);
        assert_eq!(a.status(now), (None, true));
        active(&mut a, now);
        assert_eq!(
            a.status(now + chrono::Duration::minutes(2)),
            (Some(now.timestamp_millis()), false)
        );
        let loaded: Activity = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(loaded.status(now).0, Some(now.timestamp_millis()));
        assert_eq!(loaded.status(now + Days::new(1)).0, None);
    }
    #[test]
    fn isolated_input_does_not_count_or_lose_rest() {
        let now = morning();
        let mut a = Activity {
            last: Some(now.timestamp_millis() - REST),
            ..Default::default()
        };
        a.sample(now, 0);
        a.sample(now + chrono::Duration::minutes(3), 180_000);
        assert_eq!(a.status(now), (None, false));
        active(&mut a, now + chrono::Duration::minutes(10));
        assert_eq!(a.confirmed, Some(now.timestamp_millis() + 10 * MIN));
    }
    #[test]
    fn restart_alone_is_not_a_wake_signal() {
        let mut a = Activity::default();
        active(&mut a, morning());
        assert_eq!(a.confirmed, None);
        let mut a = Activity {
            last: Some(morning().with_hour(2).unwrap().timestamp_millis() - REST),
            ..Default::default()
        };
        active(&mut a, morning().with_hour(2).unwrap());
        assert_eq!(a.confirmed, None);
    }
    #[test]
    fn afternoon_rest_does_not_carry_into_next_morning() {
        let now = morning();
        let mut a = Activity {
            last: Some(now.timestamp_millis()),
            confirmed: Some(now.timestamp_millis()),
            ..Default::default()
        };
        active(&mut a, now + chrono::Duration::hours(6));
        assert_eq!(a.confirmed, Some(now.timestamp_millis()));
        assert!(!a.rested);
    }
    #[test]
    fn quiet_hours_fallback_and_fixed_time() {
        let now = morning();
        let mut s = Settings {
            pc_wake: true,
            ..Default::default()
        };
        let mut a = Activity::default();
        assert_eq!(a.report_time(&s, now), clock("12:00"));
        let early = now.with_hour(6).unwrap();
        a.confirmed = Some(early.timestamp_millis());
        assert_eq!(a.report_time(&s, early), None);
        assert_eq!(a.report_time(&s, now), clock("12:00"));
        a.last = Some(now.timestamp_millis());
        assert_eq!(a.report_time(&s, now), Some(now.time()));
        s.pc_wake = false;
        assert_eq!(a.report_time(&s, now), clock("07:30"));
    }

    fn change(action: WakeAction) -> Request {
        Request {
            date: day(morning().date_naive()),
            action,
        }
    }

    #[test]
    fn correction_replaces_history_and_future_is_rejected() {
        let now = morning();
        let mut a = Activity::default();
        a.apply(now, change(WakeAction::Awake { time: None }))
            .unwrap();
        assert!(
            a.apply(
                now,
                change(WakeAction::Awake {
                    time: Some("10:00".into())
                })
            )
            .is_err()
        );
        a.apply(
            now,
            change(WakeAction::Awake {
                time: Some("08:30".into()),
            }),
        )
        .unwrap();
        assert_eq!(a.history.len(), 1);
        assert_eq!(
            date_of(a.history[0]).unwrap().time(),
            clock("08:30").unwrap()
        );
        assert!(
            a.apply(now + Days::new(1), change(WakeAction::Rest))
                .is_err()
        );
        assert!(a.manual);
    }

    #[test]
    fn two_hour_rest_survives_restart_and_suppresses_fallback() {
        let now = morning();
        let s = Settings {
            pc_wake: true,
            fallback_time: "10:00".into(),
            ..Default::default()
        };
        let mut a = Activity::default();
        a.apply(now, change(WakeAction::Awake { time: None }))
            .unwrap();
        a.apply(now, change(WakeAction::Rest)).unwrap();
        let mut a: Activity = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(a.today(now), None);
        assert!(a.history.is_empty());
        active(&mut a, now + chrono::Duration::hours(1));
        assert_eq!(
            a.report_time(&s, now + chrono::Duration::minutes(119)),
            None
        );
        assert_eq!(
            a.report_time(&s, now + chrono::Duration::minutes(120)),
            clock("10:00")
        );
        a.apply(now, change(WakeAction::Resume)).unwrap();
        assert!(!a.paused(now));
    }

    #[test]
    fn previous_week_median_excludes_today_and_older_days() {
        let now = morning();
        let mut a = Activity::default();
        for (days, hour) in [(8, 5), (7, 6), (3, 10), (1, 14), (0, 7)] {
            let t = (now - Days::new(days)).with_hour(hour).unwrap();
            a.record(t, Some(t.timestamp_millis()), true);
        }
        let s = Settings {
            pc_wake: true,
            ..Default::default()
        };
        let summary = a.summary(&s, now).unwrap();
        assert_eq!(summary.typical.as_deref(), Some("10:15"));
        assert_eq!(summary.days, 3);
        assert_eq!(a.history.len(), 4);
    }

    #[test]
    fn input_before_personal_start_does_not_count_as_waking() {
        let mut a = Activity {
            rested: true,
            ..Default::default()
        };
        let start = morning().with_hour(5).unwrap();
        active(&mut a, start);
        assert!(a.confirmed.is_none());
        assert!(!a.rested);
        active(&mut a, start + chrono::Duration::hours(5));
        assert!(a.confirmed.is_some());
    }

    #[test]
    fn no_new_input_cannot_complete_candidate() {
        let mut a = Activity {
            rested: true,
            ..Default::default()
        };
        let now = morning();
        for i in 0..=8 {
            a.sample(now + chrono::Duration::seconds(20 * i), (20_000 * i) as u32);
        }
        assert!(a.confirmed.is_none());
        assert!(a.candidate.is_none());
    }
}
