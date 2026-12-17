//! 음성 명령: 녹음을 글로 바꿔 돌려준다. 보내는 것은 화면이 `messages` API로 한다.

use std::time::Instant;

use axum::{
    Json,
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use ts_rs::TS;

use crate::AppState;

/// 2분 녹음이 여유 있게 들어가는 크기.
pub const MAX_AUDIO_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct TranscribeResponse {
    pub text: String,
    /// 받아 적은 소리의 길이(ms).
    #[ts(type = "number")]
    pub audio_ms: u64,
    /// 받아 적는 데 걸린 시간(ms). 모델을 새로 올리면 길어진다.
    #[ts(type = "number")]
    pub latency_ms: u64,
}

pub async fn transcribe(State(state): State<AppState>, audio: Bytes) -> Response {
    let Some(voice) = &state.voice else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "음성 인식 환경이 준비되지 않았습니다.",
        )
            .into_response();
    };
    if audio.is_empty() {
        return (StatusCode::BAD_REQUEST, "녹음이 비어 있습니다.").into_response();
    }
    let started = Instant::now();
    match voice.transcribe(audio.to_vec()).await {
        Ok(transcript) => Json(TranscribeResponse {
            text: transcript.text,
            audio_ms: transcript.audio_ms,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
        .into_response(),
        Err(message) => (StatusCode::BAD_GATEWAY, message).into_response(),
    }
}
