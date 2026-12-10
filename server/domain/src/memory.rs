//! 프로젝트 메모리 검색의 포트: 글을 벡터로 바꾸는 쪽과 벡터를 저장하는 쪽.

use crate::{ids::ProjectId, session::StoreError};

/// 임베딩할 글의 쓰임. 검색 모델에 따라 질문과 문서의 앞머리가 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedKind {
    Query,
    Passage,
}

pub trait Embedder: Send + Sync {
    /// 모델 이름. 저장한 벡터가 같은 모델의 것인지 가린다.
    fn model(&self) -> &str;
    fn embed(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>, String>;
    /// 지금 쓸 수 있는지. 막지 않고 바로 답한다.
    fn status(&self) -> EmbedStatus {
        EmbedStatus::Ready
    }
}

/// 임베딩 모델 상태(컨텍스트 탭에 보여 준다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbedStatus {
    Ready,
    /// 아직 내려받는 중.
    Preparing,
    /// 불러오지 못했다. 잠시 뒤 다시 해 본다.
    Broken(String),
}

/// 메모리 청크 하나의 벡터. `hash`는 청크 글의 해시다.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkVector {
    pub hash: u64,
    pub text: String,
    pub vector: Vec<f32>,
}

pub trait MemoryIndexStore: Send + Sync {
    /// 프로젝트의 청크 벡터 중 `model`로 만든 것.
    fn chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
    ) -> Result<Vec<ChunkVector>, StoreError>;
    /// 청크 벡터를 넣거나 바꾼다. 다른 청크는 그대로 둔다.
    fn put_chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
        chunks: &[ChunkVector],
    ) -> Result<(), StoreError>;
    fn delete_chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
        hashes: &[u64],
    ) -> Result<(), StoreError>;
    /// 모델에 상관없이 프로젝트의 청크 벡터를 모두 지운다(저장한 글을 가린 뒤).
    fn clear_chunk_vectors(&self, project: &ProjectId) -> Result<(), StoreError>;
}

/// 메모리 항목이 언제 생기고 마지막으로 쓰였는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemTimes {
    pub id: String,
    pub added_ms: i64,
    pub used_ms: i64,
}

/// 프로젝트 검색(RAG)에 넣는 기록 하나: 메모리에서 내린 항목, 스레드 결과, 지난 대화, 아티팩트.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDoc {
    /// `memory` | `thread` | `chat` | `artifact`.
    pub kind: String,
    /// 같은 종류 안에서 이 기록을 가리키는 값(스레드 id, 아티팩트 id, 항목 해시 등).
    pub key: String,
    pub title: String,
    pub text: String,
    /// 마지막으로 고친 때(Unix 밀리초).
    pub updated_ms: i64,
}

pub trait ProjectDocStore: Send + Sync {
    fn project_docs(&self, project: &ProjectId) -> Result<Vec<ProjectDoc>, StoreError>;
    /// 같은 `kind`·`key`가 있으면 바꾼다.
    fn put_project_doc(&self, project: &ProjectId, doc: &ProjectDoc) -> Result<(), StoreError>;
    fn delete_project_doc(
        &self,
        project: &ProjectId,
        kind: &str,
        key: &str,
    ) -> Result<(), StoreError>;
    fn item_times(&self, project: &ProjectId) -> Result<Vec<ItemTimes>, StoreError>;
    /// 지금 메모리에 있는 항목들의 시각으로 통째로 바꾼다.
    fn replace_item_times(
        &self,
        project: &ProjectId,
        items: &[ItemTimes],
    ) -> Result<(), StoreError>;
    /// 프로젝트가 따로 정한 메모리 예산(토큰).
    fn memory_budget(&self, project: &ProjectId) -> Result<Option<u64>, StoreError>;
    fn set_memory_budget(&self, project: &ProjectId, tokens: u64) -> Result<(), StoreError>;
}

/// 대화 하나의 맥락 구성(컨텍스트 탭). 토큰 수는 마지막 호출 값과 글자 수로 낸 추정이다.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct SessionContext {
    pub session: crate::ids::SessionId,
    pub project: ProjectId,
    /// `coordinator` | `thread`.
    pub role: String,
    /// 마지막 모델 호출이 읽은 맥락 크기. 아직 호출이 없으면 0.
    #[ts(type = "number")]
    pub context_tokens: u64,
    /// 이만큼 넘으면 다음 입력에서 요약으로 새로 시작한다.
    #[ts(type = "number")]
    pub max_context_tokens: u64,
    /// 이만큼 쉬면 다음 입력에서 요약으로 새로 시작한다(밀리초).
    #[ts(type = "number")]
    pub idle_ms: u64,
    #[ts(type = "number | null")]
    pub last_run_ms: Option<u64>,
    /// 마지막 호출의 입력 중 캐시에서 읽은 비율(0~100). 모르면 `None`.
    pub cache_hit_percent: Option<u8>,
    pub groups: Vec<ContextGroup>,
    /// 사용자가 "새로 시작"을 눌러 다음 입력에서 새로 시작한다.
    pub fresh_requested: bool,
    /// 프로젝트 검색에 들어 있는 기록 수(종류별).
    pub records: Vec<RecordCount>,
    /// 검색이 도는 방식: `hybrid` | `preparing` | `broken` | `keyword`.
    pub search_status: String,
    /// `broken`이면 이유.
    pub search_error: Option<String>,
    /// 늘 넣는 메모리의 예산(추정 토큰).
    #[ts(type = "number")]
    pub memory_budget: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct ContextGroup {
    /// `cli` | `role` | `memory` | `search` | `summary` | `chat`.
    pub kind: String,
    pub label: String,
    #[ts(type = "number")]
    pub tokens: u64,
    pub note: Option<String>,
    pub items: Vec<ContextItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct ContextItem {
    /// 메모리 항목 id 또는 검색 청크 해시(16진수).
    pub id: String,
    pub text: String,
    #[ts(type = "number")]
    pub tokens: u64,
    pub pinned: bool,
    /// 규칙·제약으로 보여 다른 항목보다 나중에 내린다(메모리 항목).
    pub protected: bool,
    /// 이 대화의 다음 새로 시작에서 빼기로 했다(검색 결과).
    pub excluded: bool,
    /// 어디서 왔는지(메모리 묶음 제목, 스레드 제목 등).
    pub source: Option<String>,
    /// 검색 결과가 온 기록 종류(`memory` 등). 메모리 항목이면 `None`.
    pub kind: Option<String>,
    /// 검색 결과가 온 기록의 키(스레드 id, 아티팩트 id 등).
    pub key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[ts(export)]
pub struct RecordCount {
    pub kind: String,
    pub count: u32,
}
