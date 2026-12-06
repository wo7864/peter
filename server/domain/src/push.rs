//! Web Push 구독과 발송 포트. 아이폰 PWA 등 브라우저가 등록한 푸시 구독으로 OS 알림을 보낸다.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::session::StoreError;

/// 브라우저 `PushManager.subscribe()`가 돌려준 구독 정보.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscription {
    /// 푸시 서비스 주소(예: `https://web.push.apple.com/...`). 구독을 구분하는 키다.
    pub endpoint: String,
    /// 브라우저 ECDH 공개키(URL-safe base64, 비압축 P-256).
    pub p256dh: String,
    /// 인증 비밀(URL-safe base64, 16바이트).
    pub auth: String,
    /// 사람이 알아볼 기기 이름(예: `iPhone`). 없으면 빈 문자열.
    pub label: String,
    /// 등록 시각(Unix 밀리초).
    pub created_at: u64,
}

/// 알림 한 건. 서비스 워커가 그대로 `showNotification`에 쓴다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushMessage {
    pub title: String,
    pub body: String,
    /// 같은 기기에서 같은 알림을 하나로 합치는 키.
    pub tag: String,
    /// 알림을 눌렀을 때 열 앱 안 경로(예: `/#calendar/week/2026-12-06/<일정 id>`).
    pub url: String,
}

/// 발송 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Sent,
    /// 푸시 서비스가 구독이 없어졌다고 알렸다(404·410). 지워야 한다.
    Gone,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct PushError(pub String);

/// 구독 저장소.
pub trait PushStore: Send + Sync {
    /// 같은 `endpoint`가 있으면 덮어쓴다.
    fn save_push_subscription(&self, subscription: &PushSubscription) -> Result<(), StoreError>;
    fn list_push_subscriptions(&self) -> Result<Vec<PushSubscription>, StoreError>;
    /// 없는 구독이면 아무 일도 하지 않는다.
    fn delete_push_subscription(&self, endpoint: &str) -> Result<(), StoreError>;
}

/// 푸시 서비스로 암호화된 메시지를 보내는 어댑터.
#[async_trait]
pub trait PushSender: Send + Sync {
    /// 브라우저가 구독할 때 쓰는 VAPID 공개키(URL-safe base64).
    fn public_key(&self) -> String;
    async fn send(
        &self,
        subscription: &PushSubscription,
        message: &PushMessage,
    ) -> Result<PushOutcome, PushError>;
}
