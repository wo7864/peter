//! 프로젝트 메모리 검색(RAG). 메모리 글을 청크로 나누고, 키워드 검색(BM25)과 벡터 검색의 순위를
//! RRF로 합쳐 질문에 가까운 청크 몇 개만 고른다.
//!
//! 색인은 검색할 때 맞춘다. 메모리를 고치는 길이 여러 개라, 쓰는 쪽마다 색인을 부르는 대신
//! 청크 해시로 비교해 새 청크만 임베딩한다. 임베딩 모델이 없거나 실패하면 BM25만 쓴다.
//!
//! 메모리가 짧으면(`full_below_chars` 이하) 검색하지 않고 통째로 돌려준다. 고를 것이 없을 만큼
//! 작으면 검색이 빠뜨릴 위험만 남기 때문이다. `full_below_chars`를 아주 크게 두면 예전 방식(늘 통째 주입)이다.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use domain::{
    ids::ProjectId,
    memory::{ChunkVector, EmbedKind, Embedder, MemoryIndexStore},
};

pub const DEFAULT_TOP_K: usize = 5;
/// 이 글자 수 이하의 메모리는 검색하지 않고 통째로 넣는다.
pub const DEFAULT_FULL_BELOW_CHARS: usize = 2_000;
/// 청크 하나의 최대 글자 수(제목 경로 제외).
const CHUNK_CHARS: usize = 600;
const BM25_K1: f32 = 1.2;
const BM25_B: f32 = 0.75;
/// 순위 합치기(Reciprocal Rank Fusion)의 상수.
const RRF_K: f32 = 60.0;

/// 검색으로 고른 청크. 순위는 1부터이고, 그 검색에 걸리지 않았으면 `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub hash: u64,
    /// 메모리 안에서 몇 번째 청크인지.
    pub position: usize,
    pub text: String,
    pub score: f32,
    pub bm25_rank: Option<usize>,
    pub vector_rank: Option<usize>,
}

/// 검색이 어느 길로 청크를 골랐는지.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchMode {
    /// 메모리가 비었다.
    #[default]
    Empty,
    /// 짧거나 설정에 따라 검색 없이 전부.
    Full,
    /// 키워드(BM25)만. 임베딩을 못 쓸 때.
    Bm25,
    /// BM25와 벡터 순위를 합쳤다.
    Hybrid,
}

impl SearchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Full => "full",
            Self::Bm25 => "bm25",
            Self::Hybrid => "hybrid",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
    /// 점수가 높은 것부터. `Full`이면 메모리 순서대로.
    pub hits: Vec<Hit>,
    pub total_chunks: usize,
    pub mode: SearchMode,
}

/// 검색 설정. 가중치는 RRF 점수에 곱한다(0이면 그 검색을 쓰지 않는다).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetrievalConfig {
    pub top_k: usize,
    pub bm25_weight: f32,
    pub vector_weight: f32,
    pub full_below_chars: usize,
}

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            top_k: DEFAULT_TOP_K,
            bm25_weight: 1.0,
            vector_weight: 1.0,
            full_below_chars: DEFAULT_FULL_BELOW_CHARS,
        }
    }
}

impl RetrievalConfig {
    /// 늘 통째로 넣는다(검색 전 방식).
    pub fn always_full() -> Self {
        Self {
            full_below_chars: usize::MAX,
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub struct MemoryRetriever {
    vectors: Option<(Arc<dyn Embedder>, Arc<dyn MemoryIndexStore>)>,
    config: RetrievalConfig,
}

impl MemoryRetriever {
    pub fn keyword_only(config: RetrievalConfig) -> Self {
        Self {
            vectors: None,
            config: RetrievalConfig {
                top_k: config.top_k.max(1),
                ..config
            },
        }
    }

    pub fn hybrid(
        embedder: Arc<dyn Embedder>,
        index: Arc<dyn MemoryIndexStore>,
        config: RetrievalConfig,
    ) -> Self {
        Self {
            vectors: Some((embedder, index)),
            ..Self::keyword_only(config)
        }
    }

    pub fn config(&self) -> RetrievalConfig {
        self.config
    }

    pub fn search(&self, project: &ProjectId, memory: &str, query: &str) -> Search {
        self.search_top(project, memory, query, self.config.top_k)
    }

    /// `search`와 같되 고를 청크 수를 `top_k`로 정한다.
    pub fn search_top(
        &self,
        project: &ProjectId,
        memory: &str,
        query: &str,
        top_k: usize,
    ) -> Search {
        let chunks = chunk(memory);
        if chunks.is_empty() {
            return Search::default();
        }
        if memory.chars().count() <= self.config.full_below_chars {
            return Search {
                hits: chunks
                    .iter()
                    .enumerate()
                    .map(|(position, text)| Hit {
                        hash: hash(text),
                        position,
                        text: text.clone(),
                        score: 0.0,
                        bm25_rank: None,
                        vector_rank: None,
                    })
                    .collect(),
                total_chunks: chunks.len(),
                mode: SearchMode::Full,
            };
        }
        let keyword = bm25(&chunks, query);
        let vector = self
            .vectors
            .as_ref()
            .filter(|_| self.config.vector_weight > 0.0);
        let vector = vector.and_then(|(embedder, index)| {
            match vector_ranking(embedder.as_ref(), index.as_ref(), project, &chunks, query) {
                Ok(ranking) => Some(ranking),
                Err(error) => {
                    tracing::warn!(%error, "vector search failed, using keyword search only");
                    None
                }
            }
        });
        let mode = if vector.is_some() {
            SearchMode::Hybrid
        } else {
            SearchMode::Bm25
        };
        let hits = fuse(
            &keyword,
            vector.as_deref().unwrap_or_default(),
            self.config.bm25_weight,
            self.config.vector_weight,
        )
        .into_iter()
        .take(top_k.max(1))
        .map(|fused| Hit {
            hash: hash(&chunks[fused.position]),
            position: fused.position,
            text: chunks[fused.position].clone(),
            score: fused.score,
            bm25_rank: fused.bm25_rank,
            vector_rank: fused.vector_rank,
        })
        .collect();
        Search {
            hits,
            total_chunks: chunks.len(),
            mode,
        }
    }
}

/// 마크다운 메모리를 청크로 나눈다. 목록 항목·문단·코드 블록 하나가 청크 하나이고,
/// 어느 제목 아래인지 앞에 붙여 청크만 봐도 맥락을 알 수 있게 한다.
pub fn chunk(memory: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut headings: Vec<(usize, String)> = Vec::new();
    let mut block = String::new();
    let mut fenced = false;
    for line in memory.lines() {
        let line = line.trim_end();
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            push_line(&mut block, line);
            continue;
        }
        if fenced {
            push_line(&mut block, line);
            continue;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        if level > 0 && line[level..].starts_with(' ') {
            flush(&mut chunks, &headings, &mut block);
            headings.retain(|(above, _)| *above < level);
            headings.push((level, line[level..].trim().to_owned()));
            continue;
        }
        if line.is_empty() {
            flush(&mut chunks, &headings, &mut block);
            continue;
        }
        if is_list_item(line) {
            flush(&mut chunks, &headings, &mut block);
        }
        push_line(&mut block, line);
    }
    flush(&mut chunks, &headings, &mut block);
    chunks
}

fn push_line(block: &mut String, line: &str) {
    if !block.is_empty() {
        block.push('\n');
    }
    block.push_str(line);
}

/// 들여쓰지 않은 목록 항목인지.
fn is_list_item(line: &str) -> bool {
    if line.starts_with("- ") || line.starts_with("* ") {
        return true;
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && line[digits..].starts_with(". ")
}

fn flush(chunks: &mut Vec<String>, headings: &[(usize, String)], block: &mut String) {
    let text = std::mem::take(block);
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let path = headings
        .iter()
        .map(|(_, title)| title.as_str())
        .collect::<Vec<_>>()
        .join(" > ");
    for part in split_long(text) {
        chunks.push(if path.is_empty() {
            part
        } else {
            format!("[{path}] {part}")
        });
    }
}

/// 긴 블록은 줄이나 문장 끝에서 자른다.
fn split_long(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((limit, _)) = rest.char_indices().nth(CHUNK_CHARS) {
        let head = &rest[..limit];
        let cut = head
            .rfind('\n')
            .or_else(|| head.rfind(". ").map(|at| at + 1))
            .or_else(|| head.rfind(' '))
            .filter(|at| *at > 0)
            .unwrap_or(limit);
        parts.push(rest[..cut].trim().to_owned());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest.to_owned());
    }
    parts
}

/// 영문·숫자는 단어, 한글 등은 글자 2개씩(bigram). 조사가 붙어도 어간이 겹치면 걸린다.
fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut other: Vec<char> = Vec::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        let ascii = c.is_ascii_alphanumeric();
        let wide = !c.is_ascii() && c.is_alphanumeric();
        if !ascii && !word.is_empty() {
            tokens.push(std::mem::take(&mut word));
        }
        if !wide && !other.is_empty() {
            if other.len() == 1 {
                tokens.push(other[0].to_string());
            }
            tokens.extend(other.windows(2).map(|pair| pair.iter().collect()));
            other.clear();
        }
        if ascii {
            word.push(c.to_ascii_lowercase());
        } else if wide {
            other.push(c);
        }
    }
    tokens
}

/// BM25 점수가 0보다 큰 청크의 위치를 높은 순서로.
fn bm25(chunks: &[String], query: &str) -> Vec<usize> {
    let documents: Vec<Vec<String>> = chunks.iter().map(|text| tokenize(text)).collect();
    let count = documents.len() as f32;
    let average = documents.iter().map(Vec::len).sum::<usize>() as f32 / count.max(1.0);
    let terms: HashSet<String> = tokenize(query).into_iter().collect();
    let mut frequency: HashMap<&str, usize> = HashMap::new();
    for document in &documents {
        let unique: HashSet<&str> = document.iter().map(String::as_str).collect();
        for term in unique {
            *frequency.entry(term).or_default() += 1;
        }
    }
    let scores = documents.iter().map(|document| {
        let length = document.len() as f32;
        terms
            .iter()
            .map(|term| {
                let found = document.iter().filter(|token| *token == term).count() as f32;
                if found == 0.0 {
                    return 0.0;
                }
                let with_term = frequency.get(term.as_str()).copied().unwrap_or(0) as f32;
                let idf = ((count - with_term + 0.5) / (with_term + 0.5) + 1.0).ln();
                idf * found * (BM25_K1 + 1.0)
                    / (found + BM25_K1 * (1.0 - BM25_B + BM25_B * length / average))
            })
            .sum::<f32>()
    });
    ranked(
        scores
            .enumerate()
            .filter(|(_, score)| *score > 0.0)
            .collect(),
    )
}

fn ranked(mut scored: Vec<(usize, f32)>) -> Vec<usize> {
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(position, _)| position).collect()
}

/// 모든 청크를 질문과의 코사인 유사도가 높은 순서로.
fn vector_ranking(
    embedder: &dyn Embedder,
    index: &dyn MemoryIndexStore,
    project: &ProjectId,
    chunks: &[String],
    query: &str,
) -> Result<Vec<usize>, String> {
    let vectors = sync_index(embedder, index, project, chunks)?;
    let query = embedder
        .embed(&[query.to_owned()], EmbedKind::Query)?
        .pop()
        .ok_or("the embedder returned nothing")?;
    Ok(ranked(
        vectors
            .iter()
            .enumerate()
            .map(|(position, vector)| (position, cosine(&query, vector)))
            .collect(),
    ))
}

/// 청크 순서대로의 벡터. 저장해 둔 것은 다시 만들지 않는다.
fn sync_index(
    embedder: &dyn Embedder,
    index: &dyn MemoryIndexStore,
    project: &ProjectId,
    chunks: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    let model = embedder.model();
    let saved = index
        .chunk_vectors(project, model)
        .map_err(|error| error.to_string())?;
    let saved_count = saved.len();
    let known: HashMap<u64, Vec<f32>> = saved
        .into_iter()
        .map(|chunk| (chunk.hash, chunk.vector))
        .collect();
    let mut seen = HashSet::new();
    let missing: Vec<String> = chunks
        .iter()
        .filter(|text| !known.contains_key(&hash(text)) && seen.insert(hash(text)))
        .cloned()
        .collect();
    let fresh = if missing.is_empty() {
        Vec::new()
    } else {
        embedder.embed(&missing, EmbedKind::Passage)?
    };
    if fresh.len() != missing.len() {
        return Err("the embedder returned a different number of vectors".into());
    }
    let mut all = known;
    all.extend(missing.iter().map(|text| hash(text)).zip(fresh));
    let vectors: Vec<Vec<f32>> = chunks
        .iter()
        .map(|text| all.get(&hash(text)).cloned().unwrap_or_default())
        .collect();
    let mut kept = HashSet::new();
    let current: Vec<ChunkVector> = chunks
        .iter()
        .zip(&vectors)
        .filter(|(text, _)| kept.insert(hash(text)))
        .map(|(text, vector)| ChunkVector {
            hash: hash(text),
            text: text.clone(),
            vector: vector.clone(),
        })
        .collect();
    if !missing.is_empty() || current.len() != saved_count {
        index
            .replace_chunk_vectors(project, model, &current)
            .map_err(|error| error.to_string())?;
    }
    Ok(vectors)
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let length = norm(a) * norm(b);
    if length == 0.0 { 0.0 } else { dot / length }
}

struct Fused {
    position: usize,
    score: f32,
    bm25_rank: Option<usize>,
    vector_rank: Option<usize>,
}

fn fuse(keyword: &[usize], vector: &[usize], bm25_weight: f32, vector_weight: f32) -> Vec<Fused> {
    let mut fused: HashMap<usize, Fused> = HashMap::new();
    for (ranking, is_keyword) in [(keyword, true), (vector, false)] {
        let weight = if is_keyword {
            bm25_weight
        } else {
            vector_weight
        };
        if weight <= 0.0 {
            continue;
        }
        for (index, &position) in ranking.iter().enumerate() {
            let entry = fused.entry(position).or_insert(Fused {
                position,
                score: 0.0,
                bm25_rank: None,
                vector_rank: None,
            });
            let rank = index + 1;
            entry.score += weight / (RRF_K + rank as f32);
            if is_keyword {
                entry.bm25_rank = Some(rank);
            } else {
                entry.vector_rank = Some(rank);
            }
        }
    }
    let mut fused: Vec<Fused> = fused.into_values().collect();
    fused.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.position.cmp(&b.position))
    });
    fused
}

/// FNV-1a. 실행·버전이 달라도 같은 값이어야 저장한 벡터를 다시 쓴다.
pub(crate) fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use domain::{session::StoreError, sys::lock};

    use super::*;

    const MEMORY: &str = "# 배포\n- 서버는 7878 포트를 쓴다.\n- 배포 전에는 `cargo test`를 돌린다.\n\n## 계정\n- 결제 담당자는 민수다.\n\n좋아하는 음료는 보리차다.";

    #[test]
    fn splits_by_item_and_keeps_the_heading_path() {
        assert_eq!(
            chunk(MEMORY),
            [
                "[배포] - 서버는 7878 포트를 쓴다.",
                "[배포] - 배포 전에는 `cargo test`를 돌린다.",
                "[배포 > 계정] - 결제 담당자는 민수다.",
                "[배포 > 계정] 좋아하는 음료는 보리차다.",
            ]
        );
    }

    #[test]
    fn splits_long_blocks() {
        let long = "가나다라 마바사아. ".repeat(200);
        let chunks = chunk(&long);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.chars().count() <= CHUNK_CHARS));
    }

    /// 검색을 늘 하도록(통째 주입 없이) 상위 `top_k`개.
    fn searching(top_k: usize) -> RetrievalConfig {
        RetrievalConfig {
            top_k,
            full_below_chars: 0,
            ..RetrievalConfig::default()
        }
    }

    #[test]
    fn keyword_search_matches_korean_with_particles() {
        let search = MemoryRetriever::keyword_only(searching(1)).search(
            &ProjectId::new("p"),
            MEMORY,
            "결제 담당자가 누구야?",
        );
        assert_eq!(search.mode, SearchMode::Bm25);
        assert_eq!(search.total_chunks, 4);
        assert!(search.hits[0].text.contains("민수"));
    }

    /// "음료"와 "마실"을 같은 뜻으로 보는 가짜 임베더.
    #[derive(Default)]
    struct Meaning {
        passages: Mutex<usize>,
    }

    impl Embedder for Meaning {
        fn model(&self) -> &str {
            "fake"
        }

        fn embed(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>, String> {
            if kind == EmbedKind::Passage {
                *lock(&self.passages) += texts.len();
            }
            Ok(texts
                .iter()
                .map(|text| {
                    let drink = text.contains("음료") || text.contains("마실");
                    vec![f32::from(u8::from(drink)), 0.1]
                })
                .collect())
        }
    }

    #[derive(Default)]
    struct Index(Mutex<Vec<ChunkVector>>);

    impl MemoryIndexStore for Index {
        fn chunk_vectors(&self, _: &ProjectId, _: &str) -> Result<Vec<ChunkVector>, StoreError> {
            Ok(lock(&self.0).clone())
        }

        fn replace_chunk_vectors(
            &self,
            _: &ProjectId,
            _: &str,
            chunks: &[ChunkVector],
        ) -> Result<(), StoreError> {
            *lock(&self.0) = chunks.to_vec();
            Ok(())
        }
    }

    #[test]
    fn hybrid_search_finds_by_meaning_and_embeds_each_chunk_once() {
        let embedder = Arc::new(Meaning::default());
        let index = Arc::new(Index::default());
        let retriever = MemoryRetriever::hybrid(
            Arc::clone(&embedder) as _,
            Arc::clone(&index) as _,
            searching(1),
        );
        let project = ProjectId::new("p");
        let search = retriever.search(&project, MEMORY, "뭘 마실까");
        assert_eq!(search.mode, SearchMode::Hybrid);
        assert!(search.hits[0].text.contains("보리차"));
        retriever.search(&project, MEMORY, "뭘 마실까");
        assert_eq!(*lock(&embedder.passages), 4);

        retriever.search(&project, "- 하나만 남김", "하나");
        assert_eq!(lock(&index.0).len(), 1);
    }

    #[test]
    fn short_memory_is_returned_whole_in_order() {
        let retriever = MemoryRetriever::keyword_only(RetrievalConfig {
            top_k: 1,
            ..RetrievalConfig::default()
        });
        let search = retriever.search(&ProjectId::new("p"), MEMORY, "보리차");
        assert_eq!(search.mode, SearchMode::Full);
        let positions: Vec<usize> = search.hits.iter().map(|hit| hit.position).collect();
        assert_eq!(positions, [0, 1, 2, 3]);

        let empty = retriever.search(&ProjectId::new("p"), "  \n", "보리차");
        assert_eq!(empty.mode, SearchMode::Empty);
        assert!(empty.hits.is_empty());
    }

    #[test]
    fn always_full_ignores_the_length() {
        let long = format!("{MEMORY}\n\n{}", "- 기타 항목\n".repeat(500));
        let search = MemoryRetriever::keyword_only(RetrievalConfig::always_full()).search(
            &ProjectId::new("p"),
            &long,
            "보리차",
        );
        assert_eq!(search.mode, SearchMode::Full);
        assert_eq!(search.hits.len(), search.total_chunks);
    }

    #[test]
    fn weights_scale_each_ranking() {
        // 키워드 1위는 0, 벡터 1위는 1. 가중치가 큰 쪽의 1위가 앞선다.
        let first = |bm25: f32, vector: f32| fuse(&[0, 1], &[1, 0], bm25, vector)[0].position;
        assert_eq!(first(2.0, 1.0), 0);
        assert_eq!(first(1.0, 2.0), 1);
        let keyword_only = fuse(&[0], &[1, 0], 1.0, 0.0);
        assert_eq!(keyword_only.len(), 1);
        assert_eq!(keyword_only[0].vector_rank, None);
    }

    #[test]
    fn a_zero_vector_weight_skips_embedding() {
        let embedder = Arc::new(Meaning::default());
        let retriever = MemoryRetriever::hybrid(
            Arc::clone(&embedder) as _,
            Arc::new(Index::default()) as _,
            RetrievalConfig {
                vector_weight: 0.0,
                ..searching(2)
            },
        );
        let search = retriever.search(&ProjectId::new("p"), MEMORY, "결제 담당자");
        assert_eq!(search.mode, SearchMode::Bm25);
        assert_eq!(*lock(&embedder.passages), 0);
    }

    /// 임베딩이 실패하면 키워드 검색으로 답한다.
    struct Broken;

    impl Embedder for Broken {
        fn model(&self) -> &str {
            "broken"
        }

        fn embed(&self, _: &[String], _: EmbedKind) -> Result<Vec<Vec<f32>>, String> {
            Err("no model".into())
        }
    }

    #[test]
    fn falls_back_to_keywords_when_embedding_fails() {
        let retriever = MemoryRetriever::hybrid(
            Arc::new(Broken) as _,
            Arc::new(Index::default()) as _,
            searching(1),
        );
        let search = retriever.search(&ProjectId::new("p"), MEMORY, "결제 담당자");
        assert_eq!(search.mode, SearchMode::Bm25);
        assert!(search.hits[0].text.contains("민수"));
    }
}
