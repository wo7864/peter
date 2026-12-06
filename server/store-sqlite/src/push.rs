//! PushStore 어댑터. Web Push 구독을 `endpoint` 기준으로 저장한다.

use domain::{
    push::{PushStore, PushSubscription},
    session::StoreError,
};
use rusqlite::params;

use crate::{SqliteStore, to_i64, to_u64};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS push_subscriptions (
    endpoint TEXT PRIMARY KEY,
    p256dh TEXT NOT NULL,
    auth TEXT NOT NULL,
    label TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
";

impl PushStore for SqliteStore {
    fn save_push_subscription(&self, subscription: &PushSubscription) -> Result<(), StoreError> {
        let subscription = subscription.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO push_subscriptions (endpoint, p256dh, auth, label, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (endpoint) DO UPDATE SET
                     p256dh = excluded.p256dh, auth = excluded.auth, label = excluded.label",
                params![
                    subscription.endpoint,
                    subscription.p256dh,
                    subscription.auth,
                    subscription.label,
                    to_i64(subscription.created_at)
                ],
            )?;
            Ok(())
        })
    }

    fn list_push_subscriptions(&self) -> Result<Vec<PushSubscription>, StoreError> {
        self.call(|connection| {
            let mut query = connection.prepare(
                "SELECT endpoint, p256dh, auth, label, created_at FROM push_subscriptions ORDER BY created_at",
            )?;
            query
                .query_map([], |row| {
                    Ok(PushSubscription {
                        endpoint: row.get(0)?,
                        p256dh: row.get(1)?,
                        auth: row.get(2)?,
                        label: row.get(3)?,
                        created_at: to_u64(row.get(4)?),
                    })
                })?
                .collect()
        })
    }

    fn delete_push_subscription(&self, endpoint: &str) -> Result<(), StoreError> {
        let endpoint = endpoint.to_owned();
        self.call(move |connection| {
            connection.execute(
                "DELETE FROM push_subscriptions WHERE endpoint = ?1",
                [endpoint],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subscription(endpoint: &str, label: &str) -> PushSubscription {
        PushSubscription {
            endpoint: endpoint.into(),
            p256dh: "key".into(),
            auth: "auth".into(),
            label: label.into(),
            created_at: 1,
        }
    }

    #[test]
    fn saves_overwrites_and_deletes_subscriptions() {
        let store = SqliteStore::open_in_memory().unwrap();
        store
            .save_push_subscription(&subscription("https://push/a", "iPhone"))
            .unwrap();
        store
            .save_push_subscription(&subscription("https://push/a", "iPhone 2"))
            .unwrap();
        store
            .save_push_subscription(&subscription("https://push/b", ""))
            .unwrap();

        let list = store.list_push_subscriptions().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].label, "iPhone 2");

        store.delete_push_subscription("https://push/a").unwrap();
        store
            .delete_push_subscription("https://push/missing")
            .unwrap();
        let list = store.list_push_subscriptions().unwrap();
        assert_eq!(list, vec![subscription("https://push/b", "")]);
    }
}
