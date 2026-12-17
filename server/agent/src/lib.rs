//! 에이전트 유스케이스: 루프, 컨텍스트 관리. `domain`에만 의존한다.

pub mod calendar;
mod conversation;
mod event_log;
pub mod git;
mod knowledge;
mod ledger_turn;
pub mod memory;
mod projects;
mod prompt;
mod push;
pub mod records;
pub mod redact;
mod registry;
mod router_control;
mod scheduler;
mod session;
pub mod trace;

pub mod tools;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use conversation::{
    AttachedImage, BackendInfo, Conversation, ConversationFactory, ConversationOptions, Inbox,
    Preface, Refresh, StateSaver, TraceTags, TurnContext, TurnMessage, TurnOptions,
};
pub use event_log::EventLog;
pub use knowledge::estimate_tokens;
pub use ledger_turn::LedgerContext;
pub use projects::{
    DEFAULT_PROJECT_NAME, Glance, NewProject, ProjectDetail, ProjectError, ProjectOverview, ProjectPatch,
    ProjectService, Publish, ThreadLimits, ThreadSummary, artifact_tab, folders_text,
    search_config,
};
pub use prompt::{A2UI_PROMPT, SYSTEM_PROMPT, system_prompt};
pub use push::{AlertGate, PushService};
pub use registry::{RegistryError, ToolRegistry};
pub use router_control::{RoleOption, RouterControl, RouterRoles};
pub use scheduler::{ScheduleError, SchedulePreflight, ScheduleStatus, Scheduler};
pub use session::{
    Clock, DeleteOutcome, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS_PER_MESSAGE, Session,
    SessionManager, SessionSummary, TurnNotice, Viewing,
};
