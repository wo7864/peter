//! 화면 WebSocket. 디바이스 화면을 계속 캡처해 JPEG 바이너리 프레임으로 보낸다.
//! 해상도가 바뀌면(첫 프레임 포함) 프레임 앞에 `size` 메시지를 보낸다.

use std::{sync::Arc, time::Duration};

use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use domain::{
    device::{CaptureOptions, Device, ImageFormat},
    ids::DeviceId,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{AppState, devices::error_response, ws::WS_PROTOCOL};

/// 웹 화면 패널에 보내는 이미지 크기.
const LONG_SIDE: u32 = 1280;
/// 프레임 간 최소 간격. 실제 속도는 캡처 시간(수백 ms)에 좌우된다.
const MIN_INTERVAL: Duration = Duration::from_millis(250);
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(1);

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ScreenMessage {
    /// 원본 해상도. 사람 조작 좌표를 디바이스 픽셀로 바꿀 때 쓴다.
    Size {
        device_width: u32,
        device_height: u32,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Deserialize)]
pub struct ScreenQuery {
    device: String,
}

pub async fn screen(
    State(state): State<AppState>,
    Query(query): Query<ScreenQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    match state.devices.device(&DeviceId::new(query.device)).await {
        Ok(device) => upgrade
            .protocols([WS_PROTOCOL])
            .on_upgrade(move |socket| stream(socket, device)),
        Err(error) => error_response(&error),
    }
}

async fn stream(mut socket: WebSocket, device: Arc<dyn Device>) {
    let options = CaptureOptions {
        max_long_side: Some(LONG_SIDE),
        format: ImageFormat::Jpeg,
    };
    let mut size = None;
    loop {
        let started = tokio::time::Instant::now();
        let wait = match device.capture(options).await {
            Ok(frame) => {
                let current = (frame.device_width, frame.device_height);
                if size != Some(current) {
                    size = Some(current);
                    let message = ScreenMessage::Size {
                        device_width: current.0,
                        device_height: current.1,
                    };
                    if send_json(&mut socket, &message).await.is_err() {
                        return;
                    }
                }
                if socket
                    .send(Message::Binary(frame.bytes.into()))
                    .await
                    .is_err()
                {
                    return;
                }
                MIN_INTERVAL.saturating_sub(started.elapsed())
            }
            Err(error) => {
                let message = ScreenMessage::Error {
                    message: error.to_string(),
                };
                if send_json(&mut socket, &message).await.is_err() {
                    return;
                }
                RETRY_AFTER_ERROR
            }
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

async fn send_json(socket: &mut WebSocket, message: &ScreenMessage) -> Result<(), axum::Error> {
    let json = serde_json::to_string(message).map_err(axum::Error::new)?;
    socket.send(Message::Text(json.into())).await
}
