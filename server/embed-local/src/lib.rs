//! Embedder 어댑터: 로컬 ONNX 모델(fastembed)로 글을 벡터로 바꾼다.
//!
//! 모델은 `intfloat/multilingual-e5-small`(384차원, 한국어 포함). e5 계열은 질문에 `query: `,
//! 문서에 `passage: `를 붙여야 제 성능이 나온다.
//!
//! 모델 파일은 [`LocalEmbedder::prepare`]가 Hugging Face에서 고정한 리비전으로 내려받아 `dir`에 둔다.
//! 공개 모델이라 토큰을 쓰지 않는다(hf-hub는 PC에 저장된 토큰을 늘 붙여, 토큰이 만료되면 401로 실패한다).
//! 파일이 아직 없거나 불러오기에 실패하면 오류를 돌려주고, 부르는 쪽(메모리 검색)은 키워드 검색만 쓴다.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use domain::{
    memory::{EmbedKind, Embedder},
    sys::lock,
};
use fastembed::{
    InitOptionsUserDefined, Pooling, TextEmbedding, TokenizerFiles, UserDefinedEmbeddingModel,
};

pub const MODEL: &str = "intfloat/multilingual-e5-small";
/// 내려받을 리비전(2026-12 기준 main).
const REVISION: &str = "614241f622f53c4eeff9890bdc4f31cfecc418b3";
/// 내려받을 파일(저장소 안 경로).
const FILES: [&str; 5] = [
    "onnx/model.onnx",
    "tokenizer.json",
    "config.json",
    "special_tokens_map.json",
    "tokenizer_config.json",
];
const BATCH: usize = 32;

enum State {
    NotLoaded,
    Ready(Box<TextEmbedding>),
    /// 파일은 있는데 불러오지 못했다. 다시 시도하지 않는다.
    Broken(String),
}

pub struct LocalEmbedder {
    dir: PathBuf,
    state: Mutex<State>,
}

impl LocalEmbedder {
    /// `cache_dir` 아래 모델·리비전별 폴더에 파일을 둔다.
    pub fn new(cache_dir: &Path) -> Self {
        Self {
            dir: cache_dir.join("multilingual-e5-small").join(REVISION),
            state: Mutex::new(State::NotLoaded),
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name.replace('/', "_"))
    }

    pub fn downloaded(&self) -> bool {
        FILES.iter().all(|name| self.file(name).is_file())
    }

    /// 없는 모델 파일을 내려받는다. 이미 있으면 바로 끝난다.
    pub async fn prepare(&self) -> Result<(), String> {
        if self.downloaded() {
            return Ok(());
        }
        tokio::fs::create_dir_all(&self.dir)
            .await
            .map_err(|error| format!("cannot create {}: {error}", self.dir.display()))?;
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| error.to_string())?;
        for name in FILES {
            let path = self.file(name);
            if path.is_file() {
                continue;
            }
            let url = format!("https://huggingface.co/{MODEL}/resolve/{REVISION}/{name}");
            download(&client, &url, &path).await?;
            tracing::info!(file = name, "embedding model file downloaded");
        }
        Ok(())
    }

    fn load(&self) -> Result<TextEmbedding, String> {
        let read = |name: &str| {
            std::fs::read(self.file(name)).map_err(|error| format!("cannot read {name}: {error}"))
        };
        let tokenizer = TokenizerFiles {
            tokenizer_file: read("tokenizer.json")?,
            config_file: read("config.json")?,
            special_tokens_map_file: read("special_tokens_map.json")?,
            tokenizer_config_file: read("tokenizer_config.json")?,
        };
        let model = UserDefinedEmbeddingModel::new(read("onnx/model.onnx")?, tokenizer)
            .with_pooling(Pooling::Mean);
        TextEmbedding::try_new_from_user_defined(model, InitOptionsUserDefined::default())
            .map_err(|error| with_causes(&error))
    }
}

async fn download(client: &reqwest::Client, url: &str, path: &Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;

    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("download failed: {}", error.without_url()))?;
    let partial = path.with_extension("part");
    let mut file = tokio::fs::File::create(&partial)
        .await
        .map_err(|error| format!("cannot write {}: {error}", partial.display()))?;
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(|error| format!("download failed: {}", error.without_url()))?
    {
        file.write_all(&bytes)
            .await
            .map_err(|error| error.to_string())?;
    }
    file.flush().await.map_err(|error| error.to_string())?;
    drop(file);
    tokio::fs::rename(&partial, path)
        .await
        .map_err(|error| error.to_string())
}

/// 오류와 그 원인들을 한 줄로.
fn with_causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// e5 규칙의 앞머리를 붙인다.
pub fn prefixed(text: &str, kind: EmbedKind) -> String {
    match kind {
        EmbedKind::Query => format!("query: {text}"),
        EmbedKind::Passage => format!("passage: {text}"),
    }
}

impl Embedder for LocalEmbedder {
    fn model(&self) -> &str {
        MODEL
    }

    fn embed(&self, texts: &[String], kind: EmbedKind) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let mut state = lock(&self.state);
        if matches!(*state, State::NotLoaded) {
            if !self.downloaded() {
                return Err("the embedding model is not downloaded yet".into());
            }
            let started = std::time::Instant::now();
            *state = match self.load() {
                Ok(model) => {
                    tracing::info!(
                        model = MODEL,
                        ms = started.elapsed().as_millis() as u64,
                        "embedding model loaded"
                    );
                    State::Ready(Box::new(model))
                }
                Err(error) => {
                    tracing::warn!(%error, model = MODEL, "embedding model unavailable");
                    State::Broken(error)
                }
            };
        }
        match &mut *state {
            State::Ready(model) => {
                let inputs: Vec<String> = texts.iter().map(|text| prefixed(text, kind)).collect();
                model
                    .embed(&inputs, Some(BATCH))
                    .map_err(|error| with_causes(&error))
            }
            State::Broken(error) => Err(error.clone()),
            State::NotLoaded => Err("the embedding model is not loaded".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_e5_prefixes() {
        assert_eq!(prefixed("배포 포트", EmbedKind::Query), "query: 배포 포트");
        assert_eq!(prefixed("7878", EmbedKind::Passage), "passage: 7878");
    }

    #[test]
    fn fails_without_the_model_files_and_tries_again_later() {
        let embedder = LocalEmbedder::new(Path::new("does-not-exist"));
        assert_eq!(embedder.embed(&[], EmbedKind::Query), Ok(Vec::new()));
        assert!(embedder.embed(&["x".into()], EmbedKind::Query).is_err());
        assert!(matches!(*lock(&embedder.state), State::NotLoaded));
    }

    /// 실제 모델을 내려받아 확인한다: `AGENT_EMBED_CACHE=<폴더> cargo test -p embed-local -- --ignored`.
    #[tokio::test]
    #[ignore = "downloads the model"]
    async fn similar_sentences_are_closer() {
        let dir = std::env::var("AGENT_EMBED_CACHE").unwrap_or_else(|_| "embed-cache".into());
        let embedder = LocalEmbedder::new(Path::new(&dir));
        assert_eq!(embedder.prepare().await, Ok(()));
        let passages = embedder.embed(
            &[
                "서버는 7878 포트에서 돈다.".into(),
                "점심은 김치찌개를 먹었다.".into(),
            ],
            EmbedKind::Passage,
        );
        let query = embedder.embed(&["서버 포트 번호가 뭐야?".into()], EmbedKind::Query);
        let (Ok(passages), Ok(query)) = (passages, query) else {
            panic!("embedding failed");
        };
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        assert_eq!(query[0].len(), 384);
        assert!(dot(&query[0], &passages[0]) > dot(&query[0], &passages[1]));
    }
}
