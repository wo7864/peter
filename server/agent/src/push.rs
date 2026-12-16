//! Web Push 유스케이스: 구독 관리와 발송. 비서 알림을 구독한 모든 기기(아이폰 PWA 등)에 OS 알림으로 보낸다.

use std::sync::Arc;

use domain::{
    push::{PushMessage, PushOutcome, PushSender, PushStore, PushSubscription},
    session::StoreError,
};
use futures_util::future::join_all;
use tokio::sync::broadcast::error::RecvError;

use domain::event::TurnEndReason;

use crate::{ProjectService, SessionManager, TurnNotice, calendar::CalendarService};

/// 턴 끝 알림 본문의 최대 글자 수.
const TURN_BODY_CHARS: usize = 140;

/// 턴 끝 알림을 지금 보내도 되는지 정하는 쪽(조용한 시간, 알림 설정).
pub trait AlertGate: Send + Sync {
    fn allow(&self, notice: &TurnNotice) -> bool;
}

pub struct PushService {
    store: Arc<dyn PushStore>,
    sender: Arc<dyn PushSender>,
}

impl PushService {
    pub fn new(store: Arc<dyn PushStore>, sender: Arc<dyn PushSender>) -> Self {
        Self { store, sender }
    }

    /// 브라우저가 구독할 때 쓰는 VAPID 공개키.
    pub fn public_key(&self) -> String {
        self.sender.public_key()
    }

    pub fn subscribe(&self, subscription: &PushSubscription) -> Result<(), StoreError> {
        self.store.save_push_subscription(subscription)
    }

    pub fn unsubscribe(&self, endpoint: &str) -> Result<(), StoreError> {
        self.store.delete_push_subscription(endpoint)
    }

    /// 구독한 모든 기기(`only`가 있으면 그 기기만)에 보내고, 받은 기기 수를 돌려준다.
    /// 푸시 서비스가 없어졌다고 알린 구독은 지운다.
    pub async fn notify(&self, message: &PushMessage, only: Option<&str>) -> usize {
        let subscriptions = match self.store.list_push_subscriptions() {
            Ok(list) => list,
            Err(error) => {
                tracing::error!(%error, "failed to list push subscriptions");
                return 0;
            }
        };
        let targets: Vec<_> = subscriptions
            .iter()
            .filter(|subscription| only.is_none_or(|endpoint| subscription.endpoint == endpoint))
            .collect();
        let results = join_all(
            targets
                .iter()
                .map(|subscription| self.sender.send(subscription, message)),
        )
        .await;
        let mut sent = 0;
        for (subscription, result) in targets.iter().zip(results) {
            match result {
                Ok(PushOutcome::Sent) => sent += 1,
                Ok(PushOutcome::Gone) => {
                    tracing::info!(label = %subscription.label, "push subscription expired; removing it");
                    if let Err(error) = self.store.delete_push_subscription(&subscription.endpoint)
                    {
                        tracing::warn!(%error, "failed to remove an expired push subscription");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, label = %subscription.label, "failed to send a push notification");
                }
            }
        }
        sent
    }

    /// 비서 알림을 받아 푸시로 보낸다. 끝나지 않는다.
    /// 한 기기라도 받았으면 다음 접속 때 "놓친 알림"으로 다시 보여 주지 않는다.
    pub async fn run_reminders(self: Arc<Self>, calendar: Arc<CalendarService>) {
        let mut reminders = calendar.subscribe_reminders();
        loop {
            let reminder = match reminders.recv().await {
                Ok(reminder) => reminder,
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "push loop fell behind calendar reminders");
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            let message = calendar.push_message(&reminder, crate::calendar::time::now_ms());
            if self.notify(&message, None).await > 0
                && let Err(error) = calendar.mark_reminder_delivered(&reminder.id)
            {
                tracing::warn!(%error, "failed to mark a pushed reminder as delivered");
            }
        }
    }
}

impl PushService {
    /// 코딩 세션의 턴이 끝나거나 실패하면 푸시로 알린다. 끝나지 않는다.
    /// 사용자가 멈춘 턴, 화면에 띄워 보고 있던 세션은 알리지 않는다.
    /// 프로젝트 스레드 턴은 코디네이터가 정리해 알리므로 건너뛰고, 코디네이터 턴은 코딩 세션처럼 알린다.
    pub async fn run_turn_alerts(
        self: Arc<Self>,
        sessions: Arc<SessionManager>,
        projects: Option<Arc<ProjectService>>,
        gate: Option<Arc<dyn AlertGate>>,
    ) {
        let mut notices = sessions.subscribe_turns();
        loop {
            let notice = match notices.recv().await {
                Ok(notice) => notice,
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "push loop fell behind turn notices");
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            let mut notice = notice;
            match projects
                .as_ref()
                .and_then(|projects| projects.push_policy(&notice.session))
            {
                Some(false) => continue,
                Some(true) => notice.coding = true,
                None => {}
            }
            if let Some(message) = turn_message(&notice)
                && gate.as_ref().is_none_or(|gate| gate.allow(&notice))
            {
                self.notify(&message, None).await;
            }
        }
    }
}

/// 턴 알림을 푸시 메시지로. 알리지 않을 턴이면 `None`.
pub(crate) fn turn_message(notice: &TurnNotice) -> Option<PushMessage> {
    if !notice.coding || notice.watched || notice.reason == TurnEndReason::Cancelled {
        return None;
    }
    let name = notice.title.as_deref().unwrap_or("대화");
    let title = match notice.reason {
        TurnEndReason::Completed => format!("작업 끝 · {name}"),
        TurnEndReason::Error => format!("작업 실패 · {name}"),
        _ => format!("작업 멈춤 · {name}"),
    };
    let words = notice.text.split_whitespace().collect::<Vec<_>>().join(" ");
    // 결론은 보통 끝에 오므로 뒷부분을 보여 준다.
    let count = words.chars().count();
    let body = if count > TURN_BODY_CHARS {
        let tail: String = words.chars().skip(count - TURN_BODY_CHARS).collect();
        format!("…{tail}")
    } else {
        words
    };
    Some(PushMessage {
        title,
        body,
        tag: format!("turn-{}", notice.session),
        url: format!("/?session={}", notice.session),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use domain::push::PushError;
    use store_sqlite::SqliteStore;

    use super::*;

    /// 보낸 것을 기록하고, `gone`에 있는 주소는 없어진 구독으로, `fail`은 실패로 답한다.
    #[derive(Default)]
    struct FakeSender {
        sent: Mutex<Vec<(String, PushMessage)>>,
        gone: Vec<String>,
        fail: Vec<String>,
    }

    #[async_trait]
    impl PushSender for FakeSender {
        fn public_key(&self) -> String {
            "public".into()
        }

        async fn send(
            &self,
            subscription: &PushSubscription,
            message: &PushMessage,
        ) -> Result<PushOutcome, PushError> {
            if self.fail.contains(&subscription.endpoint) {
                return Err(PushError("boom".into()));
            }
            if self.gone.contains(&subscription.endpoint) {
                return Ok(PushOutcome::Gone);
            }
            self.sent
                .lock()
                .unwrap()
                .push((subscription.endpoint.clone(), message.clone()));
            Ok(PushOutcome::Sent)
        }
    }

    fn subscription(endpoint: &str) -> PushSubscription {
        PushSubscription {
            endpoint: endpoint.into(),
            p256dh: "k".into(),
            auth: "a".into(),
            label: String::new(),
            created_at: 0,
        }
    }

    fn message() -> PushMessage {
        PushMessage {
            title: "t".into(),
            body: "b".into(),
            tag: "r".into(),
            url: "/".into(),
        }
    }

    #[tokio::test]
    async fn sends_to_every_device_and_drops_expired_ones() {
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let sender = Arc::new(FakeSender {
            gone: vec!["https://push/gone".into()],
            fail: vec!["https://push/fail".into()],
            ..FakeSender::default()
        });
        let service = PushService::new(store.clone(), sender.clone());
        for endpoint in [
            "https://push/a",
            "https://push/gone",
            "https://push/fail",
            "https://push/b",
        ] {
            service.subscribe(&subscription(endpoint)).unwrap();
        }

        assert_eq!(service.notify(&message(), None).await, 2);
        let endpoints: Vec<_> = store
            .list_push_subscriptions()
            .unwrap()
            .into_iter()
            .map(|subscription| subscription.endpoint)
            .collect();
        // 없어진 구독만 지우고, 일시적인 실패는 남긴다.
        assert_eq!(
            endpoints,
            ["https://push/a", "https://push/fail", "https://push/b"]
        );

        assert_eq!(service.notify(&message(), Some("https://push/b")).await, 1);
        assert_eq!(
            sender.sent.lock().unwrap().last().unwrap().0,
            "https://push/b"
        );
    }

    fn notice(reason: TurnEndReason, coding: bool, watched: bool) -> TurnNotice {
        TurnNotice {
            session: domain::ids::SessionId::new("s1"),
            title: Some("로그인 고치기".into()),
            coding,
            reason,
            text: format!("{}\n\n테스트도 통과했습니다.", "가".repeat(200)),
            watched,
        }
    }

    #[test]
    fn alerts_only_finished_coding_turns_nobody_watches() {
        let message = turn_message(&notice(TurnEndReason::Completed, true, false)).unwrap();
        assert_eq!(message.title, "작업 끝 · 로그인 고치기");
        assert!(message.body.starts_with('…'));
        assert!(message.body.ends_with("테스트도 통과했습니다."));
        assert_eq!(message.body.chars().count(), TURN_BODY_CHARS + 1);
        assert_eq!(message.url, "/?session=s1");
        assert_eq!(
            turn_message(&notice(TurnEndReason::Error, true, false)).map(|m| m.title),
            Some("작업 실패 · 로그인 고치기".into())
        );
        assert!(turn_message(&notice(TurnEndReason::Completed, false, false)).is_none());
        assert!(turn_message(&notice(TurnEndReason::Completed, true, true)).is_none());
        assert!(turn_message(&notice(TurnEndReason::Cancelled, true, false)).is_none());
    }
}
