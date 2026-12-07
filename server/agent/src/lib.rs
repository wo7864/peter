//! 에이전트 유스케이스: 루프, 컨텍스트 관리. `domain`에만 의존한다.

pub mod calendar;
mod compaction;
mod conversation;
mod event_log;
pub mod git;
mod projects;
mod prompt;
mod push;
mod registry;
mod scheduler;
mod session;
mod turn;

pub mod tools;

#[cfg(test)]
mod testing;

pub use compaction::CompactionConfig;
pub use conversation::{
    AgentRuntime, BackendInfo, Conversation, ConversationFactory, ConversationOptions, TurnContext,
};
pub use event_log::EventLog;
pub use projects::{
    NewProject, ProjectDetail, ProjectError, ProjectPatch, ProjectService, Publish, ThreadLimits,
    ThreadSummary, artifact_tab,
};
pub use prompt::{SYSTEM_PROMPT, system_prompt};
pub use push::PushService;
pub use registry::{RegistryError, ToolRegistry};
pub use scheduler::{ScheduleError, SchedulePreflight, ScheduleStatus, Scheduler};
pub use session::{
    Clock, DeleteOutcome, Session, SessionManager, SessionSummary, TurnNotice, Viewing,
};
pub use turn::{AgentConfig, Inbox};
