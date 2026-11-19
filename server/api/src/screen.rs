//! 화면 WebSocket.
//!
//! - **JPEG 모드**(기본): 화면을 반복 캡처해 JPEG 바이너리로 보낸다.
//! - **H.264 모드**(`codec=h264`, 디바이스가 지원할 때): 첫 화면을 JPEG로 보낸 뒤 `video` 메시지를 보내고,
//!   이후 바이너리는 `[플래그 1바이트][Annex-B 프레임]`이다. 플래그 bit0은 키프레임이다.
//!   영상이 실패하면 `images` 메시지를 보내고 JPEG 모드로 돌아간다.
//!
//! - **스크린캐스트**(디바이스가 지원할 때, 예: 브라우저): 화면이 바뀔 때마다 오는 JPEG를 그대로 보낸다.
//!   코덱 요청과 상관없이 먼저 시도하고, 끝나면 JPEG 모드로 돌아간다.
//!
//! 해상도는 `size` 메시지로 알린다(첫 프레임 포함, 바뀔 때마다).

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use domain::{
    device::{CaptureOptions, Device, FrameStream, ImageFormat, VideoStream},
    ids::DeviceId,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    AppState,
    devices::error_response,
    h264::{AccessUnit, AnnexBSplitter, Truncated},
    ws::WS_PROTOCOL,
};

/// 웹 화면 패널에 보내는 이미지·영상의 긴 변 최대 크기.
const LONG_SIDE: u32 = 1280;
/// JPEG 프레임 간 최소 간격. 실제 속도는 캡처 시간(수백 ms)에 좌우된다.
const MIN_INTERVAL: Duration = Duration::from_millis(250);
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(1);
/// 영상 데이터가 이만큼 끊기면 마지막 NAL이 끝난 것으로 본다.
const FLUSH_AFTER: Duration = Duration::from_millis(30);
/// 영상 중 해상도(회전) 변화를 확인하는 간격. 바뀌면 녹화를 다시 시작한다.
const SIZE_CHECK: Duration = Duration::from_secs(2);
const KEYFRAME_FLAG: u8 = 1;

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ScreenMessage {
    /// 원본 해상도. 사람 조작 좌표를 디바이스 픽셀로 바꿀 때 쓴다.
    Size {
        device_width: u32,
        device_height: u32,
    },
    /// 이후 바이너리는 H.264 프레임이다. 디코더를 이 코덱으로 (다시) 설정한다.
    Video {
        codec: String,
    },
    /// 이후 바이너리는 JPEG 이미지다.
    Images,
    Error {
        message: String,
    },
}

#[derive(Debug, Deserialize)]
pub struct ScreenQuery {
    device: String,
    /// 클라이언트가 디코딩할 수 있는 영상 코덱. 지금은 `h264`만 쓴다.
    codec: Option<String>,
}

pub async fn screen(
    State(state): State<AppState>,
    Query(query): Query<ScreenQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    let video = query.codec.as_deref() == Some("h264");
    match state.devices.device(&DeviceId::new(query.device)).await {
        Ok(device) => upgrade
            .protocols([WS_PROTOCOL])
            .on_upgrade(move |socket| stream(socket, device, video)),
        Err(error) => error_response(&error),
    }
}

/// 클라이언트가 연결을 닫았다.
struct Closed;

async fn stream(mut socket: WebSocket, device: Arc<dyn Device>, video: bool) {
    let mut size = None;
    if let Ok(frames) = device.screencast(LONG_SIDE).await {
        if relay_screencast(&mut socket, frames, &mut size)
            .await
            .is_err()
        {
            return;
        }
        stream_images(&mut socket, device.as_ref(), &mut size).await;
        return;
    }
    if video {
        // 영상은 화면이 바뀔 때만 프레임이 나오므로, 첫 화면과 해상도는 JPEG로 먼저 보낸다.
        if send_image(&mut socket, device.as_ref(), &mut size)
            .await
            .is_err()
        {
            return;
        }
        match stream_video(&mut socket, device.as_ref(), &mut size).await {
            Err(Closed) => return,
            Ok(()) => {
                if send_json(&mut socket, &ScreenMessage::Images)
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    }
    stream_images(&mut socket, device.as_ref(), &mut size).await;
}

/// 영상을 보낸다. 녹화가 끝나거나 다시 시작해야 하면 새로 녹화하고, 시작부터 실패하면 돌아온다.
async fn stream_video(
    socket: &mut WebSocket,
    device: &dyn Device,
    size: &mut Option<(u32, u32)>,
) -> Result<(), Closed> {
    loop {
        // 회전으로 해상도가 바뀌었으면 사람 조작 좌표가 맞도록 먼저 알린다.
        if let Ok(current) = device.display_size().await {
            send_size(socket, size, current).await?;
        }
        let chunks = match device.video(LONG_SIDE).await {
            Ok(chunks) => chunks,
            Err(error) => {
                tracing::debug!(%error, "live video unavailable; falling back to images");
                return Ok(());
            }
        };
        match relay_video(socket, device, chunks, *size).await? {
            Recording::Ended { frames: 0 } => return Ok(()),
            Recording::Ended { .. } | Recording::Restart => {}
        }
    }
}

enum Recording {
    /// 녹화가 끝났다(시간 제한·오류). 보낸 프레임 수.
    Ended { frames: usize },
    /// 해상도가 바뀌었거나 프레임이 잘려서 새 키프레임부터 다시 녹화해야 한다.
    Restart,
}

/// 한 번의 녹화를 프레임 단위로 나눠 보낸다.
async fn relay_video(
    socket: &mut WebSocket,
    device: &dyn Device,
    mut chunks: VideoStream,
    size: Option<(u32, u32)>,
) -> Result<Recording, Closed> {
    let mut splitter = AnnexBSplitter::default();
    let mut frames = 0;
    let mut size_check = tokio::time::interval(SIZE_CHECK);
    size_check.reset();
    loop {
        let next = tokio::select! {
            next = tokio::time::timeout(FLUSH_AFTER, chunks.next()) => next,
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Closed),
                Some(Ok(_)) => continue,
            },
            _ = size_check.tick() => {
                if let Ok(current) = device.display_size().await
                    && Some(current) != size
                {
                    return Ok(Recording::Restart);
                }
                continue;
            }
        };
        let (units, ended) = match next {
            Ok(Some(Ok(chunk))) => match splitter.push(&chunk) {
                Ok(units) => (units, false),
                Err(Truncated) => {
                    tracing::debug!("a video frame was cut by an idle flush; restarting");
                    return Ok(Recording::Restart);
                }
            },
            Ok(Some(Err(error))) => {
                tracing::debug!(%error, "live video stream failed");
                (splitter.flush().into_iter().collect(), true)
            }
            Ok(None) => (splitter.flush().into_iter().collect(), true),
            Err(_idle) => (splitter.flush().into_iter().collect(), false),
        };
        for unit in units {
            send_unit(socket, unit).await?;
            frames += 1;
        }
        if ended {
            return Ok(Recording::Ended { frames });
        }
    }
}

/// 스크린캐스트 프레임을 받는 대로 보낸다. 스트림이 끝나면 돌아온다.
async fn relay_screencast(
    socket: &mut WebSocket,
    mut frames: FrameStream,
    size: &mut Option<(u32, u32)>,
) -> Result<(), Closed> {
    loop {
        let next = tokio::select! {
            next = frames.next() => next,
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Closed),
                Some(Ok(_)) => continue,
            },
        };
        match next {
            Some(Ok(frame)) => {
                send_size(socket, size, (frame.device_width, frame.device_height)).await?;
                socket
                    .send(Message::Binary(frame.bytes.into()))
                    .await
                    .map_err(|_| Closed)?;
            }
            Some(Err(error)) => {
                tracing::debug!(%error, "screencast failed");
                return Ok(());
            }
            None => return Ok(()),
        }
    }
}

async fn send_unit(socket: &mut WebSocket, unit: AccessUnit) -> Result<(), Closed> {
    if let Some(codec) = unit.codec {
        send_json(socket, &ScreenMessage::Video { codec }).await?;
    }
    let mut packet = Vec::with_capacity(unit.data.len() + 1);
    packet.push(if unit.keyframe { KEYFRAME_FLAG } else { 0 });
    packet.extend_from_slice(&unit.data);
    socket
        .send(Message::Binary(packet.into()))
        .await
        .map_err(|_| Closed)
}

async fn stream_images(socket: &mut WebSocket, device: &dyn Device, size: &mut Option<(u32, u32)>) {
    loop {
        let started = tokio::time::Instant::now();
        let wait = match send_image(socket, device, size).await {
            Ok(true) => MIN_INTERVAL.saturating_sub(started.elapsed()),
            Ok(false) => RETRY_AFTER_ERROR,
            Err(Closed) => return,
        };
        // 기다리는 동안 클라이언트가 연결을 닫으면 바로 끝낸다.
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// 화면을 한 번 캡처해 보낸다. 캡처에 실패하면 오류 메시지를 보내고 `false`를 돌려준다.
async fn send_image(
    socket: &mut WebSocket,
    device: &dyn Device,
    size: &mut Option<(u32, u32)>,
) -> Result<bool, Closed> {
    let options = CaptureOptions {
        max_long_side: Some(LONG_SIDE),
        format: ImageFormat::Jpeg,
    };
    let frame = match device.capture(options).await {
        Ok(frame) => frame,
        Err(error) => {
            let message = ScreenMessage::Error {
                message: error.to_string(),
            };
            send_json(socket, &message).await?;
            return Ok(false);
        }
    };
    send_size(socket, size, (frame.device_width, frame.device_height)).await?;
    socket
        .send(Message::Binary(frame.bytes.into()))
        .await
        .map_err(|_| Closed)?;
    Ok(true)
}

/// 해상도가 바뀌었으면 `size` 메시지를 보낸다.
async fn send_size(
    socket: &mut WebSocket,
    size: &mut Option<(u32, u32)>,
    current: (u32, u32),
) -> Result<(), Closed> {
    if *size == Some(current) {
        return Ok(());
    }
    *size = Some(current);
    let message = ScreenMessage::Size {
        device_width: current.0,
        device_height: current.1,
    };
    send_json(socket, &message).await
}

async fn send_json(socket: &mut WebSocket, message: &ScreenMessage) -> Result<(), Closed> {
    let json = serde_json::to_string(message).map_err(|_| Closed)?;
    socket
        .send(Message::Text(json.into()))
        .await
        .map_err(|_| Closed)
}
