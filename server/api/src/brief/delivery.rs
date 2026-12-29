//! 보고·제안 푸시의 전송 기록. 민감할 수 있는 본문과 구독 주소는 남기지 않는다.
use super::{AppState, Brief, PushMessage, PushService, Saved};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use std::sync::Arc;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

const RETRY_AFTER: i64 = 120_000;
const RETRY_LIMIT: i64 = 600_000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Report,
    Suggestion,
}

impl Kind {
    fn from_message(message: &PushMessage) -> Option<Self> {
        match message.tag.as_str() {
            "peter-brief" => Some(Self::Report),
            "peter-suggestion" => Some(Self::Suggestion),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delivery {
    kind: Kind,
    at: i64,
    accepted: Option<usize>,
    retry: bool,
    /// 휴대폰이 알림을 띄웠다고 알려 온 시각. 서비스 워커가 알려 줄 때만 있다.
    #[serde(default, skip_deserializing)]
    received: Option<i64>,
}

/// 서비스 워커가 알림을 띄운 뒤 알려 온 기록. 본문은 받지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Receipt {
    tag: String,
    at: i64,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Self::Report => "peter-brief",
            Self::Suggestion => "peter-suggestion",
        }
    }
}

struct Retry {
    kind: Kind,
    created: i64,
    message: PushMessage,
}

impl Retry {
    fn relevant(&self, saved: &Saved, now: DateTime<Local>) -> bool {
        if saved.settings.is_quiet(now.time()) || saved.wake.paused(now) {
            return false;
        }
        match self.kind {
            Kind::Report => {
                saved.settings.enabled
                    && saved.reports.first().is_some_and(|report| {
                        report.date == super::day(now.date_naive()) && report.at <= self.created
                    })
            }
            Kind::Suggestion => saved.suggestion.as_ref().is_some_and(|suggestion| {
                suggestion.matches(&self.message, &saved.settings, now.timestamp_millis())
            }),
        }
    }
}

/// 실행 중에만 재시도한다. 재시작 후에는 오래된 본문을 재전송하지 않는다.
#[derive(Default)]
pub(super) struct Outbox {
    pending: Vec<Retry>,
}

impl Outbox {
    async fn send(
        &mut self,
        brief: &Brief,
        push: Option<&PushService>,
        message: &PushMessage,
        retry: bool,
    ) {
        let at = Local::now().timestamp_millis();
        let accepted = match push {
            Some(push) => Some(push.notify(message, None).await),
            None => None,
        };
        tracing::info!(?accepted, retry, "Peter alert");
        let Some(kind) = Kind::from_message(message) else {
            return;
        };
        brief.edit(|saved| {
            saved.deliveries.insert(
                0,
                Delivery {
                    kind,
                    at,
                    accepted,
                    retry,
                    received: None,
                },
            );
            saved.deliveries.truncate(8);
            true
        });
        self.pending.retain(|item| item.kind != kind);
        if !retry && accepted == Some(0) {
            self.pending.push(Retry {
                kind,
                created: at,
                message: message.clone(),
            });
        }
    }

    pub(super) async fn dispatch(
        &mut self,
        brief: &Brief,
        push: Option<&PushService>,
        messages: &[PushMessage],
    ) {
        for message in messages {
            self.send(brief, push, message, false).await;
        }
        let now = Local::now();
        for item in std::mem::take(&mut self.pending) {
            let age = now.timestamp_millis() - item.created;
            if (0..RETRY_AFTER).contains(&age) {
                self.pending.push(item);
            } else if (RETRY_AFTER..RETRY_LIMIT).contains(&age) && item.relevant(&brief.lock(), now)
            {
                self.send(brief, push, &item.message, true).await;
            }
        }
    }
}

pub async fn deliveries(State(state): State<AppState>) -> Json<Vec<Delivery>> {
    let saved = state.brief.lock();
    let mut list = saved.deliveries.clone();
    for item in &mut list {
        item.received = saved
            .receipts
            .iter()
            .filter(|r| r.tag == item.kind.tag() && r.at >= item.at - 5_000 && r.at <= item.at + RECEIPT_WINDOW)
            .map(|r| r.at)
            .min();
    }
    Json(list)
}

const RECEIPT_WINDOW: i64 = 30 * 60_000;

#[derive(Deserialize)]
struct Received {
    tag: String,
}

type ReceivedState = (Arc<crate::guard::GuardConfig>, Arc<Brief>);

/// 토큰 검사 밖: 서비스 워커는 토큰을 읽을 수 없어 Host만 확인한다. 알림 도착 표시만 남기고 아무것도 돌려주지 않는다.
pub(crate) fn received_routes(guard: Arc<crate::guard::GuardConfig>, brief: Arc<Brief>) -> Router {
    Router::new()
        .route("/api/push/received", post(received))
        .with_state((guard, brief))
}

async fn received(
    State((guard, brief)): State<ReceivedState>,
    headers: HeaderMap,
    Json(request): Json<Received>,
) -> Response {
    if !crate::guard::host_allowed(&guard, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !(request.tag.starts_with("peter-") || request.tag.starts_with("test-")) {
        return StatusCode::NO_CONTENT.into_response();
    }
    let at = Local::now().timestamp_millis();
    brief.edit(|saved| {
        saved.receipts.insert(0, Receipt { tag: request.tag, at });
        saved.receipts.truncate(32);
        true
    });
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Timelike};
    #[test]
    fn retry_is_only_valid_for_an_enabled_current_report_outside_quiet_hours() {
        let now = Local.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let mut saved = Saved::default();
        let message = crate::brief::push(
            "보고".into(),
            "내용",
            "peter-brief".into(),
            "/#peter".into(),
        );
        let retry = Retry {
            kind: Kind::Report,
            created: now.timestamp_millis(),
            message,
        };
        assert!(!retry.relevant(&saved, now));
        saved.reports.push(crate::brief::Report {
            has_goal: false,
            date: "2026-12-23".into(),
            at: now.timestamp_millis(),
            headline: "보고".into(),
            lines: Vec::new(),
        });
        assert!(retry.relevant(&saved, now));
        assert!(!retry.relevant(&saved, now.with_hour(23).unwrap()));
        saved.settings.enabled = false;
        assert!(!retry.relevant(&saved, now));
    }
}
