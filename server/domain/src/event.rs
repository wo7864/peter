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

/// 사용자 대신 메시지를 보낸 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MessageFrom {
    /// 프로젝트 코디네이터(스레드에 보내는 지시).
    Coordinator,
    /// Peter 자신(스레드 결과 전달, 재시작 알림 등).
    Peter,
}

/// 사용자 메시지에 첨부한 이미지 메타데이터.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ImageAttachment {
    pub id: String,
    /// MIME 타입(`image/png`, `image/jpeg`, `image/webp`, `image/gif`).
    pub media_type: String,
    /// 원본 파일명(선택).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    /// 파일 크기(바이트).
    #[ts(type = "number")]
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum AgentEvent {
    /// 사용자 메시지가 접수됨. 턴이 진행 중이면 `queued`가 참이다.
    /// `from`이 있으면 사용자가 아니라 코디네이터나 Peter가 대신 보낸 메시지다.
    UserMessage {
        text: String,
        queued: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        from: Option<MessageFrom>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(as = "Option<Vec<ImageAttachment>>", optional)]
        attachments: Vec<ImageAttachment>,
        /// 음성으로 보낸 메시지면 녹음 길이(ms).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional, type = "number")]
        voice_ms: Option<u64>,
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
        /// 결과 크기(측정용). 이전 버전 이벤트에는 없다.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        size: Option<OutputSize>,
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
    /// 턴을 시작하기 전 작업 폴더 상태를 남긴 체크포인트(git 커밋 id). 이 상태로 되돌릴 수 있다.
    Checkpoint {
        commit: String,
    },
    /// 작업 폴더를 체크포인트 `commit` 상태로 되돌림. 되돌리기 전 상태는 `backup` 체크포인트로 남았다.
    CheckpointRestored {
        commit: String,
        backup: String,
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

/// 도구 결과가 모델에 보내는 양. 관찰 비용을 재는 데 쓴다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OutputSize {
    /// 텍스트 부분의 글자 수.
    pub text_chars: u32,
    /// 이미지 수.
    pub images: u32,
    /// 이미지 원본 바이트 합(base64 디코딩 기준 추정).
    #[ts(type = "number")]
    pub image_bytes: u64,
}

/// 세션 이벤트 로그의 한 항목. `seq`는 세션 안에서 1부터 증가한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionEvent {
    #[ts(type = "number")]
    pub seq: u64,
    /// 기록 시각(Unix 밀리초). 이전 버전 이벤트에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub at_ms: Option<u64>,
    pub event: AgentEvent,
}

/// 이벤트를 받는 쪽. 세션 이벤트 로그가 구현한다.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: AgentEvent);
}
