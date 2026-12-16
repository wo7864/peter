//! 음성 인식 포트. 녹음한 소리를 글로 바꾼다. 소리는 어디에도 저장하지 않는다.

use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    /// 받아 적은 소리의 길이.
    pub audio_ms: u64,
}

#[async_trait]
pub trait Transcriber: Send + Sync {
    /// 브라우저가 녹음한 그대로의 파일(webm·mp4 등)을 받는다. 실패하면 사용자에게 보일 이유를 돌려준다.
    async fn transcribe(&self, audio: Vec<u8>) -> Result<Transcript, String>;
}
