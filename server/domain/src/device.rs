//! 디바이스 포트. 화면 패널과 사람 조작에 필요한 공통 동작만 정의한다.
//! 플랫폼마다 다른 동작(앱 실행, 창 지정 등)은 각 어댑터의 툴셋이 직접 제공한다.

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::ids::DeviceId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Platform {
    Android,
    Windows,
    Browser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub platform: Platform,
    pub name: String,
}

/// 디바이스 픽셀 좌표.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

impl ImageFormat {
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureOptions {
    /// 긴 변을 이 크기 이하로 줄인다. `None`이면 원본 크기.
    pub max_long_side: Option<u32>,
    pub format: ImageFormat,
}

/// 캡처한 화면. `width`/`height`는 이미지 크기, `device_*`는 원본 해상도다.
#[derive(Debug, Clone)]
pub struct Frame {
    pub bytes: Vec<u8>,
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub device_width: u32,
    pub device_height: u32,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum DeviceError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    Failed(String),
    #[error("{0}")]
    Unsupported(String),
}

/// 실시간 화면 영상. H.264 Annex-B 바이트를 받은 대로 흘려보낸다(경계는 NAL 단위와 무관하다).
pub type VideoStream = BoxStream<'static, Result<Vec<u8>, DeviceError>>;

/// 화면이 바뀔 때마다 오는 이미지 프레임(예: CDP 스크린캐스트).
pub type FrameStream = BoxStream<'static, Result<Frame, DeviceError>>;

#[async_trait]
pub trait Device: Send + Sync {
    fn info(&self) -> DeviceInfo;
    async fn capture(&self, options: CaptureOptions) -> Result<Frame, DeviceError>;
    async fn tap(&self, at: Point) -> Result<(), DeviceError>;
    async fn swipe(&self, from: Point, to: Point, duration_ms: u32) -> Result<(), DeviceError>;
    /// 플랫폼별 키 이름(`back`, `home` 등).
    async fn press_key(&self, key: &str) -> Result<(), DeviceError>;
    /// 포커스된 입력란에 텍스트를 넣는다.
    async fn type_text(&self, text: &str) -> Result<(), DeviceError>;

    /// 마우스 휠 스크롤. 지원하지 않는 디바이스(예: Android)는 `Unsupported`.
    async fn scroll(&self, at: Point, dx: i32, dy: i32) -> Result<(), DeviceError> {
        let _ = (at, dx, dy);
        Err(DeviceError::Unsupported(
            "this device does not support wheel scroll".into(),
        ))
    }

    /// 긴 변이 `max_long_side` 이하인 실시간 영상. 지원하지 않으면 `Unsupported`.
    async fn video(&self, max_long_side: u32) -> Result<VideoStream, DeviceError> {
        let _ = max_long_side;
        Err(DeviceError::Unsupported(
            "this device does not support live video".into(),
        ))
    }

    /// 화면이 바뀔 때마다 긴 변이 `max_long_side` 이하인 JPEG 프레임을 보내는 스트림.
    /// 지원하지 않으면 `Unsupported`이고, 화면 패널은 반복 캡처로 대신한다.
    async fn screencast(&self, max_long_side: u32) -> Result<FrameStream, DeviceError> {
        let _ = max_long_side;
        Err(DeviceError::Unsupported(
            "this device does not support screencast".into(),
        ))
    }

    /// 지금 화면 해상도(회전 반영, 픽셀). 기본 구현은 화면을 한 번 캡처한다.
    async fn display_size(&self) -> Result<(u32, u32), DeviceError> {
        let frame = self
            .capture(CaptureOptions {
                max_long_side: Some(1),
                format: ImageFormat::Png,
            })
            .await?;
        Ok((frame.device_width, frame.device_height))
    }
}

#[async_trait]
pub trait DeviceCatalog: Send + Sync {
    async fn devices(&self) -> Result<Vec<Arc<dyn Device>>, DeviceError>;

    async fn device(&self, id: &DeviceId) -> Result<Arc<dyn Device>, DeviceError> {
        self.devices()
            .await?
            .into_iter()
            .find(|device| &device.info().id == id)
            .ok_or_else(|| DeviceError::NotFound(format!("device `{id}` is not connected")))
    }
}

/// 에뮬레이터(AVD) 목록과 실행.
#[async_trait]
pub trait EmulatorControl: Send + Sync {
    async fn emulators(&self) -> Result<Vec<String>, DeviceError>;
    async fn start_emulator(&self, name: &str) -> Result<(), DeviceError>;
}

/// 내장 브라우저 상태. 화면 패널의 실행 버튼과 주소 입력란에 쓴다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BrowserStatus {
    pub running: bool,
    /// 데스크톱 앱 안의 브라우저를 쓰는지.
    pub embedded: bool,
    /// 실제 Chrome 창으로 띄우는지(`false`면 화면 없는 헤드리스).
    pub windowed: bool,
    /// 현재 탭의 URL과 제목. 꺼져 있으면 `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
}

/// 화면 패널에서 하는 브라우저 이동.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum BrowserNavigation {
    Url { url: String },
    Back,
    Forward,
    Reload,
}

/// 내장 브라우저 실행과 이동(사람 조작용).
#[async_trait]
pub trait BrowserControl: Send + Sync {
    async fn status(&self) -> BrowserStatus;
    async fn start(&self) -> Result<(), DeviceError>;
    async fn navigate(&self, to: BrowserNavigation) -> Result<(), DeviceError>;
    async fn resize(&self, width: u32, height: u32) -> Result<(), DeviceError> {
        let _ = (width, height);
        Ok(())
    }
    /// 실제 Chrome 창을 앞으로 가져온다.
    async fn focus(&self) -> Result<(), DeviceError> {
        Ok(())
    }
}
