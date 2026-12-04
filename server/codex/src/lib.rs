//! Codex app-server 어댑터. Codex의 에이전트 루프를 `Conversation`으로 감싼다.
//!
//! - 모델 호출과 루프는 Codex가 맡는다.
//! - 도구는 우리 `ToolRegistry`를 dynamic tool로 등록하고, Codex가 `item/tool/call`로 요청하면 우리가 실행한다.
//! - Codex 내장 셸·플러그인·MCP·메모리는 전용 `CODEX_HOME` 설정으로 끈다.

mod backend;
mod conversation;
mod home;
mod protocol;
mod rpc;

pub use backend::{CodexBackend, CodexConfig};
pub use home::resolve_default_model;
