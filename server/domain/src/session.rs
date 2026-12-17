//! 세션 저장 포트. 서버를 재시작해도 세션 목록, 이벤트 로그, 대화 상태가 남게 한다.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    event::{ImageAttachment, SessionEvent},
    ids::SessionId,
};

/// 가계부 대화의 백엔드 이름(`SessionMeta::backend`). 가계부 도구만 가진 전용 백엔드로 돈다.
pub const LEDGER_BACKEND: &str = "ledger";

/// 토큰 상담의 백엔드 이름. 토큰 도구만 가진 전용 백엔드로 돌고, 프로젝트·스레드 목록에 나오지 않는다.
pub const TOKENS_BACKEND: &str = "tokens";

/// 구직 대화의 백엔드 이름. 구직 도구만 가진 전용 백엔드로 돌고, 프로젝트·스레드 목록에 나오지 않는다.
pub const JOBS_BACKEND: &str = "jobs";

/// 메일 분류(애매한 메일만)의 백엔드 이름. 도구 없이 한 번 묻고 대화는 지운다.
pub const MAIL_BACKEND: &str = "mail";

/// 세션 메타데이터.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: SessionId,
    /// 생성 시각(Unix 밀리초).
    pub created_at: u64,
    /// 첫 사용자 메시지에서 만든 제목. 메시지를 보내기 전에는 없다.
    pub title: Option<String>,
    /// 에이전트 루프를 돌리는 쪽(`codex`, `claude` 등).
    pub backend: String,
    pub model: String,
    /// CLI가 일할 폴더(절대 경로). 없으면 백엔드의 기본 폴더에서 일한다.
    #[serde(default)]
    pub work_dir: Option<String>,
    /// 세션 전용 워크트리를 만든 원래 저장소(최상위 폴더). 이때 `work_dir`은 워크트리 폴더다.
    #[serde(default)]
    pub repo: Option<String>,
    /// 세션 전용 워크트리의 브랜치.
    #[serde(default)]
    pub branch: Option<String>,
}

/// 디스크에 저장된 첨부 이미지 기록.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAttachment {
    pub attachment: ImageAttachment,
    pub session_id: SessionId,
    /// 로컬 파일 절대 경로.
    pub path: String,
    /// 저장 시각(Unix 밀리초).
    pub created_at: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("session store error: {0}")]
pub struct StoreError(pub String);

/// 세션 저장소. 호출 순서대로 반영되며, 앞선 쓰기는 뒤따르는 읽기에 보인다.
pub trait SessionStore: Send + Sync {
    fn create(&self, meta: &SessionMeta) -> Result<(), StoreError>;
    fn get(&self, id: &SessionId) -> Result<Option<SessionMeta>, StoreError>;
    /// 최근에 만든 세션이 먼저 온다.
    fn list(&self) -> Result<Vec<SessionMeta>, StoreError>;
    fn set_title(&self, id: &SessionId, title: &str) -> Result<(), StoreError>;
    /// 이벤트를 덧붙인다. 이벤트마다 불리므로 호출자를 막지 않아야 하고, 실패는 구현이 기록한다.
    fn append_event(&self, id: &SessionId, event: &SessionEvent);
    /// `seq` 순서의 전체 이벤트.
    fn events(&self, id: &SessionId) -> Result<Vec<SessionEvent>, StoreError>;
    /// 대화를 이어 가는 데 필요한 상태(백엔드마다 형식이 다르다). 덮어쓴다.
    fn save_state(&self, id: &SessionId, state: &Value) -> Result<(), StoreError>;
    fn load_state(&self, id: &SessionId) -> Result<Option<Value>, StoreError>;
    /// 세션과 그 이벤트·상태를 지운다. 없는 세션이면 아무 일도 하지 않는다.
    fn delete(&self, id: &SessionId) -> Result<(), StoreError>;
    /// 세션의 첨부 이미지 메타데이터를 저장한다.
    fn save_attachment(&self, _record: &StoredAttachment) -> Result<(), StoreError> {
        Ok(())
    }
    /// 세션의 첨부 이미지 메타데이터를 읽는다.
    fn get_attachment(
        &self,
        _session: &SessionId,
        _id: &str,
    ) -> Result<Option<StoredAttachment>, StoreError> {
        Ok(None)
    }
    /// 모아 둔 쓰기를 모두 반영할 때까지 기다린다.
    fn flush(&self);
}
