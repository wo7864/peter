//! LLM 호출 추적의 포트. 구간(span) 하나가 모델 호출, 도구 실행, 메모리 검색 중 하나다.

/// 추적 화면에서 구간을 보여 주는 방식.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpanKind {
    /// 턴 하나(추적의 뿌리).
    #[default]
    Turn,
    /// 모델 호출.
    Generation,
    Tool,
    Retriever,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpanUsage {
    /// 캐시에서 읽지 않은 입력 토큰.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    /// 32자리 16진수.
    pub trace_id: String,
    /// 16자리 16진수.
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub kind: SpanKind,
    /// Unix 밀리초.
    pub start_ms: u64,
    pub end_ms: u64,
    pub session: Option<String>,
    /// 본문. 본문을 보내지 않도록 설정하면 비운다.
    pub input: Option<String>,
    pub output: Option<String>,
    pub model: Option<String>,
    pub usage: Option<SpanUsage>,
    pub cost_usd: Option<f64>,
    /// 첫 글이 나온 시각(Unix 밀리초).
    pub first_token_ms: Option<u64>,
    pub error: Option<String>,
    /// 본문이 아닌 부가 정보(id, 점수, 개수).
    pub metadata: Vec<(String, String)>,
}

/// 끝난 구간을 받아 내보내는 쪽. 부르는 쪽을 기다리게 하지 않는다.
pub trait Tracer: Send + Sync {
    fn record(&self, span: Span);
}
