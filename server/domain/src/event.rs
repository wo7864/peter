//! 에이전트가 UI로 내보내는 이벤트.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::{
    ids::ToolCallId,
    panel::WorkspaceTab,
    provider::{StopReason, Usage},
    todo::TodoItem,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum AgentEvent {
    /// 사용자 메시지가 접수됨. 턴이 진행 중이면 `queued`가 참이다.
    UserMessage {
        text: String,
        queued: bool,
    },
    TurnStarted,
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    /// 모델이 도구 호출을 쓰기 시작함(인자는 아직 스트리밍 중).
    ToolCallStarted {
        id: ToolCallId,
        name: String,
    },
    /// 인자가 확정되어 실행을 시작함.
    ToolCallRunning {
        id: ToolCallId,
        name: String,
        #[ts(type = "unknown")]
        input: Value,
    },
    ToolCallFinished {
        id: ToolCallId,
        summary: String,
        is_error: bool,
    },
    /// 할 일 목록이 통째로 바뀜.
    TodoUpdated {
        todos: Vec<TodoItem>,
    },
    /// 작업 공간 우측 패널에 탭을 열거나 갱신함.
    TabOpened {
        tab: WorkspaceTab,
    },
    /// 작업 공간 우측 패널의 탭을 닫음(`id`가 없으면 모두 닫음).
    TabClosed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// 모델 응답 하나가 끝남.
    ResponseFinished {
        stop: StopReason,
        usage: Usage,
    },
    TurnFinished {
        reason: TurnEndReason,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TurnEndReason {
    Completed,
    Cancelled,
    MaxIterations,
    MaxTokens,
    Refusal,
    Error,
}

/// 세션 이벤트 로그의 한 항목. `seq`는 세션 안에서 1부터 증가한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionEvent {
    #[ts(type = "number")]
    pub seq: u64,
    pub event: AgentEvent,
}

/// 이벤트를 받는 쪽. 세션 이벤트 로그가 구현한다.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: AgentEvent);
}
