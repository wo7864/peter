//! Peter 탭: 여러 기능의 상태를 한 장으로 모으고, 아침 보고와 바로 알림을 보낸다.
//! 글은 모두 서버가 값으로 쓴다(모델 호출 없음).

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use agent::{
    AlertGate, ProjectService, PushService, TurnNotice,
    calendar::{CalendarService, EventFilter},
};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use domain::{
    event::TurnEndReason,
    ids::{ProjectId, SessionId},
    project::ProjectRole,
    push::PushMessage,
    usage::{AccountUsage, UsageSource},
};
use serde::{Deserialize, Serialize};

use crate::AppState;
mod delivery;
pub use delivery::deliveries;
pub(crate) use delivery::received_routes;
pub(crate) mod goals;
mod proactive;
mod usage_watch;
mod wake;
use proactive::Suggestion;
pub use proactive::dismiss;
pub use wake::update_wake;

/// 알릴 것이 있는지 살피는 간격.
const TICK: Duration = Duration::from_secs(20);
/// 계정 사용량은 이만큼 걸러 본다(틱 수).
const USAGE_TICKS: u64 = 15;
const USAGE_WAIT: Duration = Duration::from_secs(5);
/// 남겨 두는 지난 보고 수.
const KEEP_REPORTS: usize = 30;
/// 이미 알린 것을 기억하는 수.
const KEEP_ALERTED: usize = 400;
/// 보고 시각이 이만큼 지나 켜졌으면 남기기만 하고 푸시하지 않는다.
const LATE_HOURS: i64 = 4;
/// 끝난 일은 어제 이 시각부터 보여 준다.
const NIGHT_HOUR: u32 = 22;
/// 오늘 일정이 없을 때 가까운 일정을 찾아볼 날 수.
const NEXT_DAYS: u64 = 60;
const MAX_DONE: usize = 6;
const BODY_CHARS: usize = 160;
const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

/// 알림 하나를 언제 보낼지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    Now,
    Brief,
    Off,
}

/// 알림 종류마다의 시점.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    /// 답이 필요할 때.
    pub ask: When,
    /// 지원 마감 하루 전.
    pub deadline: When,
    /// 작업 실패·사용 한도.
    pub failure: When,
    /// 가계부 하루 정산.
    pub ledger: When,
    /// 2주 넘게 답 없는 지원.
    pub silent: When,
    /// 작업이 끝났을 때(답이 필요 없는 일).
    pub done: When,
    /// Gmail에서 확인할 것이 생겼을 때(면접·서류 결과·카드 명세서).
    pub mail: When,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            ask: When::Now,
            deadline: When::Now,
            failure: When::Now,
            ledger: When::Brief,
            silent: When::Brief,
            done: When::Brief,
            mail: When::Now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 아침 보고를 보낼지.
    pub enabled: bool,
    pub proactive: bool,
    pub pc_wake: bool,
    pub wake_from: String,
    pub suggestions: proactive::Preferences,
    pub fallback_time: String,
    /// `HH:MM`
    pub time: String,
    pub quiet: bool,
    pub quiet_from: String,
    pub quiet_to: String,
    pub rules: Rules,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            proactive: true,
            pc_wake: cfg!(windows),
            wake_from: "06:00".into(),
            suggestions: proactive::Preferences::default(),
            fallback_time: "12:00".into(),
            time: "07:30".into(),
            quiet: true,
            quiet_from: "23:00".into(),
            quiet_to: "07:30".into(),
            rules: Rules::default(),
        }
    }
}

fn clock(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

impl Settings {
    fn valid(&self) -> bool {
        [
            &self.time,
            &self.quiet_from,
            &self.quiet_to,
            &self.fallback_time,
            &self.wake_from,
        ]
        .into_iter()
        .all(|text| clock(text).is_some())
            && (!self.pc_wake
                || (clock(&self.wake_from) < clock(&self.fallback_time)
                    && clock(&self.wake_from).is_some_and(|v| v.hour() < 16)))
    }

    /// 조용한 시간인지. 자정을 넘는 구간도 된다.
    fn is_quiet(&self, now: NaiveTime) -> bool {
        let (Some(from), Some(to)) = (clock(&self.quiet_from), clock(&self.quiet_to)) else {
            return false;
        };
        self.quiet
            && if from <= to {
                (from..to).contains(&now)
            } else {
                now >= from || now < to
            }
    }
}

/// 남겨 둔 아침 보고 한 장.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// `YYYY-MM-DD`
    pub date: String,
    pub at: i64,
    pub headline: String,
    pub lines: Vec<String>,
    /// 보고에는 바로가기만 남긴다. 푸시와 지난 보고에 목표 내용은 복사하지 않는다.
    #[serde(default)]
    pub has_goal: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    settings: Settings,
    /// 최근 것이 앞.
    reports: Vec<Report>,
    alerted: Vec<String>,
    /// 바로 알리지 않고 다음 보고에 넣을 글.
    held: Vec<String>,
    wake: wake::Activity,
    deliveries: Vec<delivery::Delivery>,
    /// 휴대폰 서비스 워커가 알림을 띄웠다고 알려 온 기록. 최근 것이 앞.
    receipts: Vec<delivery::Receipt>,
    daily: proactive::Daily,
    suggestion: Option<Suggestion>,
}

impl Saved {
    /// 처음 보는 열쇠면 기억하고 `true`.
    fn first(&mut self, key: &str) -> bool {
        if self.alerted.iter().any(|old| old == key) {
            return false;
        }
        self.alerted.push(key.to_owned());
        let extra = self.alerted.len().saturating_sub(KEEP_ALERTED);
        self.alerted.drain(..extra);
        true
    }
}

#[derive(Debug, Serialize)]
pub struct Ask {
    session: SessionId,
    project_name: String,
    title: Option<String>,
    question: String,
    options: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Work {
    session: SessionId,
    project_name: String,
    title: String,
    activity: Option<String>,
    outcome: Option<TurnEndReason>,
    /// 진행 중이면 시작한 시각, 끝난 일이면 끝난 시각(Unix 밀리초).
    at: Option<u64>,
}

/// 오늘 일정이나 살펴본 것 한 줄. 누르면 `href`로 간다.
#[derive(Debug, Serialize)]
pub struct Line {
    /// `calendar` · `jobs` · `ledger` · `tokens`
    kind: &'static str,
    title: String,
    detail: String,
    href: &'static str,
}

#[derive(Debug, Default, Serialize)]
pub struct Overview {
    goal: Option<goals::Focus>,
    wake: Option<wake::Summary>,
    wake_at: Option<i64>,
    wake_pending: bool,
    suggestion: Option<Suggestion>,
    now: i64,
    /// 오늘 아침 보고를 남긴 시각.
    reported_at: Option<i64>,
    headline: String,
    asks: Vec<Ask>,
    /// 반영할지 골라야 하는 채용 메일. 누르면 구직 화면으로 간다.
    confirms: Vec<Line>,
    running: Vec<Work>,
    done: Vec<Work>,
    /// 사용자가 이 PC에서 직접 돌리는 Claude Code·Codex 세션. 보여 주기만 하고 알리지 않는다.
    coding: Vec<coding_watch::Session>,
    today: Vec<Line>,
    /// 오늘 남은 일정이 없을 때, 앞으로 가장 가까운 일정. 등록한 일정을 공휴일보다 먼저 고른다.
    next: Option<Line>,
    notes: Vec<Line>,
    /// 읽지 못한 기능. 화면에 알린다.
    problems: Vec<String>,
}

/// 보고에 넣을 것을 읽는 곳.
pub struct Sources {
    pub projects: Arc<ProjectService>,
    pub calendar: Arc<CalendarService>,
    pub ledger: Arc<::ledger::Ledger>,
    pub jobs: Arc<::jobs::JobService>,
    pub usage: Option<Arc<dyn UsageSource>>,
    /// Gmail에서 찾아 확인을 기다리는 제안. 설정에서 끄면 비어 있다.
    pub mail: Option<Arc<::mail::MailService>>,
    pub coding: Option<Arc<coding_watch::CodingWatch>>,
}

pub struct Brief {
    path: PathBuf,
    saved: Mutex<Saved>,
    sources: Sources,
    /// 마지막으로 읽은 계정 사용량. 화면을 열 때마다 다시 묻지 않는다.
    usages: Mutex<usage_watch::Watch>,
    /// 저장 파일이 없던 첫 실행인지. 그때 있던 것은 한꺼번에 알리지 않는다.
    fresh: bool,
}

impl Brief {
    pub fn open(path: PathBuf, sources: Sources) -> Self {
        let text = std::fs::read_to_string(&path).ok();
        let fresh = text.is_none();
        let saved = text
            .and_then(|text| {
                serde_json::from_str(&text)
                    .inspect_err(|error| {
                        tracing::warn!(%error, "cannot read the saved briefings; starting over");
                    })
                    .ok()
            })
            .unwrap_or_default();
        Self {
            path,
            saved: Mutex::new(saved),
            sources,
            usages: Mutex::default(),
            fresh,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Saved> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn store(&self, saved: &Saved) -> Result<(), String> {
        let text = serde_json::to_string_pretty(saved).map_err(|error| error.to_string())?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, &self.path))
            .map_err(|error| format!("보고 설정을 저장하지 못했습니다: {error}"))
    }

    /// 고치고, 바뀌었으면(`true`) 저장한다.
    fn edit(&self, change: impl FnOnce(&mut Saved) -> bool) {
        let mut saved = self.lock();
        if change(&mut saved)
            && let Err(error) = self.store(&saved)
        {
            tracing::warn!(%error, "failed to save the briefings");
        }
    }

    /// 화면에서 요청한 변경은 디스크 저장이 성공해야 적용한다.
    fn commit<T>(
        &self,
        change: impl FnOnce(&mut Saved) -> Result<T, &'static str>,
    ) -> Result<T, (StatusCode, String)> {
        let mut saved = self.lock();
        let mut next = saved.clone();
        let result =
            change(&mut next).map_err(|message| (StatusCode::CONFLICT, message.to_owned()))?;
        self.store(&next)
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error))?;
        *saved = next;
        Ok(result)
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// 지금 바로 알려도 되는 종류인지.
    fn now(&self, pick: impl Fn(&Rules) -> When) -> bool {
        let settings = self.settings();
        pick(&settings.rules) == When::Now && !settings.is_quiet(Local::now().time())
    }

    /// 지금이 조용한 시간인지. 자동으로 사이트를 읽는 일도 이때는 쉰다.
    pub fn quiet_now(&self) -> bool {
        self.settings().is_quiet(Local::now().time())
    }

    /// 하루 정산을 쓰자마자 알릴지.
    pub fn ledger_now(&self) -> bool {
        self.now(|rules| rules.ledger)
    }

    /// 답을 기다리는 대화와 진행 중인 대화.
    fn work(&self) -> Result<(Vec<Ask>, Vec<Work>), String> {
        let projects = self
            .sources
            .projects
            .list()
            .map_err(|error| error.to_string())?;
        let name_of = |id: &ProjectId| {
            projects
                .iter()
                .find(|project| &project.id == id)
                .map(|project| project.name.clone())
                .unwrap_or_default()
        };
        let (mut asks, mut running) = (Vec::new(), Vec::new());
        for item in self
            .sources
            .projects
            .glance()
            .map_err(|error| error.to_string())?
        {
            // Peter 대화 자신은 Peter 섹션의 대화에 보이므로 보고에서 뺀다.
            if projects
                .iter()
                .any(|project| project.is_chief && project.coordinator.as_ref() == Some(&item.session))
            {
                continue;
            }
            let project_name = name_of(&item.project);
            match item.decision {
                Some((question, options)) => asks.push(Ask {
                    session: item.session,
                    project_name,
                    title: item.title,
                    question,
                    options,
                }),
                None => running.push(Work {
                    title: item.title.unwrap_or_else(|| format!("{project_name} 대화")),
                    session: item.session,
                    project_name,
                    activity: item.activity,
                    outcome: None,
                    at: item.since,
                }),
            }
        }
        Ok((asks, running))
    }

    /// `since`(Unix 밀리초) 뒤에 끝난 스레드. 최근 것부터.
    fn done(&self, since: i64) -> Result<Vec<Work>, String> {
        let service = &self.sources.projects;
        let sessions = service.sessions().map_err(|error| error.to_string())?;
        let projects = service.list().map_err(|error| error.to_string())?;
        let since = u64::try_from(since).unwrap_or_default();
        let mut list: Vec<Work> = service
            .links()
            .into_iter()
            .filter(|link| link.role == ProjectRole::Thread && link.pending.is_none())
            .filter_map(|link| {
                let session = sessions.get(&link.session)?;
                let (at, reason) = session.log().last_finish().filter(|(at, _)| *at >= since)?;
                if session.is_running()
                    || (!link.resolved && session.log().open_decision().is_some())
                {
                    return None;
                }
                Some(Work {
                    title: session.meta().title.unwrap_or_else(|| "스레드".into()),
                    project_name: projects
                        .iter()
                        .find(|project| project.id == link.project)
                        .map(|project| project.name.clone())
                        .unwrap_or_default(),
                    session: link.session,
                    activity: None,
                    outcome: Some(reason),
                    at: Some(at),
                })
            })
            .collect();
        list.sort_by_key(|item| std::cmp::Reverse(item.at));
        list.truncate(MAX_DONE);
        Ok(list)
    }

    /// 내일부터 두 달 안에서 가장 가까운 일정. 직접 등록한 일정이 있으면 공휴일은 건너뛴다.
    fn next_event(&self, now: DateTime<Local>) -> Result<Option<Line>, String> {
        let today = now.date_naive();
        let from = day_start(today + Days::new(1));
        let to = day_start(today + Days::new(NEXT_DAYS));
        let service = &self.sources.calendar;
        let holidays: Vec<_> = service
            .calendars()
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|view| is_holiday(&view.calendar))
            .map(|view| view.calendar.id)
            .collect();
        let mut found: Vec<_> = service
            .list_events(from, to, &EventFilter::default())
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter_map(|event| Some((starts_at(&event)?, event)))
            .collect();
        found.sort_by_key(|(at, _)| *at);
        let pick = found
            .iter()
            .position(|(_, event)| !holidays.contains(&event.calendar_id))
            .unwrap_or(0);
        let Some((at, event)) = found.into_iter().nth(pick) else {
            return Ok(None);
        };
        let date = DateTime::from_timestamp_millis(at)
            .map_or(today, |at| at.with_timezone(&Local).date_naive());
        let ahead = (date - today).num_days();
        let weekday = ["월", "화", "수", "목", "금", "토", "일"]
            [date.weekday().num_days_from_monday() as usize];
        let when = format!("{}월 {}일({weekday})", date.month(), date.day());
        let title = match DateTime::from_timestamp_millis(at) {
            Some(start) if !event.all_day => format!(
                "{when} {} {}",
                start.with_timezone(&Local).format("%H:%M"),
                event.title
            ),
            _ => format!("{when} {}", event.title),
        };
        Ok(Some(Line {
            kind: "calendar",
            title,
            detail: if ahead == 1 { "내일".into() } else { format!("{ahead}일 뒤") },
            href: "#calendar",
        }))
    }

    /// 오늘 남은 일정.
    fn events(&self, now: DateTime<Local>) -> Result<Vec<Line>, String> {
        let end = day_start(now.date_naive() + Days::new(1));
        let events = self
            .sources
            .calendar
            .list_events(now.timestamp_millis(), end, &EventFilter::default())
            .map_err(|error| error.to_string())?;
        Ok(events
            .into_iter()
            .map(|event| Line {
                kind: "calendar",
                detail: if !event.location.is_empty() {
                    event.location
                } else if event.all_day {
                    "종일".into()
                } else {
                    "일정".into()
                },
                title: match DateTime::parse_from_rfc3339(&event.start) {
                    Ok(start) if !event.all_day => format!(
                        "{} {}",
                        start.with_timezone(&Local).format("%H:%M"),
                        event.title
                    ),
                    _ => event.title,
                },
                href: "#calendar",
            })
            .collect())
    }

    fn overview(&self) -> Overview {
        let now = Local::now();
        let today = now.date_naive();
        let mut problems = Vec::new();
        let mut note = |name: &str, error: String| {
            tracing::warn!(%error, name, "a part of the briefing could not be read");
            problems.push(format!("{name} 자료를 읽지 못했어요"));
        };
        let (asks, running) = self.work().unwrap_or_else(|error| {
            note("프로젝트", error);
            Default::default()
        });
        let night = day_start(today) - i64::from(24 - NIGHT_HOUR) * 3_600_000;
        let done = self.done(night).unwrap_or_else(|error| {
            note("끝난 일", error);
            Vec::new()
        });
        let coding = self
            .sources
            .coding
            .as_ref()
            .map(|coding| coding.sessions(night))
            .unwrap_or_default();
        let mut lines = self.events(now).unwrap_or_else(|error| {
            note("캘린더", error);
            Vec::new()
        });
        let mut notes = Vec::new();
        match self.sources.ledger.reports(1) {
            Ok(reports) => notes.extend(
                reports
                    .first()
                    .filter(|report| today.pred_opt().map(day).as_deref() == Some(&report.date))
                    .map(|report| ledger_line(&report.facts)),
            ),
            Err(error) => note("가계부", error),
        }
        match self.sources.jobs.store().overview() {
            Ok(jobs) => {
                lines.extend(deadlines(&jobs, today));
                notes.extend(silent_line(&jobs));
            }
            Err(error) => note("구직", error),
        }
        let next = if lines.is_empty() {
            self.next_event(now).unwrap_or_else(|error| {
                note("캘린더", error);
                None
            })
        } else {
            None
        };
        let mut confirms = Vec::new();
        match self.sources.mail.as_ref().map(|mail| mail.for_brief()) {
            Some(Ok(found)) => {
                for item in &found {
                    if item.target == "ledger" {
                        notes.push(mail_line(item));
                    } else {
                        confirms.push(mail_line(item));
                    }
                }
            }
            Some(Err(error)) => note("메일", error),
            None => {}
        }
        notes.extend(usage_line(&self.last_usages()));
        let goal = goals::focus(&self.path, today).unwrap_or_else(|_| {
            problems.push("목표를 읽지 못했어요. 목표 관리에서 다시 확인해 주세요.".into());
            None
        });
        let saved = self.lock();
        let reported_at = saved
            .reports
            .first()
            .filter(|report| report.date == day(today))
            .map(|report| report.at);
        let wake = saved.wake.summary(&saved.settings, now);
        let wake_at = wake.as_ref().and_then(|v| v.at);
        let wake_pending = wake.as_ref().is_some_and(|v| v.pending);
        let suggestion = saved.current_suggestion(now.timestamp_millis());
        drop(saved);
        Overview {
            goal,
            wake,
            wake_at,
            wake_pending,
            now: now.timestamp_millis(),
            suggestion,
            reported_at,
            headline: headline(asks.len() + confirms.len(), running.len(), lines.len()),
            asks,
            confirms,
            running,
            done,
            coding,
            today: lines,
            next,
            notes,
            problems,
        }
    }

    fn last_usages(&self) -> Vec<AccountUsage> {
        self.usages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .latest
            .clone()
    }

    /// 계정 사용량을 다시 읽는다. 늦거나 실패하면 앞서 읽은 값을 둔다.
    async fn read_usages(&self) {
        let Some(source) = &self.sources.usage else {
            return;
        };
        if let Ok(next) = tokio::time::timeout(USAGE_WAIT, source.usages()).await {
            self.usages
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .record(Local::now().timestamp_millis(), next);
        }
    }

    /// 아침 보고를 쓸 때면 쓴다. 푸시할 글을 돌려준다.
    fn report_if_due(&self, now: DateTime<Local>) -> Option<PushMessage> {
        let saved = self.lock();
        let settings = saved.settings.clone();
        let at = saved.wake.report_time(&settings, now)?;
        let date = day(now.date_naive());
        let written = saved
            .reports
            .first()
            .is_some_and(|report| report.date >= date);
        if !settings.enabled || now.time() < at || written {
            return None;
        }
        drop(saved);
        let view = self.overview();
        let late = now.time().signed_duration_since(at).num_hours() >= LATE_HOURS;
        let mut report = None;
        self.edit(|saved| {
            if saved.settings != settings
                || saved.reports.first().is_some_and(|r| r.date >= date)
                || saved
                    .wake
                    .report_time(&settings, now)
                    .is_none_or(|due| now.time() < due)
            {
                return false;
            }
            let held = std::mem::take(&mut saved.held);
            // 보고에 든 질문은 다시 알리지 않는다.
            for ask in &view.asks {
                saved.first(&ask_key(&ask.session, &ask.question));
            }
            let mut lines = report_lines(&view, held, &settings.rules);
            if settings.pc_wake {
                if let Some(wake) = view
                    .wake_at
                    .and_then(|ms| Local.timestamp_millis_opt(ms).single())
                {
                    let source = if view.wake.as_ref().is_some_and(|w| w.manual) {
                        "직접 기록한 기상 시각"
                    } else {
                        "PC 활동 기준 기상 추정"
                    };
                    lines.push(format!("{source} · {}", wake.format("%H:%M")));
                } else {
                    lines.push("PC 활동이 확인되지 않아 예비 시각에 보고했어요.".into());
                }
            }
            if !late {
                saved.morning_card(&view, now);
            }
            let next = Report {
                has_goal: view.goal.is_some(),
                date,
                at: now.timestamp_millis(),
                headline: morning_headline(&view, &settings.rules),
                lines,
            };
            saved.reports.insert(0, next.clone());
            saved.reports.truncate(KEEP_REPORTS);
            report = Some(next);
            true
        });
        report.filter(|_| !late).map(|report| {
            // 푸시는 한눈에 읽히게 요약만 보낸다. 줄마다 풀어 쓴 내용은 Peter 탭에 있다.
            push(
                "아침 보고".into(),
                &report.headline,
                "peter-brief".into(),
                "/#peter".into(),
            )
        })
    }

    /// 바로 알릴 것들. 조용한 시간에는 미뤄 두고, 끝난 뒤에도 남아 있으면 그때 알린다.
    fn due_alerts(&self, usages: &[AccountUsage]) -> Vec<PushMessage> {
        let mut found: Vec<(String, PushMessage)> = Vec::new();
        if self.now(|rules| rules.ask) {
            found.extend(self.ask_alerts());
        }
        let deadline = self.now(|rules| rules.deadline);
        let silent = self.now(|rules| rules.silent);
        if (deadline || silent)
            && let Ok(jobs) = self.sources.jobs.store().overview()
        {
            let tomorrow = day(Local::now().date_naive() + Days::new(1));
            for item in &jobs.applications {
                if deadline
                    && item.status == ::jobs::Status::Candidate
                    && item.deadline.as_deref() == Some(tomorrow.as_str())
                {
                    let key = format!("deadline:{}:{tomorrow}", item.id);
                    let message = push(
                        format!("내일 지원 마감 · {}", item.company),
                        item.title.as_deref().unwrap_or("아직 지원 전이에요"),
                        key.clone(),
                        "/#jobs".into(),
                    );
                    found.push((key, message));
                }
                if silent && jobs.silent.contains(&item.id) {
                    let key = format!("silent:{}", item.id);
                    let message = push(
                        format!("2주째 답이 없어요 · {}", item.company),
                        "지원 상태를 확인해 보세요",
                        key.clone(),
                        "/#jobs".into(),
                    );
                    found.push((key, message));
                }
            }
        }
        // 구직: 로그인이 풀린 사이트(하루 한 번), 메일로 자동 반영한 통과·면접 소식.
        if let Ok(jobs) = self.sources.jobs.store().overview() {
            let today = day(Local::now().date_naive());
            if self.now(|rules| rules.ask) {
                for ask in jobs.asks.iter().filter(|ask| ask.kind == "login") {
                    let key = format!("{}:{today}", ask.key);
                    found.push((key.clone(), push("구직 사이트 로그인".into(), &ask.title, key, "/#jobs".into())));
                }
            }
            if self.now(|rules| rules.mail) {
                for done in jobs.done.iter().filter(|done| {
                    done.actor != "peter" && (done.text.ends_with("→ 서류통과") || done.text.ends_with("→ 면접"))
                }) {
                    let company = done.company.clone().unwrap_or_default();
                    let key = format!("jobs-done:{}:{}", done.application_id.unwrap_or_default(), done.text);
                    let title = if done.text.ends_with("→ 면접") { "면접으로 바꿨어요" } else { "서류 통과로 바꿨어요" };
                    found.push((key.clone(), push(format!("{title} · {company}"), "Peter가 지원 기록에 반영했어요", key, "/#jobs".into())));
                }
            }
        }
        if self.now(|rules| rules.failure) {
            for usage in usages.iter().filter(|usage| usage.limit_reached.is_some()) {
                let provider = provider_name(usage);
                let resets = usage.primary.as_ref().and_then(|window| window.resets_at);
                let body = resets.map_or_else(
                    || "풀릴 때까지 이 모델은 쓰지 못해요".to_owned(),
                    |at| format!("{}에 풀려요", reset_day(at)),
                );
                let message = push(
                    format!("{provider} 사용 한도에 걸렸어요"),
                    &body,
                    format!("limit-{provider}"),
                    "/#peter".into(),
                );
                found.push((
                    format!("limit:{provider}:{}", resets.unwrap_or_default()),
                    message,
                ));
            }
        }
        // 처음 연결하면 여러 통이 한꺼번에 나오므로 한 알림으로 묶는다.
        let mail = if self.now(|rules| rules.mail) {
            self.sources
                .mail
                .as_ref()
                .and_then(|mail| mail.for_brief().ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut messages = Vec::new();
        self.edit(|saved| {
            let new: Vec<_> = mail
                .iter()
                .filter(|item| saved.first(&format!("mail:{}", item.id)))
                .collect();
            if let Some(first) = new.first() {
                let (title, body) = if new.len() == 1 {
                    (format!("메일 · {}", first.title), first.body.clone())
                } else {
                    let shown: Vec<&str> = new.iter().take(3).map(|item| item.title.as_str()).collect();
                    let more = new.len() - shown.len();
                    let mut body = shown.join("\n");
                    if more > 0 {
                        body.push_str(&format!("\n외 {more}건"));
                    }
                    (format!("메일에서 확인할 것 {}건", new.len()), body)
                };
                let url = if first.target == "ledger" {
                    "/#ledger"
                } else {
                    "/#jobs"
                };
                messages.push(push(title, &body, "peter-mail".into(), url.into()));
            }
            for (key, message) in found {
                if saved.first(&key) {
                    messages.push(message);
                }
            }
            !messages.is_empty()
        });
        messages
    }

    /// 답을 기다리는 질문. 보고 있는 대화의 질문은 이미 본 것으로 친다.
    fn ask_alerts(&self) -> Vec<(String, PushMessage)> {
        let sessions = self.sources.projects.sessions().ok();
        let mut alerts = Vec::new();
        for ask in self.work().map(|(asks, _)| asks).unwrap_or_default() {
            let key = ask_key(&ask.session, &ask.question);
            let watched = sessions
                .and_then(|sessions| sessions.get(&ask.session))
                .is_some_and(|session| session.is_watched());
            if watched {
                self.edit(|saved| saved.first(&key));
                continue;
            }
            let message = push(
                format!(
                    "답이 필요해요 · {}",
                    ask.title.as_deref().unwrap_or(&ask.project_name)
                ),
                &ask.question,
                format!("ask-{}", ask.session),
                format!("/?session={}", ask.session),
            );
            alerts.push((key, message));
        }
        alerts
    }

    /// 아침 보고와 바로 알림을 보낸다. 끝나지 않는다.
    pub async fn run(
        self: Arc<Self>,
        push: Option<Arc<PushService>>,
        idle_ms: fn() -> Option<u32>,
    ) {
        if self.fresh {
            // 처음 켰을 때 이미 있던 질문·지원을 한꺼번에 알리지 않는다.
            let asks = self.work().map(|(asks, _)| asks).unwrap_or_default();
            let silent = self
                .sources
                .jobs
                .store()
                .overview()
                .map(|jobs| jobs.silent)
                .unwrap_or_default();
            self.edit(|saved| {
                for ask in &asks {
                    saved.first(&ask_key(&ask.session, &ask.question));
                }
                for id in silent {
                    saved.first(&format!("silent:{id}"));
                }
                true
            });
        }
        let mut outbox = delivery::Outbox::default();
        let mut tick = 0_u64;
        loop {
            if tick.is_multiple_of(USAGE_TICKS) {
                self.read_usages().await;
            }
            tick += 1;
            tokio::time::sleep(TICK).await;
            let now = Local::now();
            self.sample_pc(now, idle_ms);
            let mut messages: Vec<_> = self.report_if_due(now).into_iter().collect();
            messages.extend(self.due_alerts(&self.last_usages()));
            if messages.is_empty() && tick % 3 == 1 {
                messages.extend(self.suggest(Local::now()));
            }
            outbox.dispatch(&self, push.as_deref(), &messages).await;
        }
    }
}

impl AlertGate for Brief {
    /// 턴이 끝난 알림을 규칙대로 거른다. 미룬 실패는 다음 보고에 넣는다.
    fn allow(&self, notice: &TurnNotice) -> bool {
        let completed = notice.reason == TurnEndReason::Completed;
        let asking = completed
            && self
                .sources
                .projects
                .sessions()
                .ok()
                .and_then(|sessions| sessions.get(&notice.session))
                .is_some_and(|session| session.log().open_decision().is_some());
        if asking {
            // 질문은 `due_alerts`가 알린다.
            return false;
        }
        let pick = |rules: &Rules| if completed { rules.done } else { rules.failure };
        if self.now(pick) {
            return true;
        }
        if !completed
            && notice.reason != TurnEndReason::Cancelled
            && pick(&self.settings().rules) != When::Off
        {
            let line = format!("작업 실패: {}", notice.title.as_deref().unwrap_or("대화"));
            self.edit(|saved| {
                let new = !saved.held.contains(&line);
                if new {
                    saved.held.push(line);
                }
                new
            });
        }
        false
    }
}

fn ask_key(session: &SessionId, question: &str) -> String {
    format!("ask:{session}:{question}")
}

fn push(title: String, body: &str, tag: String, url: String) -> PushMessage {
    let words = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = if words.chars().count() > BODY_CHARS {
        words.chars().take(BODY_CHARS).collect::<String>() + "…"
    } else {
        words
    };
    PushMessage {
        title,
        body,
        tag,
        url,
    }
}

/// 공휴일 캘린더인지(읽기 전용이고 이름이나 Google ID에 공휴일 표시가 있다).
fn is_holiday(calendar: &::domain::calendar::Calendar) -> bool {
    !calendar.access.writable()
        && (calendar.name.contains("공휴일")
            || calendar.name.to_lowercase().contains("holiday")
            || calendar
                .remote_id
                .as_deref()
                .is_some_and(|id| id.contains("holiday")))
}

/// 일정 시작 시각(Unix 밀리초).
fn starts_at(event: &::domain::calendar::EventView) -> Option<i64> {
    if event.all_day {
        let date = NaiveDate::parse_from_str(&event.start, "%Y-%m-%d").ok()?;
        Some(day_start(date))
    } else {
        Some(DateTime::parse_from_rfc3339(&event.start).ok()?.timestamp_millis())
    }
}

fn day(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

fn mail_line(item: &::mail::SuggestionView) -> Line {
    Line {
        kind: "mail",
        title: item.title.clone(),
        detail: item.body.clone(),
        href: if item.target == "ledger" {
            "#ledger"
        } else {
            "#jobs"
        },
    }
}

/// 그날 0시의 Unix 밀리초.
fn day_start(date: NaiveDate) -> i64 {
    Local
        .from_local_datetime(&date.and_time(NaiveTime::MIN))
        .earliest()
        .map_or(0, |at| at.timestamp_millis())
}

fn headline(asks: usize, running: usize, today: usize) -> String {
    match (asks, running, today) {
        (0, 0, 0) => "지금은 답하실 것도, 오늘 남은 일정도 없어요.".into(),
        (0, 0, today) => format!("답하실 것은 없어요. 챙길 일정이 {today}개 있어요."),
        (0, running, _) => format!("답하실 것은 없어요. {running}개를 진행하고 있어요."),
        (asks, 0, _) => format!("답해 주실 것이 {asks}개 있어요."),
        (asks, running, _) => {
            format!("답해 주실 것이 {asks}개 있고, {running}개를 진행하고 있어요.")
        }
    }
}

impl Work {
    fn needs_review(&self) -> bool {
        !matches!(
            self.outcome,
            None | Some(TurnEndReason::Completed | TurnEndReason::Cancelled)
        )
    }

    fn report_label(&self) -> &'static str {
        match self.outcome {
            Some(TurnEndReason::Completed) => "응답 완료",
            Some(TurnEndReason::Cancelled) => "취소",
            Some(TurnEndReason::MaxIterations | TurnEndReason::MaxTokens) => "한도 중단",
            Some(TurnEndReason::Refusal) => "요청 거절",
            Some(TurnEndReason::Error) => "오류",
            None => "진행 중",
        }
    }
}

fn morning_headline(view: &Overview, rules: &Rules) -> String {
    let mut parts = Vec::new();
    if rules.ask != When::Off && !view.asks.is_empty() {
        parts.push(format!("결정 대기 {}건", view.asks.len()));
    }
    let interrupted = view.done.iter().filter(|item| item.needs_review()).count();
    let completed = view
        .done
        .iter()
        .filter(|item| item.outcome == Some(TurnEndReason::Completed))
        .count();
    if rules.failure != When::Off && interrupted > 0 {
        parts.push(format!("중단된 작업 {interrupted}건"));
    }
    if rules.done != When::Off && completed > 0 {
        parts.push(format!("응답 완료 {completed}건"));
    }
    if !view.running.is_empty() {
        parts.push(format!("진행 중 {}건", view.running.len()));
    }
    let events = view.today.iter().filter(|l| l.kind == "calendar").count();
    let jobs = view.today.iter().filter(|l| l.kind == "jobs").count();
    if events > 0 {
        parts.push(format!("오늘 일정 {events}건"));
    }
    if jobs > 0 && rules.deadline != When::Off {
        parts.push(format!("지원 마감 {jobs}곳"));
    }
    if rules.mail != When::Off && !view.confirms.is_empty() {
        parts.push(format!("확인할 메일 {}건", view.confirms.len()));
    }
    if !view.problems.is_empty() {
        parts.push("일부 자료 확인 필요".into());
    }
    if parts.is_empty() {
        "오늘은 급히 확인할 일정이나 작업이 없어요.".into()
    } else {
        parts.join(" · ")
    }
}

fn report_lines(view: &Overview, held: Vec<String>, rules: &Rules) -> Vec<String> {
    let mut lines: Vec<String> = view
        .asks
        .iter()
        .filter(|_| rules.ask != When::Off)
        .map(|ask| format!("답 필요: {} ({})", ask.question, ask.project_name))
        .collect();
    if rules.mail != When::Off {
        lines.extend(
            view.confirms
                .iter()
                .map(|line| format!("확인 필요: {} ({})", line.title, line.detail)),
        );
    }
    if rules.failure != When::Off {
        lines.extend(held);
    }
    lines.extend(
        view.done
            .iter()
            .filter(|item| {
                if item.needs_review() {
                    rules.failure != When::Off
                } else {
                    rules.done != When::Off
                }
            })
            .map(|item| format!("{} · {}", item.report_label(), item.title)),
    );
    lines.extend(
        view.today
            .iter()
            .filter(|line| line.kind != "jobs" || rules.deadline != When::Off)
            .map(|line| line.title.clone()),
    );
    lines.extend(
        view.notes
            .iter()
            .filter(|line| match line.kind {
                "ledger" => rules.ledger != When::Off,
                "jobs" => rules.silent != When::Off,
                "mail" => rules.mail != When::Off,
                "tokens" => rules.failure != When::Off,
                _ => true,
            })
            .map(|line| format!("{} ({})", line.title, line.detail)),
    );
    lines
}

fn ledger_line(facts: &::ledger::Facts) -> Line {
    let mut detail = match facts.average {
        Some(average) if facts.spent > average => {
            format!("평소보다 {} 많아요", ::ledger::won(facts.spent - average))
        }
        Some(average) if facts.spent < average => {
            format!("평소보다 {} 적어요", ::ledger::won(average - facts.spent))
        }
        Some(_) => "평소만큼 썼어요".into(),
        None => format!("결제 {}건", facts.count),
    };
    if facts.suspect_count > 0 {
        detail.push_str(&format!(" · 확인할 결제 {}건", facts.suspect_count));
    }
    if !facts.unread.is_empty() {
        detail = format!("삼성카드 채팅방을 읽지 못한 시간이 있어 결제가 빠졌을 수 있어요 · {detail}");
    }
    Line {
        kind: "ledger",
        title: if facts.count == 0 && !facts.unread.is_empty() {
            "어제 결제는 확인 필요해요".into()
        } else if facts.count == 0 {
            "어제는 결제가 없었어요".into()
        } else {
            format!("어제 {}", ::ledger::won(facts.spent))
        },
        detail,
        href: "#ledger",
    }
}

/// 오늘과 내일 마감하는, 아직 지원하지 않은 곳.
fn deadlines(jobs: &::jobs::Overview, today: NaiveDate) -> Vec<Line> {
    let days = [("오늘", day(today)), ("내일", day(today + Days::new(1)))];
    days.iter()
        .flat_map(|(when, date)| {
            jobs.applications
                .iter()
                .filter(move |item| {
                    item.status == ::jobs::Status::Candidate
                        && item.deadline.as_deref() == Some(date.as_str())
                })
                .map(move |item| Line {
                    kind: "jobs",
                    title: format!("{when} 마감 · {}", item.company),
                    detail: if item.draft {
                        "작성 중이에요".into()
                    } else {
                        "아직 지원 전이에요".into()
                    },
                    href: "#jobs",
                })
        })
        .collect()
}

fn silent_line(jobs: &::jobs::Overview) -> Option<Line> {
    let companies: Vec<_> = jobs
        .applications
        .iter()
        .filter(|item| jobs.silent.contains(&item.id))
        .map(|item| item.company.as_str())
        .collect();
    if companies.is_empty() {
        return None;
    }
    let shown = companies
        .iter()
        .take(2)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    Some(Line {
        kind: "jobs",
        title: format!("2주 넘게 답 없는 곳 {}곳", companies.len()),
        detail: if companies.len() > 2 {
            format!("{shown} 외 {}곳", companies.len() - 2)
        } else {
            shown
        },
        href: "#jobs",
    })
}

fn provider_name(usage: &AccountUsage) -> String {
    match usage.provider.as_deref() {
        Some("claude") => "Claude".into(),
        Some("gemini") => "Gemini".into(),
        Some("codex") => "Codex".into(),
        Some(other) => other.to_owned(),
        None => "모델".into(),
    }
}

/// `토요일 14:00`처럼 한도가 풀리는 때.
fn reset_day(at: u64) -> String {
    i64::try_from(at)
        .ok()
        .and_then(|at| Local.timestamp_opt(at, 0).earliest())
        .map_or_else(String::new, |at| {
            format!(
                "{}요일 {:02}:{:02}",
                WEEKDAYS[at.weekday().num_days_from_monday() as usize],
                at.hour(),
                at.minute()
            )
        })
}

/// 가장 많이 찬 한도.
fn usage_line(usages: &[AccountUsage]) -> Option<Line> {
    let (usage, window) = usages
        .iter()
        .flat_map(|usage| {
            [&usage.primary, &usage.secondary]
                .into_iter()
                .flatten()
                .map(move |window| (usage, window))
        })
        .max_by(|a, b| a.1.used_percent.total_cmp(&b.1.used_percent))?;
    let span = match window.window_minutes {
        Some(10_080) => "주간 ".to_owned(),
        Some(minutes) if minutes % 60 == 0 => format!("{}시간 ", minutes / 60),
        _ => String::new(),
    };
    Some(Line {
        kind: "tokens",
        title: format!(
            "{} {span}{:.0}% 사용",
            provider_name(usage),
            window.used_percent
        ),
        detail: window.resets_at.map_or_else(
            || "계정 사용량".into(),
            |at| format!("{}에 다시 채워져요", reset_day(at)),
        ),
        href: "#tokens",
    })
}

/// Peter 탭 한 장.
pub async fn view(State(state): State<AppState>) -> Json<Overview> {
    Json(state.brief.overview())
}

/// 지난 아침 보고. 최근 것부터.
pub async fn reports(State(state): State<AppState>) -> Json<Vec<Report>> {
    Json(state.brief.lock().reports.clone())
}

pub async fn settings(State(state): State<AppState>) -> Json<Settings> {
    Json(state.brief.settings())
}

pub async fn set_settings(State(state): State<AppState>, Json(next): Json<Settings>) -> Response {
    if !next.valid() {
        return (
            StatusCode::BAD_REQUEST,
            "시각은 HH:MM으로 입력하고 감지 시작을 예비 보고보다 앞에 설정해 주세요.",
        )
            .into_response();
    }
    if let Err(error) = state.brief.commit(|saved| {
        if !next.pc_wake || !next.enabled {
            saved.wake = wake::Activity::default();
        }
        saved.drop_disabled_suggestion(&next);
        saved.settings = next.clone();
        Ok(())
    }) {
        return error.into_response();
    }
    Json(next).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> NaiveTime {
        clock(text).unwrap()
    }

    #[test]
    fn quiet_hours_cross_midnight() {
        let settings = Settings::default();
        assert!(settings.is_quiet(at("23:00")));
        assert!(settings.is_quiet(at("03:00")));
        assert!(!settings.is_quiet(at("07:30")));
        assert!(!settings.is_quiet(at("12:00")));
        let daytime = Settings {
            quiet_from: "09:00".into(),
            quiet_to: "18:00".into(),
            ..Settings::default()
        };
        assert!(daytime.is_quiet(at("12:00")));
        assert!(!daytime.is_quiet(at("20:00")));
        let off = Settings {
            quiet: false,
            ..daytime
        };
        assert!(!off.is_quiet(at("12:00")));
    }

    #[test]
    fn rejects_a_broken_time() {
        assert!(Settings::default().valid());
        let broken = Settings {
            time: "25:00".into(),
            ..Settings::default()
        };
        assert!(!broken.valid());
    }

    #[test]
    fn alerts_once_and_forgets_the_oldest() {
        let mut saved = Saved::default();
        assert!(saved.first("a"));
        assert!(!saved.first("a"));
        for index in 0..KEEP_ALERTED {
            saved.first(&index.to_string());
        }
        assert_eq!(saved.alerted.len(), KEEP_ALERTED);
        assert!(saved.first("a"));
    }

    #[test]
    fn old_settings_keep_the_defaults_for_new_rules() {
        let saved: Saved =
            serde_json::from_str(r#"{"settings":{"time":"08:00","rules":{"done":"now"}}}"#)
                .unwrap();
        assert_eq!(saved.settings.time, "08:00");
        let rules = Rules {
            done: When::Now,
            ..Rules::default()
        };
        assert_eq!(saved.settings.rules, rules);
        assert!(saved.settings.enabled);
    }

    #[test]
    fn the_report_follows_the_rules() {
        let line = |kind, title: &str| Line {
            kind,
            title: title.into(),
            detail: "d".into(),
            href: "#",
        };
        let view = Overview {
            goal: None,
            wake: None,
            wake_at: None,
            wake_pending: false,
            now: 0,
            suggestion: None,
            reported_at: None,
            headline: String::new(),
            asks: Vec::new(),
            confirms: Vec::new(),
            running: Vec::new(),
            done: Vec::new(),
            coding: Vec::new(),
            today: vec![line("calendar", "11:00 치과")],
            next: None,
            notes: vec![
                line("ledger", "어제 1,000원"),
                line("jobs", "답 없는 곳 1곳"),
            ],
            problems: Vec::new(),
        };
        let rules = Rules {
            ledger: When::Off,
            ..Rules::default()
        };
        assert_eq!(
            report_lines(&view, vec!["작업 실패: 빌드".into()], &rules),
            ["작업 실패: 빌드", "11:00 치과", "답 없는 곳 1곳 (d)"]
        );
    }
}
