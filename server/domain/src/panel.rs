//! 작업 공간 우측 패널 탭(에뮬레이터·브라우저). 에이전트와 사용자가 함께 연다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WorkspaceTab {
    pub id: String,
    pub title: String,
    pub kind: WorkspaceTabKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum WorkspaceTabKind {
    Emulator {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
    },
    Browser {
        url: String,
    },
    /// 세션 작업 폴더의 커밋하지 않은 변경(diff 리뷰).
    Diff {
        session: String,
    },
    /// 에이전트가 발행한 아티팩트(문서·HTML 등). 마지막 버전을 보여 준다.
    Artifact {
        artifact: String,
    },
}
