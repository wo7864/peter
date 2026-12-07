//! adb로 조작하는 Android 디바이스 하나.

use std::{
    io::Cursor,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use domain::{
    device::{
        CaptureOptions, Device, DeviceError, DeviceInfo, Frame, ImageFormat, Platform, Point,
        VideoStream,
    },
    ids::DeviceId,
};
use image::{DynamicImage, codecs::jpeg::JpegEncoder, imageops::FilterType};

use crate::{
    adb::Adb,
    command,
    ui_tree::{self, UiElement, UiSnapshot},
};

const JPEG_QUALITY: u8 = 80;
const ADB_KEYBOARD: &str = "com.android.adbkeyboard/.AdbIME";
const UI_DUMP_PATH: &str = "/sdcard/agent_ui_dump.xml";
const UI_DUMP_RETRY_DELAY: Duration = Duration::from_millis(700);

fn unreadable_ui(detail: String) -> DeviceError {
    DeviceError::Failed(format!(
        "Could not read the UI tree ({detail}). The screen may be animating or protected; use android_screenshot instead."
    ))
}

pub struct AndroidDevice {
    adb: Adb,
    serial: String,
    name: String,
    /// 마지막으로 캡처한 원본 해상도. 이미지 좌표를 디바이스 좌표로 바꿀 때 쓴다.
    size: Mutex<Option<(u32, u32)>>,
    /// 마지막 UI 트리. 요소 번호(`element_id`)는 이 스냅샷 기준으로 해석한다.
    ui: Mutex<Option<UiSnapshot>>,
}

impl AndroidDevice {
    pub(crate) fn new(adb: Adb, serial: String, name: String) -> Self {
        Self {
            adb,
            serial,
            name,
            size: Mutex::new(None),
            ui: Mutex::new(None),
        }
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    /// 원본 해상도. 아직 캡처한 적이 없으면 한 번 캡처해서 알아낸다.
    pub async fn size(&self) -> Result<(u32, u32), DeviceError> {
        if let Some(size) = *self.size.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(size);
        }
        let frame = self
            .capture(CaptureOptions {
                max_long_side: Some(1),
                format: ImageFormat::Png,
            })
            .await?;
        Ok((frame.device_width, frame.device_height))
    }

    /// UI 트리를 새로 읽어 저장하고 돌려준다. 이전 요소 번호는 무효가 된다.
    /// 모델에 요소 번호를 보여줄 때만 쓴다. 다른 코드는 [`Self::read_ui_tree`]를 써서 번호를 바꾸지 않는다.
    pub async fn ui_snapshot(&self) -> Result<UiSnapshot, DeviceError> {
        let snapshot = self.read_ui_tree().await?;
        *self.ui.lock().unwrap_or_else(PoisonError::into_inner) = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// UI 트리를 읽기만 한다. `element_id`가 가리키는 마지막 트리는 그대로 둔다.
    /// 화면 전환 중에는 덤프가 실패할 수 있어 잠깐 기다린 뒤 한 번 더 시도한다.
    pub async fn read_ui_tree(&self) -> Result<UiSnapshot, DeviceError> {
        let xml = match self.dump_ui().await {
            Ok(xml) => xml,
            Err(first) => {
                tracing::debug!(serial = %self.serial, error = %first, "ui dump failed; retrying");
                tokio::time::sleep(UI_DUMP_RETRY_DELAY).await;
                self.dump_ui().await.map_err(unreadable_ui)?
            }
        };
        let snapshot = ui_tree::parse(&xml).map_err(unreadable_ui)?;
        if let Some(size) = snapshot.screen {
            self.remember_size(size);
        }
        Ok(snapshot)
    }

    /// `uiautomator dump` XML. 실패하면 uiautomator가 출력한 사유를 돌려준다.
    async fn dump_ui(&self) -> Result<String, String> {
        // 이전 덤프가 남아 있으면 실패를 성공으로 착각하므로 먼저 지운다.
        // uiautomator의 메시지를 XML 앞에 함께 받아, 실패하면 그 사유를 보여 준다.
        let command = format!(
            "rm -f {UI_DUMP_PATH}; uiautomator dump {UI_DUMP_PATH} 2>&1; cat {UI_DUMP_PATH} 2>/dev/null; true"
        );
        let output = self
            .adb
            .shell(&self.serial, &command)
            .await
            .map_err(|error| error.to_string())?;
        match output.find("<?xml").or_else(|| output.find("<hierarchy")) {
            Some(start) if output[start..].contains("<hierarchy") => Ok(output[start..].to_owned()),
            _ => {
                let reason = output.trim();
                Err(if reason.is_empty() {
                    "uiautomator produced no dump".to_owned()
                } else {
                    format!("uiautomator: {reason}")
                })
            }
        }
    }

    /// 마지막 UI 트리의 요소.
    pub fn element(&self, id: usize) -> Result<UiElement, DeviceError> {
        let ui = self.ui.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = ui.as_ref().ok_or_else(|| {
            DeviceError::InvalidInput("No UI tree yet; call android_get_ui_tree first.".into())
        })?;
        snapshot.element(id).cloned().ok_or_else(|| {
            DeviceError::InvalidInput(format!(
                "Element [{id}] is not in the latest UI tree ({} elements); call android_get_ui_tree again.",
                snapshot.elements.len()
            ))
        })
    }

    /// 앞에 떠 있는 `패키지/액티비티`.
    pub async fn current_app(&self) -> Result<String, DeviceError> {
        let output = self
            .adb
            .shell(
                &self.serial,
                "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'",
            )
            .await?;
        ui_tree::parse_focus(&output)
            .ok_or_else(|| DeviceError::Failed("could not find the focused app".into()))
    }

    pub async fn long_press(&self, at: Point, duration_ms: u32) -> Result<(), DeviceError> {
        self.swipe(at, at, duration_ms).await
    }

    async fn type_with_adb_keyboard(&self, text: &str) -> Result<(), DeviceError> {
        let current = self
            .adb
            .shell(&self.serial, "settings get secure default_input_method")
            .await?;
        if current.trim() != ADB_KEYBOARD {
            return Err(DeviceError::Failed(format!(
                "Typing non-ASCII text needs the ADBKeyBoard IME ({ADB_KEYBOARD}) as the current keyboard on {}. \
                 Ask the user to install and enable it, or type ASCII text only.",
                self.serial
            )));
        }
        let encoded = STANDARD.encode(text);
        self.adb
            .shell(
                &self.serial,
                &format!("am broadcast -a ADB_INPUT_B64 --es msg {encoded}"),
            )
            .await
            .map(drop)
    }

    pub async fn launch_app(&self, package: &str) -> Result<(), DeviceError> {
        if !command::is_package_name(package) {
            return Err(DeviceError::InvalidInput(format!(
                "`{package}` is not a valid package name"
            )));
        }
        let output = self
            .adb
            .shell(
                &self.serial,
                &format!("monkey -p {package} -c android.intent.category.LAUNCHER 1"),
            )
            .await?;
        if output.contains("No activities found") || output.contains("monkey aborted") {
            return Err(DeviceError::Failed(format!(
                "`{package}` has no launchable activity or is not installed"
            )));
        }
        Ok(())
    }

    /// 앱을 강제 종료한다. 다음 실행은 처음 화면부터 시작한다.
    pub async fn force_stop(&self, package: &str) -> Result<(), DeviceError> {
        if !command::is_package_name(package) {
            return Err(DeviceError::InvalidInput(format!(
                "`{package}` is not a valid package name"
            )));
        }
        self.adb
            .shell(&self.serial, &format!("am force-stop {package}"))
            .await
            .map(drop)
    }

    /// `center` 주변 (2×`radius`+1)² 픽셀의 평균 색(RGB, 디바이스 좌표).
    /// 체크박스처럼 UI 트리에 상태가 드러나지 않는 요소를 확인할 때 쓴다.
    /// PNG 인코딩·디코딩을 건너뛰려고 원시 `screencap` 출력(헤더 + RGBA)을 읽는다.
    pub async fn sample_color(&self, center: Point, radius: u32) -> Result<[u8; 3], DeviceError> {
        let raw = self.adb.exec_out(&self.serial, "screencap").await?;
        average_color(&raw, center, radius)
    }

    /// 지금 화면 전체(원본 해상도, RGBA). 화면 글자를 직접 읽는 툴셋이 쓴다.
    pub async fn screen_rgba(&self) -> Result<image::RgbaImage, DeviceError> {
        let raw = self.adb.exec_out(&self.serial, "screencap").await?;
        let invalid = || DeviceError::Failed("screencap returned an invalid raw image".into());
        let header = |index: usize| -> Option<u32> {
            let bytes = raw.get(index * 4..index * 4 + 4)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let (width, height) = header(0).zip(header(1)).ok_or_else(invalid)?;
        let pixels =
            usize::try_from(u64::from(width) * u64::from(height) * 4).map_err(|_| invalid())?;
        let start = raw
            .len()
            .checked_sub(pixels)
            .filter(|start| *start >= 12)
            .ok_or_else(invalid)?;
        self.remember_size((width, height));
        image::RgbaImage::from_raw(width, height, raw[start..].to_vec()).ok_or_else(invalid)
    }

    pub async fn packages(&self, include_system: bool) -> Result<Vec<String>, DeviceError> {
        let command = if include_system {
            "pm list packages"
        } else {
            "pm list packages -3"
        };
        let output = self.adb.shell(&self.serial, command).await?;
        Ok(command::parse_packages(&output))
    }

    fn remember_size(&self, size: (u32, u32)) {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = Some(size);
    }
}

#[async_trait]
impl Device for AndroidDevice {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId::new(&self.serial),
            platform: Platform::Android,
            name: self.name.clone(),
        }
    }

    async fn capture(&self, options: CaptureOptions) -> Result<Frame, DeviceError> {
        let png = self.adb.exec_out(&self.serial, "screencap -p").await?;
        // 디코딩·축소·인코딩은 CPU 작업이라 블로킹 스레드에서 한다.
        let frame = tokio::task::spawn_blocking(move || encode(&png, options))
            .await
            .map_err(|error| DeviceError::Failed(format!("screenshot task failed: {error}")))??;
        self.remember_size((frame.device_width, frame.device_height));
        Ok(frame)
    }

    async fn tap(&self, at: Point) -> Result<(), DeviceError> {
        self.adb
            .shell(&self.serial, &format!("input tap {} {}", at.x, at.y))
            .await
            .map(drop)
    }

    async fn swipe(&self, from: Point, to: Point, duration_ms: u32) -> Result<(), DeviceError> {
        self.adb
            .shell(
                &self.serial,
                &format!(
                    "input swipe {} {} {} {} {duration_ms}",
                    from.x, from.y, to.x, to.y
                ),
            )
            .await
            .map(drop)
    }

    /// `dumpsys window displays`의 `cur=WxH`(회전 반영). 화면을 캡처하지 않아 가볍다.
    async fn display_size(&self) -> Result<(u32, u32), DeviceError> {
        let output = self
            .adb
            .shell(&self.serial, "dumpsys window displays | grep -m1 cur=")
            .await?;
        let size = command::parse_display_size(&output)
            .ok_or_else(|| DeviceError::Failed("could not read the display size".into()))?;
        self.remember_size(size);
        Ok(size)
    }

    async fn video(&self, max_long_side: u32) -> Result<VideoStream, DeviceError> {
        // 회전으로 해상도가 바뀌었을 수 있으니 캐시 대신 지금 크기를 쓴다.
        let (width, height) = self.display_size().await?;
        let (width, height) = device_kit::geometry::fit(width, height, max_long_side);
        // H.264 인코더가 받는 16의 배수로 맞춘다.
        let align = |side: u32| (side / 16 * 16).max(16);
        crate::video::start(&self.adb, &self.serial, align(width), align(height)).await
    }

    /// 포커스된 입력란에 텍스트를 넣는다. 줄바꿈은 Enter 키로 보낸다.
    /// ASCII가 아니면 ADBKeyBoard IME가 현재 키보드여야 한다.
    async fn type_text(&self, text: &str) -> Result<(), DeviceError> {
        if text.is_empty() {
            return Err(DeviceError::InvalidInput("text is empty".into()));
        }
        if !text
            .split('\n')
            .all(|line| command::is_plain_ascii(line.trim_end_matches('\r')))
        {
            return self.type_with_adb_keyboard(text).await;
        }
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.press_key("enter").await?;
            }
            for arg in command::input_text_args(line.trim_end_matches('\r')) {
                self.adb
                    .shell(&self.serial, &format!("input text {arg}"))
                    .await?;
            }
        }
        Ok(())
    }

    async fn press_key(&self, key: &str) -> Result<(), DeviceError> {
        let code = command::keycode(key).ok_or_else(|| {
            let names: Vec<&str> = command::KEYS.iter().map(|(name, _)| *name).collect();
            DeviceError::InvalidInput(format!(
                "unknown key `{key}`; use one of: {}",
                names.join(", ")
            ))
        })?;
        self.adb
            .shell(&self.serial, &format!("input keyevent {code}"))
            .await
            .map(drop)
    }
}

/// 원시 screencap(`width`, `height`, `format` u32 LE 헤더 뒤에 RGBA 픽셀)에서 평균 색을 구한다.
/// 새 Android는 헤더에 색공간 4바이트가 더 붙으므로, 픽셀은 끝에서부터 잡는다.
fn average_color(raw: &[u8], center: Point, radius: u32) -> Result<[u8; 3], DeviceError> {
    let invalid = || DeviceError::Failed("screencap returned an invalid raw image".into());
    let header = |index: usize| -> Option<u32> {
        let bytes = raw.get(index * 4..index * 4 + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let (width, height) = header(0).zip(header(1)).ok_or_else(invalid)?;
    let pixels =
        usize::try_from(u64::from(width) * u64::from(height) * 4).map_err(|_| invalid())?;
    let data = raw
        .len()
        .checked_sub(pixels)
        .filter(|start| *start >= 12)
        .map(|start| &raw[start..])
        .ok_or_else(invalid)?;
    let range =
        |c: u32, max: u32| c.saturating_sub(radius)..=(c + radius).min(max.saturating_sub(1));
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    for y in range(center.y, height) {
        for x in range(center.x, width) {
            let offset = (y as usize * width as usize + x as usize) * 4;
            for (total, channel) in sum.iter_mut().zip(&data[offset..offset + 3]) {
                *total += u64::from(*channel);
            }
            count += 1;
        }
    }
    if count == 0 {
        return Err(DeviceError::InvalidInput(
            "the point is outside the screen".into(),
        ));
    }
    Ok(sum.map(|total| u8::try_from(total / count).unwrap_or(u8::MAX)))
}

/// screencap PNG를 원하는 크기와 형식으로 바꾼다.
fn encode(png: &[u8], options: CaptureOptions) -> Result<Frame, DeviceError> {
    let image =
        image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|error| {
            DeviceError::Failed(format!("screencap returned an invalid image: {error}"))
        })?;
    let (device_width, device_height) = (image.width(), image.height());
    let (width, height) = match options.max_long_side {
        Some(max) => device_kit::geometry::fit(device_width, device_height, max),
        None => (device_width, device_height),
    };
    let resized = (width, height) != (device_width, device_height);
    if !resized && options.format == ImageFormat::Png {
        return Ok(Frame {
            bytes: png.to_vec(),
            format: ImageFormat::Png,
            width,
            height,
            device_width,
            device_height,
        });
    }
    let image = if resized {
        image.resize_exact(width, height, FilterType::Triangle)
    } else {
        image
    };
    Ok(Frame {
        bytes: write(&image, options.format)?,
        format: options.format,
        width,
        height,
        device_width,
        device_height,
    })
}

fn write(image: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>, DeviceError> {
    let mut bytes = Vec::new();
    let result = match format {
        ImageFormat::Png => image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png),
        ImageFormat::Jpeg => JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
            .encode_image(&DynamicImage::ImageRgb8(image.to_rgb8())),
    };
    result.map_err(|error| DeviceError::Failed(format!("failed to encode screenshot: {error}")))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = DynamicImage::new_rgba8(width, height);
        write(&image, ImageFormat::Png).unwrap()
    }

    #[test]
    fn shrinks_and_reencodes_screenshots() {
        let frame = encode(
            &png(100, 200),
            CaptureOptions {
                max_long_side: Some(50),
                format: ImageFormat::Jpeg,
            },
        )
        .unwrap();
        assert_eq!((frame.width, frame.height), (25, 50));
        assert_eq!((frame.device_width, frame.device_height), (100, 200));
        assert_eq!(&frame.bytes[..2], &[0xFF, 0xD8]);
    }

    #[test]
    fn averages_raw_screencap_pixels() {
        // 2x2, 헤더 16바이트(색공간 포함). 왼쪽 위만 주황.
        let mut raw = Vec::new();
        for value in [2u32, 2, 1, 0] {
            raw.extend(value.to_le_bytes());
        }
        raw.extend([255, 96, 1, 255, 255, 255, 255, 255]);
        raw.extend([255, 255, 255, 255, 255, 255, 255, 255]);
        assert_eq!(
            average_color(&raw, Point { x: 0, y: 0 }, 0).unwrap(),
            [255, 96, 1]
        );
        assert_eq!(
            average_color(&raw, Point { x: 1, y: 1 }, 1).unwrap(),
            [255, 215, 191]
        );
        assert!(average_color(&raw[..20], Point { x: 0, y: 0 }, 0).is_err());
    }

    #[test]
    fn keeps_original_png_when_no_change_is_needed() {
        let original = png(10, 20);
        let frame = encode(
            &original,
            CaptureOptions {
                max_long_side: Some(1280),
                format: ImageFormat::Png,
            },
        )
        .unwrap();
        assert_eq!(frame.bytes, original);
    }
}
