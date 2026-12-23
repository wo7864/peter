//! 하루 정산: 서울 자정마다 어제 지출을 모델로 분석해 남기고 푸시로 알린다. 놓친 날은 서버가 켜질 때 따라잡는다.

use std::{sync::Arc, time::Duration};

use agent::{PushService, SessionManager};
use async_trait::async_trait;
use chrono::NaiveDate;
use domain::{event::AgentEvent, push::PushMessage};
use ledger::{Analyst, Ledger, Report, seoul_today};
use tokio::sync::Mutex;

use crate::Brief;

/// 새 정산이 필요한지 살피는 간격.
const CHECK: Duration = Duration::from_secs(30);
/// 모델이 분석을 쓰는 걸 기다리는 최대 시간.
const WAIT: Duration = Duration::from_secs(5 * 60);
/// 자정 직전 알림까지 읽어 오는 데 쓰는 최대 시간.
const SCAN_WAIT: Duration = Duration::from_secs(120);
/// 푸시 본문의 최대 글자 수.
const BODY_CHARS: usize = 110;

/// 정산을 하나씩만 쓴다(자정 정산과 직접 만들기가 겹쳐도 모델을 두 번 부르지 않게).
static BUSY: Mutex<()> = Mutex::const_new(());

/// 가계부 대화와 같은 모델로 분석 글을 쓴다.
pub struct SessionAnalyst(pub Arc<SessionManager>);

#[async_trait]
impl Analyst for SessionAnalyst {
    async fn write(&self, prompt: String) -> Result<String, String> {
        let sessions = &self.0;
        let session = sessions.create_ledger().map_err(|error| error.to_string())?;
        let id = session.id().clone();
        session.set_title("가계부 하루 정산");
        session.send(prompt);
        let started = tokio::time::Instant::now();
        let result = loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let events = sessions.saved_events(&id).unwrap_or_default();
            if events.iter().any(|entry| matches!(entry.event, AgentEvent::TurnFinished { .. })) {
                if let Some(message) = events.iter().find_map(|entry| match &entry.event {
                    AgentEvent::Error { message } => Some(message.clone()),
                    _ => None,
                }) {
                    break Err(message);
                }
                break Ok(events
                    .iter()
                    .filter_map(|entry| match &entry.event {
                        AgentEvent::TextDelta { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>());
            }
            if started.elapsed() > WAIT {
                session.cancel();
                break Err("분석이 너무 오래 걸려 멈췄습니다".to_owned());
            }
        };
        if let Err(error) = sessions.delete(&id, true) {
            tracing::warn!(%error, "failed to remove the settlement conversation");
        }
        result
    }
}

/// 메일 분류(애매한 메일)를 도구 없는 전용 대화로 한 번 묻는다.
pub struct SessionJudge(pub Arc<SessionManager>);

#[async_trait]
impl mail::Judge for SessionJudge {
    async fn judge(&self, prompt: String) -> Result<String, String> {
        let sessions = &self.0;
        let session = sessions.create_mail().map_err(|error| error.to_string())?;
        let id = session.id().clone();
        session.set_title("메일 분류");
        session.send(prompt);
        let started = tokio::time::Instant::now();
        let result = loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let events = sessions.saved_events(&id).unwrap_or_default();
            if events.iter().any(|entry| matches!(entry.event, AgentEvent::TurnFinished { .. })) {
                if let Some(message) = events.iter().find_map(|entry| match &entry.event {
                    AgentEvent::Error { message } => Some(message.clone()),
                    _ => None,
                }) {
                    break Err(message);
                }
                break Ok(events
                    .iter()
                    .filter_map(|entry| match &entry.event {
                        AgentEvent::TextDelta { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>());
            }
            if started.elapsed() > WAIT {
                session.cancel();
                break Err("분류가 너무 오래 걸려 멈췄습니다".to_owned());
            }
        };
        if let Err(error) = sessions.delete(&id, true) {
            tracing::warn!(%error, "failed to remove the mail conversation");
        }
        result
    }
}

/// 하루를 정산해 남기고(`overwrite`면 다시 쓰고), 새로 남겼으면 푸시로 알린다.
pub async fn generate(
    ledger: &Arc<Ledger>,
    sessions: &Arc<SessionManager>,
    push: Option<&Arc<PushService>>,
    date: NaiveDate,
    overwrite: bool,
    notify: bool,
) -> Result<Report, String> {
    let _busy = BUSY.lock().await;
    let analyst = SessionAnalyst(Arc::clone(sessions));
    let (report, created) = ledger.settle(date, Some(&analyst), overwrite).await?;
    if created && (overwrite || !report.notified) {
        if notify && let Some(push) = push {
            let sent = push.notify(&message(&report), None).await;
            tracing::info!(date = %report.date, sent, "sent the daily settlement push");
        }
        ledger.mark_notified(&report.date);
    }
    ledger.report(&report.date)?.ok_or_else(|| "정산을 찾지 못했습니다".to_owned())
}

fn message(report: &Report) -> PushMessage {
    let day = NaiveDate::parse_from_str(&report.date, "%Y-%m-%d")
        .map(|date| format!("{}월 {}일", chrono::Datelike::month(&date), chrono::Datelike::day(&date)))
        .unwrap_or_else(|_| report.date.clone());
    let head = if report.count == 0 && !report.facts.unread.is_empty() {
        "확인 필요 · 읽지 못한 시간 있음".to_owned()
    } else if report.count == 0 {
        "결제 없음".to_owned()
    } else {
        format!("{} · {}건", ledger::won(report.spent), report.count)
    };
    let mut body = format!("{head} — {}", report.analysis.replace('\n', " "));
    if body.chars().count() > BODY_CHARS {
        body = body.chars().take(BODY_CHARS).collect::<String>() + "…";
    }
    PushMessage {
        title: format!("{day} 하루 정산"),
        body,
        tag: "ledger-settlement".to_owned(),
        url: "/#ledger".to_owned(),
    }
}

/// 서울 자정이 지나면 어제를 정산한다. 끝나지 않는다.
/// 서버가 꺼져 있던 날은 켜질 때 따라잡되, 어제보다 오래된 날은 알리지 않는다.
pub async fn run_daily(
    ledger: Arc<Ledger>,
    sessions: Arc<SessionManager>,
    push: Option<Arc<PushService>>,
    brief: Arc<Brief>,
) {
    loop {
        tokio::time::sleep(CHECK).await;
        let today = seoul_today();
        let due = match ledger.due_dates(today) {
            Ok(due) if !due.is_empty() => due,
            Ok(_) => continue,
            Err(error) => {
                tracing::warn!(%error, "cannot list the settlements that are due");
                continue;
            }
        };
        // 자정 직전 결제 알림이 아직 안 읽혔을 수 있어 한 번 읽고 시작한다.
        if tokio::time::timeout(SCAN_WAIT, ledger.scan(1)).await.is_err() {
            tracing::warn!("the last scan before the settlement took too long");
        }
        let yesterday = today.pred_opt();
        for date in due {
            // 알림 설정이 "바로"가 아니면 아침 보고에서 전한다.
            let notify = Some(date) == yesterday && brief.ledger_now();
            match generate(&ledger, &sessions, push.as_ref(), date, false, notify).await {
                Ok(report) => tracing::info!(date = %report.date, source = %report.source, "wrote the daily settlement"),
                Err(error) => tracing::warn!(%error, %date, "failed to write the daily settlement"),
            }
        }
    }
}
