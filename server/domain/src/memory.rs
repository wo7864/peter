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
    /// 프로젝트의 청크 벡터를 통째로 바꾼다.
    fn replace_chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
        chunks: &[ChunkVector],
    ) -> Result<(), StoreError>;
}
