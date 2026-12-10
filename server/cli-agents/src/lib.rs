//! CLI 에이전트 백엔드(Claude Code CLI, Antigravity CLI의 Gemini, Codex CLI)와 작업 라우터.
//!
//! - 모델 호출과 루프는 각 CLI가 맡고, 턴마다 프로세스를 하나 띄워 이전 세션을 잇는다.
//! - 도구는 [`ToolBridge`]가 루프백 MCP 서버로 빌려주고, 호출은 세션 맥락에서 우리가 실행한다.
//! - [`RouterBackend`]는 메시지마다 두 CLI 중 하나를 고른다.

mod bridge;
mod check;
mod claude;
mod cli;
mod codex;
mod gemini;
mod health;
mod job;
mod meter;
mod observe;
mod router;
mod run;

pub use bridge::{SERVER_NAME, ToolBridge};
pub use claude::{ClaudeCli, ClaudeConfig};
pub use cli::{Cli, CliBackend};
pub use codex::{CodexCli, CodexConfig, account_lists_model, resolve_default_model};
pub use gemini::{GeminiCli, GeminiConfig};
pub use health::{Failure, Health, RetryPolicy};
pub use router::{Route, RouteOption, RouteSide, RouterBackend, classify};
