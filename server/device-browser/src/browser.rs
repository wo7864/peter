//! 내장 브라우저 디바이스. 첫 도구 호출이나 화면 패널의 실행 버튼으로 전용 Chrome을 띄운다.

use std::{
    io::Cursor,
    sync::{Arc, Mutex, PoisonError},
};

use async_trait::async_trait;
use domain::{
    device::{
        BrowserControl, BrowserNavigation, BrowserStatus, CaptureOptions, Device, DeviceError,
        DeviceInfo, Frame, FrameStream, ImageFormat, Platform, Point,
    },
    ids::DeviceId,
};
use image::{DynamicImage, codecs::jpeg::JpegEncoder, imageops::FilterType};

use crate::{
    chrome::{self, BrowserConfig, VIEWPORT},
    instance::Instance,
    keys, screencast,
};

/// 디바이스 id. 브라우저는 하나만 둔다.
pub const BROWSER_ID: &str = "browser";
const JPEG_QUALITY: u8 = 80;

pub struct Browser {
    config: BrowserConfig,
    /// 동시에 두 번 띄우지 않게 실행을 한 줄로 세운다.
    launching: tokio::sync::Mutex<()>,
    instance: Mutex<Option<Arc<Instance>>>,
}

impl Browser {
    pub fn new(config: BrowserConfig) -> Self {
        Self {
            config,
            launching: tokio::sync::Mutex::new(()),
            instance: Mutex::new(None),
        }
    }

    /// 살아 있는 브라우저. 꺼졌으면 `None`.
    pub(crate) fn running(&self) -> Option<Arc<Instance>> {
        let mut slot = self.instance.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_some_and(|instance| !instance.is_alive()) {
            *slot = None;
        }
        slot.clone()
    }

    /// 브라우저가 꺼져 있으면 띄운다.
    pub(crate) async fn ensure(&self) -> Result<Arc<Instance>, DeviceError> {
        if let Some(instance) = self.preferred().await {
            return Ok(instance);
        }
        let _launching = self.launching.lock().await;
        if let Some(instance) = self.preferred().await {
            return Ok(instance);
        }
        let instance = Instance::launch(&self.config).await?;
        *self.instance.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&instance));
        Ok(instance)
    }

    /// 계속 쓸 수 있는 브라우저. Chrome을 쓰는 중에 데스크톱 앱이 켜졌으면 앱 안 브라우저로 옮겨 간다.
    async fn preferred(&self) -> Option<Arc<Instance>> {
        let instance = self.running()?;
        if !instance.embedded() && chrome::webview_endpoint(&self.config).await.is_some() {
            return None;
        }
        Some(instance)
    }

    /// 지금 탭에 주소를 열고 다 뜰 때까지 기다린다. 꺼져 있으면 띄운다.
    pub async fn open_page(&self, url: &str) -> Result<(), DeviceError> {
        let instance = self.ensure().await?;
        let _driving = instance.drive().await;
        let (tab, session) = instance.current_session().await?;
        instance.goto(&session, &tab.target, url).await.map(drop)
    }

    /// 지금 탭의 주소.
    pub async fn page_url(&self) -> Result<String, DeviceError> {
        let instance = self.ensure().await?;
        Ok(instance.current_tab().await?.url)
    }

    /// 지금 탭에서 식을 실행하고 값을 JSON 글로 돌려준다.
    pub async fn run_script(&self, expression: &str) -> Result<String, DeviceError> {
        let instance = self.ensure().await?;
        let _driving = instance.drive().await;
        let (_, session) = instance.current_session().await?;
        instance.evaluate(&session, expression).await
    }

    /// 사람 조작용. 브라우저를 새로 띄우지 않는다.
    fn require(&self) -> Result<Arc<Instance>, DeviceError> {
        self.running().ok_or_else(|| {
            DeviceError::NotFound(
                "the browser is not running; start it from the screen panel".into(),
            )
        })
    }
}

#[async_trait]
impl Device for Browser {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId::new(BROWSER_ID),
            platform: Platform::Browser,
            name: "Browser".into(),
        }
    }

    async fn capture(&self, options: CaptureOptions) -> Result<Frame, DeviceError> {
        let instance = self.require()?;
        let (_, session) = instance.current_session().await?;
        let shot = instance.screenshot(&session).await?;
        let (width, height) = match options.max_long_side {
            Some(max) => device_kit::geometry::fit(shot.width, shot.height, max),
            None => (shot.width, shot.height),
        };
        let bytes = if (width, height) == (shot.width, shot.height)
            && options.format == ImageFormat::Jpeg
        {
            shot.bytes
        } else {
            tokio::task::spawn_blocking(move || {
                reencode(&shot.bytes, width, height, options.format)
            })
            .await
            .map_err(|error| DeviceError::Failed(format!("image task failed: {error}")))??
        };
        Ok(Frame {
            bytes,
            format: options.format,
            width,
            height,
            device_width: shot.width,
            device_height: shot.height,
        })
    }

    async fn tap(&self, at: Point) -> Result<(), DeviceError> {
        let instance = self.require()?;
        let (_, session) = instance.current_session().await?;
        instance.click(&session, at, "left", 1).await
    }

    async fn swipe(&self, from: Point, to: Point, duration_ms: u32) -> Result<(), DeviceError> {
        let instance = self.require()?;
        let (_, session) = instance.current_session().await?;
        instance.drag(&session, from, to, duration_ms).await
    }

    /// `enter`, `backspace`, `ctrl+a`처럼 `keys` 모듈의 이름을 받는다.
    async fn press_key(&self, key: &str) -> Result<(), DeviceError> {
        let key = keys::parse(key)?;
        let instance = self.require()?;
        let (_, session) = instance.current_session().await?;
        instance.key(&session, &key).await
    }

    async fn type_text(&self, text: &str) -> Result<(), DeviceError> {
        let instance = self.require()?;
        let (_, session) = instance.current_session().await?;
        instance.insert_text(&session, text).await
    }

    async fn scroll(&self, at: Point, dx: i32, dy: i32) -> Result<(), DeviceError> {
        let instance = self.require()?;
        let (_, session) = instance.current_session().await?;
        instance.wheel(&session, at, dx, dy).await
    }

    async fn screencast(&self, max_long_side: u32) -> Result<FrameStream, DeviceError> {
        let instance = self.require()?;
        Ok(screencast::subscribe(&instance, max_long_side).await)
    }

    async fn display_size(&self) -> Result<(u32, u32), DeviceError> {
        Ok(self
            .running()
            .map_or(VIEWPORT, |instance| instance.viewport()))
    }
}

#[async_trait]
impl BrowserControl for Browser {
    async fn status(&self) -> BrowserStatus {
        let running = match self.running() {
            Some(_) => self.ensure().await.ok(),
            None => None,
        };
        let embedded = match &running {
            Some(instance) => instance.embedded(),
            None => chrome::webview_endpoint(&self.config).await.is_some(),
        };
        let windowed = !self.config.headless && !embedded;
        let Some(instance) = running else {
            return BrowserStatus {
                running: false,
                embedded,
                windowed,
                url: None,
                title: None,
            };
        };
        let tab = instance.current_tab().await.ok();
        BrowserStatus {
            running: true,
            embedded,
            windowed,
            url: tab.as_ref().map(|tab| tab.url.clone()),
            title: tab.map(|tab| tab.title),
        }
    }

    async fn start(&self) -> Result<(), DeviceError> {
        self.ensure().await.map(drop)
    }

    async fn navigate(&self, to: BrowserNavigation) -> Result<(), DeviceError> {
        let instance = self.require()?;
        let (tab, session) = instance.current_session().await?;
        let result = match to {
            BrowserNavigation::Url { url } => instance.goto(&session, &tab.target, &url).await,
            BrowserNavigation::Back => instance.history(&session, &tab.target, -1).await,
            BrowserNavigation::Forward => instance.history(&session, &tab.target, 1).await,
            BrowserNavigation::Reload => instance.reload(&session, &tab.target).await,
        };
        // 사람이 누른 이동이면 바로 떨어진다.
        instance.detach_if_idle().await;
        result.map(drop)
    }

    async fn resize(&self, width: u32, height: u32) -> Result<(), DeviceError> {
        let Some(instance) = self.running() else {
            return Ok(());
        };
        instance.resize(width, height).await
    }

    async fn focus(&self) -> Result<(), DeviceError> {
        let instance = self.ensure().await?;
        let (tab, session) = instance.current_session().await?;
        instance.bring_to_front(&tab.target, &session).await
    }
}

fn reencode(
    jpeg: &[u8],
    width: u32,
    height: u32,
    format: ImageFormat,
) -> Result<Vec<u8>, DeviceError> {
    let image = image::load_from_memory(jpeg).map_err(|error| {
        DeviceError::Failed(format!(
            "the browser returned an invalid screenshot: {error}"
        ))
    })?;
    let image = if (width, height) == (image.width(), image.height()) {
        image
    } else {
        image.resize_exact(width, height, FilterType::Triangle)
    };
    let mut bytes = Vec::new();
    let result = match format {
        ImageFormat::Png => image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png),
        ImageFormat::Jpeg => JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
            .encode_image(&DynamicImage::ImageRgb8(image.to_rgb8())),
    };
    result.map_err(|error| DeviceError::Failed(format!("failed to encode screenshot: {error}")))?;
    Ok(bytes)
}
