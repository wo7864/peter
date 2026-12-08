//! 에이전트 유스케이스: 루프, 컨텍스트 관리. `domain`에만 의존한다.

pub mod calendar;
mod conversation;
mod event_log;
pub mod git;
pub mod memory;
mod projects;
mod prompt;
mod push;
mod registry;
mod router_control;
mod scheduler;
mod session;
pub mod trace;

pub mod tools;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use conversation::{
    BackendInfo, Conversation, ConversationFactory, ConversationOptions, Inbox, StateSaver,
    TurnContext,
};
pub use event_log::EventLog;
pub use projects::{
    DEFAULT_PROJECT_NAME, NewProject, ProjectDetail, ProjectError, ProjectOverview, ProjectPatch,
    ProjectService, Publish, ThreadLimits, ThreadSummary, artifact_tab, folders_text,
};
pub use prompt::{SYSTEM_PROMPT, system_prompt};
pub use push::PushService;
pub use registry::{RegistryError, ToolRegistry};
pub use router_control::{RoleOption, RouterControl, RouterRoles};
pub use scheduler::{ScheduleError, SchedulePreflight, ScheduleStatus, Scheduler};
pub use session::{
    Clock, DeleteOutcome, Session, SessionManager, SessionSummary, TurnNotice, Viewing,
};
