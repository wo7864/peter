//! Gmail 읽기 연동. 메일은 정보 출처일 뿐이다: 구직·카드 명세서 메일을 골라 규칙으로(애매할 때만
//! 모델로) 읽고, 반영할지 묻는 제안을 만든다. 본문은 저장하지 않고, 보내기·지우기 권한은 받지 않는다.

mod classify;
mod oauth;
mod push;
mod service;
mod store;
#[cfg(test)]
mod tests;

pub use classify::{Fields, Kind, Stage};
pub use oauth::{OAuthClient, PUBSUB_SCOPE, SCOPE};
pub use push::Push;
pub use service::{
    ApplyRequest, CalendarEvent, CalendarPort, Judge, MailAccess, MailService, MailStatus,
    SuggestionView,
};
pub use store::{Rule, Settings, Stats, Store};

pub(crate) type Result<T> = std::result::Result<T, String>;
