//! 구직: 지원 기록의 단일 원본(SQLite), 구직 사이트에서 필요한 값만 읽는 함수, 구직 대화 도구.
//!
//! 비밀번호는 다루지 않는다. 로그인이 필요한 화면은 내장 브라우저에 사용자가 로그인해 둔 세션으로만 읽고,
//! 동의 체크와 제출은 어떤 함수도 하지 않는다.

mod asks;
mod fill;
mod reader;
mod resume;
mod service;
mod sites;
mod store;
mod tools;

pub use asks::{Ask, Choice, Done};
pub use fill::Filled;
pub use reader::PageReader;
pub use resume::ResumeFile;
pub use service::{JobService, SiteSync};
pub use sites::{Detail, Row, Site};
pub use store::{
    Application, ApplicationChange, Event, Group, ImportItem, Insight, NewApplication, Overview, Resume, SiteResume,
    SiteUse, Stats, Status, Store, company_key,
};
pub use tools::toolset;

/// 이 시각(`YYYY-MM-DD HH:MM`)이 지나면 자동 동기화를 한 번 앞당긴다. 채용 메일이 오면 적는다.
pub const SYNC_SOON: &str = "sync_soon";

pub(crate) type Result<T> = std::result::Result<T, String>;
