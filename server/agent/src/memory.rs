//! 프로젝트 메모리 검색(RAG). 메모리 글을 청크로 나누고, 키워드 검색(BM25)과 벡터 검색의 순위를
//! RRF로 합쳐 질문에 가까운 청크 몇 개만 고른다.
//!
//! 벡터는 청크 해시로 저장해 새 청크만 임베딩한다. 보통은 기록을 저장할 때 뒤에서 [`MemoryRetriever::index`]가
//! 만들고, 검색은 만들어 둔 것을 메모리에 올려 쓴다(몇 개 안 되는 빈 것만 그 자리에서 만든다).
//! 임베딩 모델이 없거나 실패하면 BM25만 쓴다.
//!
//! 메모리가 짧으면(`full_below_chars` 이하) 검색하지 않고 통째로 돌려준다. 고를 것이 없을 만큼
//! 작으면 검색이 빠뜨릴 위험만 남기 때문이다. `full_below_chars`를 아주 크게 두면 예전 방식(늘 통째 주입)이다.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, TryLockError},
};

use domain::{
    ids::ProjectId,
    memory::{ChunkVector, EmbedKind, EmbedStatus, Embedder, MemoryIndexStore},
    sys::lock,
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
/// 제목 경로(`[스레드: 제목]`)에 든 말의 가중치. 본문의 말보다 약하게 친다.
const TITLE_WEIGHT: f32 = 0.5;
/// 한 번에 임베딩하는 청크 수. 작게 나눠야 뒤에서 색인하는 동안에도 질문이 곧 끼어든다.
const INDEX_BATCH: usize = 8;
/// 검색이 그 자리에서 임베딩하는 청크 수의 상한. 넘으면 뒤에서 색인한다.
const INLINE_EMBED: usize = 16;
/// 자동으로 붙일 때의 하한: 코사인 유사도. e5-small은 점수가 좁게 몰려, 평가 자료에서 관련 청크는 0.83~0.90,
/// "ㅇㅇ"·"계속해" 같은 무관한 질문은 0.84 아래였다.
const VECTOR_FLOOR: f32 = 0.84;
/// 자동으로 붙일 때의 하한: 1위 BM25 점수에 대한 비율.
const BM25_FLOOR_RATIO: f32 = 0.3;
/// 어디에나 나와 뜻이 없는 한글 두 글자.
const STOP_PAIRS: [&str; 18] = [
    "하는", "있는", "합니", "니다", "습니", "에서", "으로", "하고", "해서", "했다", "한다", "있다",
    "되는", "그리", "리고", "대한", "위해", "해줘",
];
/// 한 글자 명사 뒤에 흔히 붙는 조사.
const PARTICLES: &str = "이을를은는";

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
    /// 아직 벡터가 없어 키워드로만 본 청크 수.
    pub unindexed: usize,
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

/// 검색할 글을 청크와 말 빈도로 만들어 둔 것. 글이 바뀌지 않으면 다시 쓴다.
#[derive(Default)]
pub struct Corpus {
    chunks: Vec<String>,
    terms: Vec<ChunkTerms>,
}

impl Corpus {
    pub fn new(text: &str) -> Self {
        let chunks = chunk(text);
        let terms = chunks.iter().map(|text| ChunkTerms::new(text)).collect();
        Self { chunks, terms }
    }

    pub fn chunks(&self) -> &[String] {
        &self.chunks
    }
}

/// 검색 한 번의 조건.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<'a> {
    pub text: &'a str,
    pub top_k: usize,
    /// 관련이 약한 것은 뺀다(자동으로 붙일 때). 하나도 안 남을 수 있다.
    pub floors: bool,
    /// 청크 위치별 점수 배수(최신 기록 가산). 비었으면 모두 1.
    pub boost: &'a [f32],
}

type Vectors = HashMap<u64, Arc<Vec<f32>>>;

#[derive(Default)]
pub struct MemoryRetriever {
    vectors: Option<(Arc<dyn Embedder>, Arc<dyn MemoryIndexStore>)>,
    config: RetrievalConfig,
    /// 프로젝트별 저장된 벡터. 처음 쓸 때 DB에서 올린다.
    cache: Mutex<HashMap<ProjectId, Vectors>>,
    /// 임베딩해 넣는 일은 한 번에 하나만.
    indexing: Mutex<()>,
}

impl MemoryRetriever {
    pub fn keyword_only(config: RetrievalConfig) -> Self {
        Self {
            vectors: None,
            config: RetrievalConfig {
                top_k: config.top_k.max(1),
                ..config
            },
            cache: Mutex::default(),
            indexing: Mutex::default(),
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

    /// 임베딩 상태. 임베딩을 쓰지 않으면 `None`.
    pub fn embed_status(&self) -> Option<EmbedStatus> {
        self.vectors.as_ref().map(|(embedder, _)| embedder.status())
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
        let corpus = Corpus::new(memory);
        if !corpus.chunks.is_empty() && memory.chars().count() <= self.config.full_below_chars {
            return Search {
                hits: corpus
                    .chunks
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
                total_chunks: corpus.chunks.len(),
                mode: SearchMode::Full,
                unindexed: 0,
            };
        }
        self.rank(
            project,
            &corpus,
            &Query {
                text: query,
                top_k,
                ..Query::default()
            },
        )
    }

    pub fn rank(&self, project: &ProjectId, corpus: &Corpus, query: &Query<'_>) -> Search {
        let chunks = &corpus.chunks;
        if chunks.is_empty() {
            return Search::default();
        }
        let keyword = bm25(&corpus.terms, query.text, query.floors);
        let vector = self
            .vectors
            .as_ref()
            .filter(|_| self.config.vector_weight > 0.0);
        let mut unindexed = 0;
        let vector = vector.and_then(|(embedder, index)| {
            let ranking = off_runtime(|| {
                self.vector_ranking(embedder.as_ref(), index.as_ref(), project, chunks, query)
            });
            match ranking {
                Ok((ranking, missing)) => {
                    unindexed = missing;
                    Some(ranking)
                }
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
        let mut fused = fuse(
            &keyword,
            vector.as_deref().unwrap_or_default(),
            self.config.bm25_weight,
            self.config.vector_weight,
        );
        if !query.boost.is_empty() {
            for entry in &mut fused {
                entry.score *= query.boost.get(entry.position).copied().unwrap_or(1.0);
            }
            sort_fused(&mut fused);
        }
        let hits = fused
            .into_iter()
            .take(query.top_k.max(1))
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
            unindexed,
        }
    }

    /// 빈 벡터를 만들어 넣고, 글에서 사라진 청크의 벡터는 지운다. 오래 걸릴 수 있다.
    pub fn index(&self, project: &ProjectId, corpus: &Corpus) -> Result<(), String> {
        let Some((embedder, index)) = &self.vectors else {
            return Ok(());
        };
        let _one = lock(&self.indexing);
        let saved = self.saved(embedder.as_ref(), index.as_ref(), project)?;
        let current: HashSet<u64> = corpus.chunks.iter().map(|text| hash(text)).collect();
        let stale: Vec<u64> = saved
            .keys()
            .copied()
            .filter(|key| !current.contains(key))
            .collect();
        if !stale.is_empty() {
            index
                .delete_chunk_vectors(project, embedder.model(), &stale)
                .map_err(|error| error.to_string())?;
            if let Some(vectors) = lock(&self.cache).get_mut(project) {
                for key in &stale {
                    vectors.remove(key);
                }
            }
        }
        let missing = missing_chunks(&saved, &corpus.chunks);
        for batch in missing.chunks(INDEX_BATCH) {
            self.embed_into(embedder.as_ref(), index.as_ref(), project, batch)?;
        }
        Ok(())
    }

    /// 저장한 벡터를 다시 읽게 한다(DB에서 지운 뒤).
    pub fn forget(&self, project: &ProjectId) {
        if let Some((_, index)) = &self.vectors {
            lock(&self.cache).remove(project);
            if let Err(error) = index.clear_chunk_vectors(project) {
                tracing::warn!(%error, "failed to clear the search vectors");
            }
        }
    }

    fn saved(
        &self,
        embedder: &dyn Embedder,
        index: &dyn MemoryIndexStore,
        project: &ProjectId,
    ) -> Result<Vectors, String> {
        if let Some(vectors) = lock(&self.cache).get(project) {
            return Ok(vectors.clone());
        }
        let loaded: Vectors = index
            .chunk_vectors(project, embedder.model())
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|chunk| (chunk.hash, Arc::new(chunk.vector)))
            .collect();
        lock(&self.cache).insert(project.clone(), loaded.clone());
        Ok(loaded)
    }

    fn embed_into(
        &self,
        embedder: &dyn Embedder,
        index: &dyn MemoryIndexStore,
        project: &ProjectId,
        texts: &[String],
    ) -> Result<(), String> {
        let fresh = embedder.embed(texts, EmbedKind::Passage)?;
        if fresh.len() != texts.len() {
            return Err("the embedder returned a different number of vectors".into());
        }
        let chunks: Vec<ChunkVector> = texts
            .iter()
            .zip(fresh)
            .map(|(text, vector)| ChunkVector {
                hash: hash(text),
                text: text.clone(),
                vector,
            })
            .collect();
        index
            .put_chunk_vectors(project, embedder.model(), &chunks)
            .map_err(|error| error.to_string())?;
        let mut cache = lock(&self.cache);
        let vectors = cache.entry(project.clone()).or_default();
        for chunk in chunks {
            vectors.insert(chunk.hash, Arc::new(chunk.vector));
        }
        Ok(())
    }

    /// 질문과의 코사인 유사도가 높은 순서의 청크 위치와, 아직 벡터가 없는 청크 수.
    fn vector_ranking(
        &self,
        embedder: &dyn Embedder,
        index: &dyn MemoryIndexStore,
        project: &ProjectId,
        chunks: &[String],
        query: &Query<'_>,
    ) -> Result<(Vec<usize>, usize), String> {
        let saved = self.saved(embedder, index, project)?;
        let missing = missing_chunks(&saved, chunks);
        if !missing.is_empty() && missing.len() <= INLINE_EMBED {
            let free = match self.indexing.try_lock() {
                Ok(guard) => Some(guard),
                Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            };
            if free.is_some() {
                self.embed_into(embedder, index, project, &missing)?;
            }
        }
        let saved = self.saved(embedder, index, project)?;
        let query_vector = embedder
            .embed(&[query.text.to_owned()], EmbedKind::Query)?
            .pop()
            .ok_or("the embedder returned nothing")?;
        let mut unindexed = 0;
        let scored = chunks
            .iter()
            .enumerate()
            .filter_map(|(position, text)| match saved.get(&hash(text)) {
                Some(vector) => Some((position, cosine(&query_vector, vector))),
                None => {
                    unindexed += 1;
                    None
                }
            })
            .filter(|(_, score)| !query.floors || *score >= VECTOR_FLOOR)
            .collect();
        Ok((ranked(scored), unindexed))
    }
}

fn missing_chunks(saved: &Vectors, chunks: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    chunks
        .iter()
        .filter(|text| !saved.contains_key(&hash(text)) && seen.insert(hash(text)))
        .cloned()
        .collect()
}

/// 임베딩 추론처럼 막는 일은 런타임의 다른 작업이 밀리지 않게 알린 뒤 한다.
fn off_runtime<T>(job: impl FnOnce() -> T) -> T {
    use tokio::runtime::{Handle, RuntimeFlavor};
    match Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(job)
        }
        _ => job(),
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

/// 영문·숫자는 단어(흔한 어미는 뗀다), 한글 등은 글자 2개씩(bigram). 조사가 붙어도 어간이 겹치면 걸린다.
/// 한 글자 명사에 조사가 붙은 두 글자는 앞 글자도 넣는다("봇이"와 "봇을").
pub(crate) fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut other: Vec<char> = Vec::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        let ascii = c.is_ascii_alphanumeric();
        let wide = !c.is_ascii() && c.is_alphanumeric();
        if !ascii && !word.is_empty() {
            tokens.push(stem(std::mem::take(&mut word)));
        }
        if !wide && !other.is_empty() {
            if other.len() == 1 {
                tokens.push(other[0].to_string());
            }
            if other.len() == 2 && PARTICLES.contains(other[1]) {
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

fn stem(mut word: String) -> String {
    for (suffix, shortest) in [("ing", 6), ("ed", 5), ("s", 4)] {
        if word.len() >= shortest && word.ends_with(suffix) && !word.ends_with("ss") {
            word.truncate(word.len() - suffix.len());
            break;
        }
    }
    word
}

/// 청크 하나의 말 빈도. 제목 경로의 말은 약하게 치고, 종류 이름(`메모리:` 등)은 뺀다.
struct ChunkTerms {
    body: HashMap<String, f32>,
    title: HashSet<String>,
    length: f32,
}

impl ChunkTerms {
    fn new(chunk: &str) -> Self {
        let (path, text) = chunk
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
            .unwrap_or(("", chunk));
        let path = path.split_once(": ").map_or(path, |(_, title)| title);
        let tokens = tokenize(text);
        let length = tokens.len() as f32;
        let mut body: HashMap<String, f32> = HashMap::new();
        for token in tokens {
            *body.entry(token).or_default() += 1.0;
        }
        Self {
            body,
            title: tokenize(path).into_iter().collect(),
            length,
        }
    }

    fn frequency(&self, term: &str) -> f32 {
        let title = if self.title.contains(term) {
            TITLE_WEIGHT
        } else {
            0.0
        };
        self.body.get(term).copied().unwrap_or(0.0) + title
    }
}

/// BM25 점수가 0보다 큰 청크의 위치를 높은 순서로. `floors`면 본문에 겹치는 말이 둘(질문의 말이 하나면 하나)
/// 이상이고 1위 점수의 일정 비율을 넘는 것만.
fn bm25(documents: &[ChunkTerms], query: &str, floors: bool) -> Vec<usize> {
    let count = documents.len() as f32;
    let average = documents.iter().map(|d| d.length).sum::<f32>() / count.max(1.0);
    let terms: HashSet<String> = tokenize(query)
        .into_iter()
        .filter(|term| !STOP_PAIRS.contains(&term.as_str()))
        .collect();
    let mut scores = vec![0.0f32; documents.len()];
    let mut matched = vec![0usize; documents.len()];
    for term in &terms {
        let found: Vec<(usize, f32)> = documents
            .iter()
            .enumerate()
            .map(|(position, document)| (position, document.frequency(term)))
            .filter(|(_, frequency)| *frequency > 0.0)
            .collect();
        let with_term = found.len() as f32;
        let idf = ((count - with_term + 0.5) / (with_term + 0.5) + 1.0).ln();
        for (position, frequency) in found {
            let document = &documents[position];
            let length = BM25_K1 * (1.0 - BM25_B + BM25_B * document.length / average.max(1.0));
            scores[position] += idf * frequency * (BM25_K1 + 1.0) / (frequency + length);
            matched[position] += usize::from(document.body.contains_key(term));
        }
    }
    let best = scores.iter().copied().fold(0.0f32, f32::max);
    let needed = terms.len().min(2);
    ranked(
        scores
            .into_iter()
            .enumerate()
            .filter(|(_, score)| *score > 0.0)
            .filter(|(position, score)| {
                !floors || (matched[*position] >= needed && *score >= best * BM25_FLOOR_RATIO)
            })
            .collect(),
    )
}

fn ranked(mut scored: Vec<(usize, f32)>) -> Vec<usize> {
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(position, _)| position).collect()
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
    sort_fused(&mut fused);
    fused
}

fn sort_fused(fused: &mut [Fused]) {
    fused.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.position.cmp(&b.position))
    });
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

        fn put_chunk_vectors(
            &self,
            _: &ProjectId,
            _: &str,
            chunks: &[ChunkVector],
        ) -> Result<(), StoreError> {
            lock(&self.0).extend_from_slice(chunks);
            Ok(())
        }

        fn delete_chunk_vectors(
            &self,
            _: &ProjectId,
            _: &str,
            hashes: &[u64],
        ) -> Result<(), StoreError> {
            lock(&self.0).retain(|chunk| !hashes.contains(&chunk.hash));
            Ok(())
        }

        fn clear_chunk_vectors(&self, _: &ProjectId) -> Result<(), StoreError> {
            lock(&self.0).clear();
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

        // 다른 글을 검색해도 벡터를 지우지 않고, 색인할 때만 사라진 청크를 지운다.
        retriever.search(&project, "- 하나만 남김", "하나");
        assert_eq!(lock(&index.0).len(), 5);
        assert!(
            retriever
                .index(&project, &Corpus::new("- 하나만 남김"))
                .is_ok()
        );
        assert_eq!(lock(&index.0).len(), 1);
    }

    #[test]
    fn floors_drop_weak_matches_and_titles_count_less() {
        let corpus = Corpus::new(
            "# 스레드: 배포\n\n점심은 김치찌개였다.\n\n# 스레드: 점심\n\n배포 포트는 7878이다.",
        );
        let retriever = MemoryRetriever::keyword_only(searching(5));
        let ask = |text: &str, floors: bool| {
            retriever.rank(
                &ProjectId::new("p"),
                &corpus,
                &Query {
                    text,
                    top_k: 5,
                    floors,
                    boost: &[],
                },
            )
        };
        assert_eq!(ask("배포 포트", false).hits[0].position, 1);
        assert_eq!(ask("배포 포트", true).hits.len(), 1);
        assert!(ask("ㅇㅇ 계속해", true).hits.is_empty());
    }

    #[test]
    fn tokens_ignore_particles_and_english_endings() {
        assert!(tokenize("봇이").contains(&"봇".to_owned()));
        assert!(tokenize("봇을").contains(&"봇".to_owned()));
        assert_eq!(tokenize("deploying deploys deploy"), ["deploy"; 3]);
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
