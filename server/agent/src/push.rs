//! Web Push 유스케이스: 구독 관리와 발송. 비서 알림을 구독한 모든 기기(아이폰 PWA 등)에 OS 알림으로 보낸다.

use std::sync::Arc;

use domain::{
    push::{PushMessage, PushOutcome, PushSender, PushStore, PushSubscription},
    session::StoreError,
};
use futures_util::future::join_all;
use tokio::sync::broadcast::error::RecvError;

use crate::calendar::CalendarService;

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
            let message = calendar.push_message(&reminder, now_ms());
            if self.notify(&message, None).await > 0
                && let Err(error) = calendar.mark_reminder_delivered(&reminder.id)
            {
                tracing::warn!(%error, "failed to mark a pushed reminder as delivered");
            }
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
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
}
